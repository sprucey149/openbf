//! BF2 flyer path connection, recovery, loiter, pursuit and departure planning.

use super::{
    admission, clear_chord, clearest, ctf_curve, ctf_goal, draw, edge, escape_clear, hull_clear,
    hull_extents, transport, CONNECT_BEHIND, CONNECT_PRIMARY_MIN, FREE_BURST_DONE,
    FREE_BURST_FIRST, FREE_BURST_MEAN, FREE_BURST_SALT, FREE_BURST_SPREAD, FREE_BURST_THINK,
    FREE_BURST_THINK_STEP, FREE_BURST_WINDOW, PURSUIT_ESCAPE, PURSUIT_OFFSET, SLOW_FLOOR,
    WEDGED_RAY,
};
use crate::ai::state::AiState;
use crate::fmath::FloatExt;
use crate::sim::Sim;
use crate::unit::UnitHandle;
use crate::vehicle::flyer::{FlightPhase, FlyerAi, FlyerParams, PathCursor};
use crate::vehicle::{Vehicle, VehicleHandle, VehicleKind};
use glam::Vec3;

/// FUN_002ff478 and FUN_002f9498: the best path end to join from `pos`, as
/// a connection curve (`analysis/re-flyer-ai.md`). Scores candidates using
/// `BranchRange / dist_sq`, the nose and first-leg alignment against
/// `BranchMaxAngle`, the `MinBranchDist` penalty and path frequency; falls
/// back to unconstrained proximity/alignment without frequency when fewer
/// than [`CONNECT_PRIMARY_MIN`] candidates pass range/angle gating. Tests
/// hull-extent clearance along the spline so wings and bellies do not clip
/// hangar decks, lips, or pillars.
fn connection(
    sim: &Sim,
    v: &Vehicle,
    handle: VehicleHandle,
    p: &FlyerParams,
    pos: Vec3,
    leave: Option<u16>,
) -> Option<(PathCursor, [Vec3; 4])> {
    let forward = v.rot * Vec3::Z;
    let branch_range = if p.follower.branch_range <= 0.0 {
        f32::MAX
    } else {
        p.follower.branch_range
    };
    let max_cos = p.follower.branch_max_angle_cos;
    let mut ranked: Vec<(f32, PathCursor, [Vec3; 4])> = Vec::new();
    let mut fallback: Vec<(f32, PathCursor, [Vec3; 4])> = Vec::new();
    for (i, path) in sim.flyer_paths.iter().enumerate() {
        if leave == Some(i as u16) || path.nodes.len() < 2 {
            continue;
        }
        let last = path.nodes.len() - 1;
        for (node, next, reverse) in [(0, 1, false), (last, last - 1, true)] {
            let cursor = PathCursor {
                path: i as u16,
                node: node as u16,
                reverse,
            };
            // Class-zero discovery is broader than joining on PS2. Rank
            // only candidates that can actually reserve a slot.
            if !admission::allows(sim, handle, p.follower.class_id, cursor, true) {
                continue;
            }
            let end = path.nodes[node];
            let after = path.nodes[next];
            let to = end - pos;
            let dist_sq = to.length_squared();
            let dist = dist_sq.sqrt();
            let direction = if dist > 1e-4 { to / dist } else { forward };
            let along = (after - end).try_normalize().unwrap_or(direction);
            let dot_nose = direction.dot(forward);
            let dot_leg = direction.dot(along);
            let nose = (dot_nose + 1.0) * 0.5 + 0.0001;
            let leg = (dot_leg + 1.0) * 0.5 + 0.0001;
            let range_factor = if dist_sq > 0.0 {
                (branch_range / dist_sq).fmin(1.0)
            } else {
                1.0
            };
            let penalty = if dist < p.follower.min_branch_dist {
                0.4
            } else {
                1.0
            };
            let base_score = range_factor * nose * leg * penalty;
            let curve = [pos - forward * CONNECT_BEHIND, pos, end, after];
            let primary_score = if dist_sq <= branch_range
                && dot_nose >= max_cos
                && dot_leg >= max_cos
                && path.frequency > 0.0
            {
                (base_score * path.frequency).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if primary_score > 0.0 {
                ranked.push((primary_score, cursor, curve));
            } else {
                fallback.push((base_score.clamp(0.0, 1.0), cursor, curve));
            }
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    // OURS. After the primary candidates, try other admitted endpoints
    // with the same clearance test. replace: the original's two-chord
    // geometric retry and its filter for candidate obstacles.
    let clear = |c: &&(f32, PathCursor, [Vec3; 4])| hull_clear(sim, v, &c.2, handle);
    let max_tries = CONNECT_PRIMARY_MIN.max(usize::from(p.follower.branch_paths));
    fallback.sort_by(|a, b| b.0.total_cmp(&a.0));
    let gated = ranked.len() >= CONNECT_PRIMARY_MIN;
    let chosen = ranked
        .iter()
        .take(max_tries)
        .chain(fallback.iter().filter(|_| !gated))
        .find(clear)
        .or_else(|| {
            ranked
                .iter()
                .skip(max_tries)
                .chain(fallback.iter().filter(|_| gated))
                .find(clear)
        });
    chosen.map(|(_, cursor, curve)| (*cursor, *curve))
}

pub(super) fn connect(
    sim: &Sim,
    v: &Vehicle,
    handle: VehicleHandle,
    p: &FlyerParams,
    ai: &mut FlyerAi,
    leave: Option<u16>,
) {
    if let Some((cursor, curve)) = connection(sim, v, handle, p, v.pos, leave) {
        ai.curve = Some(curve);
        ai.cursor = Some(cursor);
        ai.goal = None;
    } else {
        recover(sim, v, handle, p, ai);
    }
    ai.t = 0.0;
}

fn recover(sim: &Sim, v: &Vehicle, handle: VehicleHandle, p: &FlyerParams, ai: &mut FlyerAi) {
    // A craft already airborne in a bay can take a checked opening. An
    // aircraft outside uses a holding path and retries route admission.
    if sim.space_round() && sim.flyer_region_coverage(v).0 {
        if !transport::departure(sim, v, handle, ai) {
            ai.curve = launch_lane(sim, v, handle, p, v.pos);
            ai.goal = None;
            ai.cursor = None;
        }
        return;
    }
    let clear = |curve: &[Vec3; 4]| hull_clear(sim, v, curve, handle);
    let was_escaping = ai.curve.is_some() && ai.cursor.is_none() && ai.goal.is_none();
    let right = Vec3::Y.cross(v.rot * Vec3::Z);
    let side = ai
        .goal
        .map_or(1.0, |centre| right.dot(centre - v.pos).signum());
    loiter(v, p, ai, side);
    if ai.curve.as_ref().is_some_and(clear) {
        return;
    }
    ai.curve = None;
    ai.goal = None;
    loiter(v, p, ai, -side);
    if ai.curve.as_ref().is_some_and(clear) {
        return;
    }
    let pos = v.pos;
    let forward = v.rot * Vec3::Z;
    let dir = clearest(sim, v, handle, was_escaping);
    let curve = [
        pos - forward * CONNECT_BEHIND,
        pos,
        pos + dir * (WEDGED_RAY * 0.5),
        pos + dir * WEDGED_RAY,
    ];
    ai.curve = escape_clear(sim, v, &curve, handle).then_some(curve);
    ai.goal = None;
}

/// OURS: hold near the failed connection without occupying a refused route.
/// measure: PS2 all-routes-refused trajectory after FUN_002fa478 resets the
/// follower; replace this circle and its two seconds of mid-speed radius.
fn loiter(v: &Vehicle, p: &FlyerParams, ai: &mut FlyerAi, side: f32) {
    ai.curve = Some(if let (Some(center), Some(old)) = (ai.goal, ai.curve) {
        [old[1], old[2], old[3], center * 2.0 - old[2]]
    } else {
        let forward = (v.rot * Vec3::Z * Vec3::new(1.0, 0.0, 1.0))
            .try_normalize()
            .unwrap_or(Vec3::Z);
        let right = Vec3::Y.cross(forward) * side;
        let radius = p.mid_speed.fmax(SLOW_FLOOR) * 2.0;
        let center = v.pos + right * radius;
        ai.goal = Some(center);
        [
            v.pos - forward * radius,
            v.pos,
            center + forward * radius,
            center + right * radius,
        ]
    });
    ai.cursor = None;
    ai.t = 0.0;
}

/// FUN_002fd930: a curve from here to a point near the target, led by half
/// the distance along its nose, offset 30 m in its right/up plane.
pub(super) fn pursuit_curve(sim: &Sim, me: UnitHandle, v: &Vehicle, target: &Vehicle) -> [Vec3; 4] {
    let forward = v.rot * Vec3::Z;
    let a = (draw(sim.tick, me, 2) - 0.5) * 2.0;
    let b = (draw(sim.tick, me, 3) - 0.5) * 2.0;
    let off = (target.rot * Vec3::X * a + target.rot * Vec3::Y * b)
        .try_normalize()
        .unwrap_or(Vec3::Y);
    let distance = (v.pos - target.pos).length();
    let point = target.pos + off * PURSUIT_OFFSET + target.rot * Vec3::Z * (distance * 0.5);
    [v.pos - forward * CONNECT_BEHIND, v.pos, point, point]
}

/// BF2's planner: the curve the kernel flies next.
pub(super) fn bf2_plan(
    sim: &Sim,
    me: UnitHandle,
    v: &Vehicle,
    handle: VehicleHandle,
    p: &FlyerParams,
    ai: &mut FlyerAi,
    target: Option<&Vehicle>,
) {
    if edge::turn_back(sim, me, v, handle, ai) {
        return;
    }
    if let Some(t) = target.filter(|_| {
        p.follower.flyer_vs_flyer && !ai.pursuit && ai.escape <= 0.0 && ai.transport_goal.is_none()
    }) {
        let curve = pursuit_curve(sim, me, v, t);
        if hull_clear(sim, v, &curve, handle) {
            ai.goal = None;
            ai.curve = Some(curve);
            ai.cursor = None;
            ai.t = 0.0;
            ai.pursuit = true;
            return;
        }
    }
    if let Some(goal) = ctf_goal(sim, me) {
        let to = goal - v.pos;
        let on_route = ai.cursor.is_some() && ai.curve.is_some() && ai.t < 1.0;
        if to.length_squared() > 15.0 * 15.0
            && !on_route
            && (ai.curve.is_none() || ai.t >= 1.0 || ai.goal != Some(goal))
        {
            // A hangar wall between the pad and the flag does not make the
            // direct hop flyable: only take it when every sampled chord is
            // clear. The pilot finishes its current route segment before
            // trying the sampled clearance check ([`hull_clear`]).
            let curve = ctf_curve(v, goal);
            if hull_clear(sim, v, &curve, handle) {
                ai.goal = Some(goal);
                ai.curve = Some(curve);
                ai.cursor = None;
                ai.t = 0.0;
                return;
            }
        }
    }
    if ai.curve.is_some() && ai.t < 1.0 {
        return;
    }
    if ai.transport_departing {
        ai.transport_departing = false;
        if transport::departure(sim, v, handle, ai) {
            return;
        }
    }
    if transport::approach(sim, v, handle, ai) {
        return;
    }
    if ai.pursuit {
        ai.pursuit = false;
        ai.escape = PURSUIT_ESCAPE;
    }
    let mut leave = None;
    if let (Some(c), Some(curve)) = (ai.cursor, ai.curve) {
        let nodes = &sim.flyer_paths[c.path as usize].nodes;
        let step = |n: u16| -> Option<u16> {
            if c.reverse {
                n.checked_sub(1)
            } else {
                Some(n + 1).filter(|&n| usize::from(n) < nodes.len())
            }
        };
        if let Some(next) = step(c.node) {
            let after = step(next).map_or(nodes[usize::from(next)], |n| nodes[usize::from(n)]);
            let next_curve = [curve[1], curve[2], nodes[usize::from(next)], after];
            if hull_clear(sim, v, &next_curve, handle) {
                ai.curve = Some(next_curve);
                ai.cursor = Some(PathCursor { node: next, ..c });
                ai.t = 0.0;
                return;
            }
        }
        leave = Some(c.path);
    }
    if sim.flyer_seek_curve(me, v, handle, p, ai) {
        return;
    }
    connect(sim, v, handle, p, ai, leave);
}

/// The enemy flyer this bot's perception sees now, if any.
pub(super) fn free_burst(sim: &Sim, me: UnitHandle, p: &FlyerParams, ai: &mut FlyerAi) -> bool {
    if !p.follower.flyer_vs_flyer {
        return false;
    }
    if (sim.tick + u64::from(me.index) * FREE_BURST_THINK_STEP).is_multiple_of(FREE_BURST_THINK) {
        ai.fire_held = false;
    }
    let held = if ai.burst_in > 0.0 {
        ai.burst_in
    } else {
        FREE_BURST_FIRST
    };
    let left = held - crate::TICK_DT;
    ai.burst_in = if left <= FREE_BURST_DONE {
        (draw(sim.tick, me, FREE_BURST_SALT) - 0.5) * FREE_BURST_SPREAD + FREE_BURST_MEAN
    } else {
        left
    };
    ai.fire_held |= left < FREE_BURST_WINDOW;
    ai.fire_held
}

pub(super) fn seen_flyer_handle(sim: &Sim, st: &AiState) -> Option<crate::vehicle::VehicleHandle> {
    seen_flyer(sim, st)?;
    let contact = st
        .target
        .and_then(|h| crate::perception::contact_of(st, h))?;
    Some(contact.handle.live_unit(sim)?.mount?.vehicle)
}

pub(super) fn seen_flyer<'a>(sim: &'a Sim, st: &AiState) -> Option<&'a Vehicle> {
    let contact = st
        .target
        .and_then(|h| crate::perception::contact_of(st, h))
        .filter(|c| c.seen_now)?;
    let enemy = contact.handle.live_unit(sim)?;
    sim.vehicle(enemy.mount?.vehicle)
        .filter(|v| v.kind == VehicleKind::Flyer && v.flyer.phase == FlightPhase::Flying)
}

pub(super) fn side_roll_wanted(
    sim: &Sim,
    v: &Vehicle,
    ai: &crate::vehicle::flyer::FlyerAi,
    foe: Option<crate::vehicle::VehicleHandle>,
) -> Option<Vec3> {
    if v.flyer.in_roll || sim.ground_flyer_map {
        return None;
    }
    let target = super::flyer_weapons::armed_point(sim, ai)
        .or_else(|| foe.and_then(|f| sim.vehicle(f)).map(|t| t.pos))?;
    let delta = target - v.pos;
    let far = delta.length_squared();
    if far >= SIDE_ROLL_REACH * SIDE_ROLL_REACH {
        return None;
    }
    let nose = v.rot * Vec3::Z;
    if far >= SIDE_ROLL_CLOSE * SIDE_ROLL_CLOSE
        && nose.dot(delta.normalize_or_zero()) >= SIDE_ROLL_CONE
    {
        return None;
    }
    let side = delta - nose * nose.dot(delta);
    Some(side.normalize_or_zero())
}

const SIDE_ROLL_REACH: f32 = 200.0;
const SIDE_ROLL_CLOSE: f32 = 40.0;
const SIDE_ROLL_CONE: f32 = 0.965925;

pub(super) fn is_transport_at_destination(sim: &Sim, v: &Vehicle, p: &FlyerParams) -> bool {
    p.follower.class_id == admission::TRANSPORT_CLASS
        && sim.landing_regions.iter().any(|r| r.contains(v.pos))
        && v.spawn_pad
            .and_then(|idx| sim.vehicle_pads.get(idx as usize))
            .is_none_or(|pad| (v.pos - pad.def.pos).length_squared() > 150.0 * 150.0)
}

/// A short clear path along the pad's heading can give the craft room
/// to rise to its flight path. The route's underside hull ray at takeoff
/// height can still cross the deck (measured on Space Yavin and Kashyyyk).
/// measure: the original's pilot clearance check near a stock launch pad.
fn launch_lane(
    sim: &Sim,
    v: &Vehicle,
    handle: VehicleHandle,
    p: &FlyerParams,
    at: Vec3,
) -> Option<[Vec3; 4]> {
    let forward = (v.rot * Vec3::Z).with_y(0.0).try_normalize()?;
    let distance = (2.0 * hull_extents(sim, v).0).fmax(p.takeoff_speed * p.takeoff_time);
    let delta = forward * distance;
    (distance > 0.0 && clear_chord(sim, at, at + delta, handle)).then_some([
        at - delta,
        at,
        at + delta,
        at + delta * 2.0,
    ])
}

pub(super) fn departure_clear(
    sim: &Sim,
    v: &Vehicle,
    handle: VehicleHandle,
    p: &FlyerParams,
) -> bool {
    if !p.bf2 || !sim.space_round() || !sim.flyer_region_coverage(v).0 {
        return true;
    }
    // OURS. Check the climb to the authored takeoff height and a clear
    // connection or bay opening from there. measure: a blocked stock bay.
    let launch = v.pos + Vec3::Y * p.takeoff_height;
    if !clear_chord(sim, v.pos, launch, handle) {
        return false;
    }
    launch_lane(sim, v, handle, p, launch).is_some()
        || connection(sim, v, handle, p, launch, None).is_some()
        || transport::departure_curve(sim, v, handle, launch).is_some()
}
