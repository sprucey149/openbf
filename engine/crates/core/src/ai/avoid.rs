//! Card OBST (`analysis/bot-design.md` 4.7, D3): the AVOIDANCE of a bot on
//! foot — [`pick`], the heading the mover walks on its pick tick. OURS and
//! PROVISIONAL throughout: the PS2 has no sweep at all (barriers, a contact
//! push and stuck timers, `analysis/re-soldier-ai.md` 2).
//!
//! Five rules sit on the steering's probes ([`super::steer`]):
//!
//! 1. **One side per obstacle.** A bot that meets a body picks the side to
//!    go round on ONCE ([`AiState::slide`]) and keeps it over open ticks and
//!    over the progress window, which does not fail a bot going round while
//!    it moves on ([`ROUND_TRAVEL`] a window, for [`ROUND_MAX`] ticks of a
//!    walk — a penned bot's walk fails that much later). The side changes at
//!    a dead end, once. Card OBSR: the window's allowance is for a BODY — a
//!    rim barrier ([`Round::rim`]) is an edge of the level with no far side
//!    to come round to, so it gets no allowance. A drop keeps its allowance
//!    (card OBSR).
//! 2. **An inside corner is turned, not a dead end.** Where another wall
//!    shuts the way along the first, the bot goes along THAT one on the same
//!    hand ([`CORNER_TURNS`]): in a room it follows the walls to the door.
//! 3. **The leave rule.** The obstacle is left for the straight way only
//!    when that way, as far as it is seen to be free ([`LEAVE_LOOK`]), ends
//!    nearer the aim point than the bot has been on its walk at that point
//!    ([`LEAVE_STEP`]). Until then it goes on along the obstacle and round
//!    its end when the wall beside it stops ([`SIDE_PROBE`]) — on its own
//!    level ([`CLIMB_MAX`]). (Kamon and Rivlin's DistBug, 1997 — the idea,
//!    not code.)
//! 4. **A small body is seen before it is touched.** With nothing being
//!    gone round, a sweep looks [`LOOK_DIST`] ahead before the probe; a body
//!    no wider than [`SMALL_BODY`] met there is
//!    passed by the tangent of its disc grown by [`LOOK_CLEAR`], on the side
//!    the bot already leans to ([`SteerPick::Round`]).
//! 5. **A standing vehicle is passed by its footprint** (card OBSV; the bot
//!    design's 4.7 item 4). A vehicle under [`FOOT_STILL`] — parked, or
//!    manned and standing — is a RECTANGLE on the ground, in its own frame,
//!    about the parts of its hull between a soldier's step and his head
//!    ([`footprint`]). With nothing being gone round, a way that crosses it
//!    within [`FOOT_LOOK`] is turned at its corner on ONE side: the shorter
//!    way round, chosen once ([`Round::foot`]) and kept until the footprint
//!    is behind ([`foot_ahead`]). Never the vehicle the bot boards. And a
//!    walk point a vehicle stands ON — a waypoint, a detour corner — is
//!    reached at the vehicle's side ([`at_foot_of`], `route::advance_route`).
//!
//! Limits: moving vehicles and soldiers in velocity space, barriers walked
//! by their corners every step, and probing only checked ground are not
//! built (bot design 4.7, card OBST2). Rule 5 applies only to standing
//! vehicles; moving vehicle avoidance is a separate design step. Map-body
//! walk points are not relocated by that rule: the turret corner and hollow
//! tree cases remain tracked by OBSV2 / ETREE.
//!
//! Evidence and rejected variants live in the existing reports under
//! `engine/artifacts/loop/reports/`: `20261007_0048_card_OBST.md`,
//! `20261009_1840_card_OBST2.md`, `20261015_1515_card_OBSV.md`.
//! The final OBSV landing report supersedes its pre-VMESH Endor blocker:
//! the paired 72-seed Endor comparison was 0 / 0 recycles after VMESH.
//! That does not resolve the separate OBSV2 / ETREE issues. OBST2's cost
//! work keeps the first steep-floor ray (`steer::steep_ahead`) and limits
//! look-ahead to small bodies; `collision::shape` casts cylinders directly.
//!
//! The tests of going round live here.
//!
//! [`AiState::slide`]: super::AiState::slide

use super::state::{NavTick, Round, SteerPick};
use super::steer::{floor_ahead, rotate_xz, stop_ahead, wall_ahead, StopKind};
use super::{FAN_STEP, PROBE_DIST};
use crate::fmath::FloatExt;
use crate::nav;
use crate::sim::Sim;
use glam::{Vec2, Vec3};

/// A commitment is for ONE aim point: one more than this from it (m) is
/// another walk.
pub const ROUND_AIM_MOVED: f32 = 2.0;
/// A bot going round is making progress while it moves on this far in a
/// progress window (m; the PS2's stuck test is 2 m from an anchor in 3 s,
/// re-soldier-ai 2)...
pub const ROUND_TRAVEL: f32 = 2.0;
/// ...for at most this many ticks of going round since the walk last got
/// nearer its waypoint (10 s: 55 m of wall), over every obstacle on the way.
/// After that the window measures the distance to the waypoint again.
pub const ROUND_MAX: u16 = 300;
/// At an inside corner the next wall's tangent is tried, this many walls on.
pub const CORNER_TURNS: usize = 3;
/// The leave rule looks this far along the straight way (m)...
pub const LEAVE_LOOK: f32 = 6.0;
/// ...and leaves when its free end is this much nearer the aim point than
/// the bot has been (m).
pub const LEAVE_STEP: f32 = 0.5;
/// The wall beside a bot going along it is looked for this far out (m).
pub const SIDE_PROBE: f32 = 1.5;
/// The way along an obstacle climbs at most this far over where the
/// obstacle was met and over the aim point (m).
pub const CLIMB_MAX: f32 = 1.0;
/// How far ahead a small body is looked for (m): half a second of running.
pub const LOOK_DIST: f32 = 3.0;
/// The widest body passed by its disc: half its larger XZ extent (m).
pub const SMALL_BODY: f32 = 1.5;
/// The room left between the capsule and a body passed early (m).
pub const LOOK_CLEAR: f32 = 0.3;

/// Rule 5: a vehicle's footprint is looked for this far along the way (m).
pub const FOOT_LOOK: f32 = 6.0;
/// The room left between the capsule and a footprint's side (m)...
pub const FOOT_CLEAR: f32 = 0.3;
/// ...and how much further out its corners are walked at (m).
pub const FOOT_PLACE: f32 = 0.3;
/// A vehicle slower than this STANDS (m/s): a parked hover bobs at up to 0.9.
pub const FOOT_STILL: f32 = 1.5;
/// No hull's middle is further than this from its footprint's edge (m): the
/// coarse reject.
const FOOT_REACH: f32 = 16.0;
/// A bot inside a footprint's room is on its way INTO it when its way comes
/// this much nearer (m).
const FOOT_NEARER: f32 = 0.05;
/// Two ways round within this of each other (m) are a tie.
const FOOT_TIE: f32 = 0.25;

/// Rule 5: the footprint of vehicle slot `i` for a soldier whose feet are at
/// `y` — the rectangle, in the vehicle's own ground frame, about the parts
/// of its hull a soldier meets between his step and his head
/// ([`crate::collision::Body::ground_extent`]). `None`: a dead slot, or no
/// such part (an AT-AT's body is over him).
pub(super) fn footprint(sim: &Sim, i: usize, y: f32) -> Option<nav::Barrier> {
    let v = sim.vehicles.get(i).filter(|v| v.alive)?;
    let h = crate::vehicle::VehicleHandle {
        index: i as u32,
        gen: v.gen,
    };
    let f = v.rot * Vec3::Z;
    let fwd = Vec2::new(f.x, f.z).try_normalize().unwrap_or(Vec2::Y);
    let axes = [Vec2::new(fwd.y, -fwd.x), fwd];
    let origin = Vec2::new(v.pos.x, v.pos.z);
    let (lo_y, hi_y) = (
        y + crate::collision::STEP_HEIGHT,
        y + crate::unit::capsule_height(crate::soldier::Stance::Stand),
    );
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for b in sim.collision.hull(h) {
        if !b.layers.contains(crate::collision::Layers::SOLDIER)
            || b.aabb.max.y < lo_y
            || b.aabb.min.y > hi_y
        {
            continue;
        }
        let (l, m) = b.ground_extent(origin, axes);
        lo = lo.min(l);
        hi = hi.max(m);
    }
    if lo.x > hi.x {
        return None;
    }
    let mid = 0.5 * (lo + hi);
    Some(nav::Barrier {
        centre: origin + axes[0] * mid.x + axes[1] * mid.y,
        axes,
        half: 0.5 * (hi - lo),
        mask: u32::MAX,
        enabled: true,
    })
}

/// The footprints of the vehicles that STAND ([`FOOT_STILL`]) within `far` of
/// `a` (XZ; and [`FOOT_REACH`] of `y`), each with its slot.
fn standing<'a>(
    sim: &'a Sim,
    a: Vec2,
    y: f32,
    far: f32,
) -> impl Iterator<Item = (usize, nav::Barrier)> + 'a {
    let far = far + FOOT_REACH;
    sim.vehicles
        .iter()
        .enumerate()
        .filter(move |(_, v)| {
            v.alive
                && v.vel.length_squared() < FOOT_STILL * FOOT_STILL
                && (Vec2::new(v.pos.x, v.pos.z) - a).length_squared() <= far * far
                && (v.pos.y - y).abs() <= FOOT_REACH
        })
        .filter_map(move |(i, _)| footprint(sim, i, y).map(|f| (i, f)))
}

/// How far outside rectangle `f` the point `p` is, by the rectangle's own
/// measure ([`nav::Barrier::contains_r`]: the larger of the two distances
/// past a side); 0 or less inside it.
fn foot_dist(f: &nav::Barrier, p: Vec2) -> f32 {
    let d = p - f.centre;
    (d.dot(f.axes[0]).abs() - f.half.x).fmax(d.dot(f.axes[1]).abs() - f.half.y)
}

/// Rule 5's other half: is the point `p` under a standing vehicle — in its
/// footprint with the room a soldier keeps — and is a soldier at `pos`
/// within `reach` of that? Then he is as near `p` as he gets: a walk point a
/// vehicle is parked on is REACHED there (`route::advance_route`), where the
/// bot used to press on the hull until its progress window failed (a third
/// of the contact time left at standing vehicles once they are gone round).
pub(super) fn at_foot_of(sim: &Sim, p: Vec2, pos: Vec3, reach: f32) -> bool {
    let seen = crate::unit::SOLDIER_RADIUS + FOOT_CLEAR;
    let a = Vec2::new(pos.x, pos.z);
    standing(sim, p, pos.y, 0.0)
        .any(|(_, f)| f.contains_r(p, seen) && foot_dist(&f, a) <= seen + reach)
}

/// Rule 5 (`analysis/bot-design.md` 4.7 item 4): a standing vehicle's
/// footprint on the way is passed by its corner on ONE side — the shorter way
/// round, chosen once ([`Round::foot`]) and kept until the footprint is
/// behind. The heading and [`SteerPick::Round`], or `None`: nothing on the
/// way, the bot is in the footprint, the corner's heading is shut, or the
/// aim point is in the footprint itself (reached at its side,
/// [`at_foot_of`]). Never the vehicle the bot boards.
#[allow(clippy::too_many_arguments)]
fn foot_ahead(
    sim: &Sim,
    u: &crate::unit::Unit,
    want: Vec3,
    aim: Vec3,
    dist: f32,
    side: i8,
    rd: &mut Round,
    open: &impl Fn(Vec3) -> bool,
) -> Option<(Vec3, SteerPick)> {
    let pos = u.soldier.pos;
    let a = Vec2::new(pos.x, pos.z);
    let reach = dist.fmin(FOOT_LOOK);
    let b = a + Vec2::new(want.x, want.z) * reach;
    let seen = crate::unit::SOLDIER_RADIUS + FOOT_CLEAR;
    let boards = u.ai.ride.and_then(|r| r.board).map(|h| h.index as usize);
    // The nearest footprint the way crosses: (where, slot, the rectangle,
    // the room it was asked with, how far outside it the bot is).
    let mut best: Option<(f32, usize, nav::Barrier, f32, f32)> = None;
    for (i, f) in standing(sim, a, pos.y, reach) {
        if Some(i) == boards {
            continue;
        }
        // A bot already nearer than the room (it cut the corner, it was
        // shoved) is asked whether its way takes it NEARER still: along the
        // side and away from it the footprint is behind.
        let near = foot_dist(&f, a);
        let r = if near < seen {
            (near - FOOT_NEARER).fmax(0.0)
        } else {
            seen
        };
        let Some(t) = f.cross_t_r(a, b, r) else {
            continue;
        };
        if best.as_ref().is_none_or(|x| t < x.0) {
            best = Some((t, i, f, r, near));
        }
    }
    let (_, i, f, seen_r, near) = best?;
    // A point in the footprint is no point to go round to, and a bot in it
    // (it got out of a seat there) is the wall pass's.
    let to = Vec2::new(aim.x, aim.z);
    if f.contains_r(to, seen) || near <= 0.0 {
        return None;
    }
    // The two corners the footprint shows a bot looking at its middle: by
    // the left one he goes round it one way, by the right one the other —
    // from in front of it and from beside it alike (seen against the line
    // to the aim point, a corner already passed comes back as the widest).
    let corners = f.silhouette(a, f.centre, seen_r, seen + FOOT_PLACE);
    let id = i as u16 + 1;
    if rd.foot != id || rd.foot_side == 0 {
        // Which way: the shorter by its corner; a tie goes to `side`.
        let len = |c: Option<Vec2>| c.map_or(f32::MAX, |c| (c - a).length() + (to - c).length());
        let (l0, l1) = (len(corners[0]), len(corners[1]));
        rd.foot = id;
        rd.foot_side = if (l0 - l1).abs() < FOOT_TIE {
            side
        } else if l0 < l1 {
            -1
        } else {
            1
        };
    }
    corners[usize::from(rd.foot_side > 0)]
        .and_then(|c| (c - a).try_normalize())
        .map(|h| Vec3::new(h.x, 0.0, h.y))
        .filter(|h| open(*h))
        .map(|h| (h, SteerPick::Round))
}

/// The commitment ends: no side ([`Round::end`]).
pub(super) fn clear(slide: &mut i8, rd: &mut Round) {
    *slide = 0;
    rd.end();
}

/// The world XZ direction to move in on this pick, and why.
///
/// `want` is the unit direction toward the point walked at, `aim` the point
/// the walk is measured against (the leg's own point, not its look-ahead),
/// `slide` the side this bot is going round on (0 = none; written back),
/// `side` the side taken when nothing else decides, `low` the lowest floor a
/// step may land on. What says "blocked" is the steering's own tests
/// ([`super::steer`]: the sweep, a rim barrier, a hull, a steep floor) and a
/// missing floor; a drop is gone round like a wall facing back.
#[allow(clippy::too_many_arguments)]
pub(super) fn pick(
    sim: &Sim,
    u: &crate::unit::Unit,
    want: Vec3,
    low: f32,
    aim: Vec3,
    slide: &mut i8,
    side: i8,
    rd: &mut Round,
    nt: &mut NavTick,
) -> (Vec3, SteerPick) {
    // Every heading tried below sweeps from this one pose.
    sim.collision
        .remembering_start_contacts(|| pick_heading(sim, u, want, low, aim, slide, side, rd, nt))
}

#[allow(clippy::too_many_arguments)]
fn pick_heading(
    sim: &Sim,
    u: &crate::unit::Unit,
    want: Vec3,
    low: f32,
    aim: Vec3,
    slide: &mut i8,
    side: i8,
    rd: &mut Round,
    nt: &mut NavTick,
) -> (Vec3, SteerPick) {
    let pos = u.soldier.pos;
    let dist = nav::xz_dist(pos, aim);
    // A commitment, and the nearest the walk has been, are for one aim
    // point.
    if nav::xz_dist(aim, rd.aim) > ROUND_AIM_MOVED {
        if rd.live() {
            clear(slide, rd);
        }
        rd.best = 0.0;
        rd.aim = aim;
        rd.foot = 0;
    }
    if rd.live() {
        // The nearest the bot has been since it met the obstacle.
        rd.meet = rd.meet.fmin(dist.fmax(f32::MIN_POSITIVE));
    }
    // The probe is the STEPPED capsule (`Capsule::stepped`): a kerb is not a
    // wall, and the wall pass asks the same shape.
    let cap = u.capsule().stepped();
    let open = |d: Vec3| wall_ahead(sim, u, &cap, d).is_none() && floor_ahead(sim, u, d, low);
    // Along the wall on side `s` — and where another wall shuts that (an
    // inside corner), along THAT one on the same hand: a bot in a room
    // follows its walls round to the door...
    // ...and it stays on its level: a way along an obstacle that climbs
    // more than [`CLIMB_MAX`] over both where the obstacle was met (`y0`)
    // and the aim point is no way (BF2 Kashyyyk: round the end of a
    // platform's sloped roof, up it, and no way down but a drop).
    let aim_y = aim.y;
    let level = |d: Vec3, y0: f32| {
        let at = pos + d * PROBE_DIST + Vec3::Y * PROBE_DIST;
        sim.ground_point_under(at, false) <= y0.fmax(aim_y) + CLIMB_MAX
    };
    let follow = |mut dir: Vec3, s: i8, y0: f32| {
        for _ in 0..CORNER_TURNS {
            let Some(n2) = wall_ahead(sim, u, &cap, dir) else {
                return (floor_ahead(sim, u, dir, low) && level(dir, y0)).then_some(dir);
            };
            dir = Vec3::new(-n2.z, 0.0, n2.x) * f32::from(s);
        }
        None
    };
    // Rule 5, before everything: a standing vehicle's footprint.
    if !rd.live() {
        match foot_ahead(sim, u, want, aim, dist, side, rd, &open) {
            Some(h) => {
                *slide = 0;
                return h;
            }
            // (Behind, or not this rule's: the next one met is chosen anew.)
            None => rd.foot = 0,
        }
    }
    // Rule 4, before the probe: a small body further on is walked by.
    if !rd.live() {
        if let Some(h) = look_ahead(sim, u, &cap, want, side, &open) {
            *slide = 0;
            return h;
        }
    }
    let stop = stop_ahead(sim, u, &cap, want);
    if stop.is_some() {
        nt.sweep_hits = 1;
    }
    // Card MOUTH2: the way is shut by a door that is opening and by nothing
    // else — on at the point, and whatever was being gone round is dropped
    // (`steer.rs`'s header).
    if stop.is_some_and(|s| s.kind == StopKind::Door) {
        clear(slide, rd);
        return (want, SteerPick::Fwd);
    }
    let n = match stop.map(|s| s.normal) {
        Some(n) => n,
        None if floor_ahead(sim, u, want, low) => {
            if rd.live() {
                // THE LEAVE RULE: the obstacle is left for the straight way
                // when that way, as far as it is seen to be free, ends
                // nearer the aim point than the bot has been since it met
                // the obstacle. Until then it goes on along the obstacle,
                // and round its end when the wall beside it stops.
                let reach = dist.fmin(LEAVE_LOOK);
                let free = sim
                    .collision
                    .wall_sweep(&cap, want, reach)
                    .map_or(reach, |(t, _)| t);
                let h = rd.dir;
                if dist - free > rd.meet - LEAVE_STEP && h != Vec3::ZERO {
                    let w = Vec3::new(-h.z, 0.0, h.x) * f32::from(*slide);
                    if sim.collision.wall_sweep(&cap, w, SIDE_PROBE).is_none() {
                        let turn = (h + w).normalize_or_zero();
                        if turn != Vec3::ZERO && open(turn) && level(turn, rd.y0) {
                            rd.dir = turn;
                            return (turn, SteerPick::Slide);
                        }
                    }
                    if let Some(dir) = follow(h, *slide, rd.y0) {
                        rd.dir = dir;
                        return (dir, SteerPick::Slide);
                    }
                }
                clear(slide, rd);
                return (want, SteerPick::Fwd);
            }
            // A side that was only asked for (the stuck window's) is spent
            // on an open way.
            *slide = 0;
            return (want, SteerPick::Fwd);
        }
        // A drop ahead: go round it as round a wall facing back at us.
        None => -want,
    };
    // Which way round: the wall tangent `want - (want.n)n` leans toward the
    // aim point on its own, so its sign about the wall is the answer — the
    // FIRST time. After that the side is the commitment's.
    let along = Vec3::new(-n.z, 0.0, n.x);
    if !rd.live() {
        if *slide == 0 {
            let t = want.dot(along);
            *slide = if t.abs() < 0.1 {
                side
            } else if t < 0.0 {
                -1
            } else {
                1
            };
        }
        let near = if rd.best > 0.0 {
            dist.fmin(rd.best)
        } else {
            dist
        };
        *rd = Round {
            meet: near.fmax(f32::MIN_POSITIVE),
            y0: pos.y,
            best: rd.best,
            aim: rd.aim,
            anchor: rd.anchor,
            ticks: rd.ticks,
            ..Round::default()
        };
    }
    // Card OBSR: a rim barrier is an edge of the level, not a body with a
    // far side — what shuts the way now says which the bot is at.
    rd.rim = stop.is_some_and(|s| s.kind == StopKind::Barrier);
    let t = along * f32::from(*slide);
    if let Some(dir) = follow(t, *slide, rd.y0) {
        rd.dir = dir;
        return (dir, SteerPick::Slide);
    }
    // The committed side is a DEAD END: the other one, once — written back,
    // so the bot goes all the way round on it.
    let other = -t;
    if open(other) && level(other, rd.y0) {
        if !rd.flipped {
            rd.flipped = true;
            *slide = -*slide;
        }
        rd.dir = other;
        return (other, SteerPick::Slide);
    }
    rd.dir = Vec3::ZERO;
    // Both tangents are shut: the fan about `want`, the committed side first
    // at each step.
    for k in 1i8..=4 {
        for s in [*slide, -*slide] {
            let c = rotate_xz(want, f32::from(s) * f32::from(k) * FAN_STEP);
            if open(c) {
                return (c, SteerPick::Fan(s * k));
            }
        }
    }
    if floor_ahead(sim, u, -want, low) {
        return (-want, SteerPick::Back);
    }
    (Vec3::ZERO, SteerPick::Ledge)
}

/// Rule 4: a small body [`LOOK_DIST`] ahead along `want` is passed by the
/// tangent of its disc, when that heading is open. Asked only with no
/// commitment live.
fn look_ahead(
    sim: &Sim,
    u: &crate::unit::Unit,
    cap: &crate::collision::Capsule,
    want: Vec3,
    side: i8,
    open: &impl Fn(Vec3) -> bool,
) -> Option<(Vec3, SteerPick)> {
    // Only the small bodies are asked ([`wall_sweep_small`]): the sweep
    // against every floor and wall inside the look cost 7 % of the whole
    // simulation, to be thrown away when one of those came first.
    //
    // [`wall_sweep_small`]: crate::collision::CollisionWorld::wall_sweep_small
    let (_, n, body) = sim
        .collision
        .wall_sweep_small(cap, want, LOOK_DIST, SMALL_BODY)?;
    // A face that leans is a ramp's or a dune's.
    if n.y.abs() > 0.3 {
        return None;
    }
    let (lo, hi) = (body.aabb.min, body.aabb.max);
    let r = 0.5 * (hi.x - lo.x).fmax(hi.z - lo.z);
    let pos = u.soldier.pos;
    let c = Vec3::new(0.5 * (lo.x + hi.x), pos.y, 0.5 * (lo.z + hi.z));
    let to = Vec3::new(c.x - pos.x, 0.0, c.z - pos.z);
    let len = to.length();
    if len < 1e-3 {
        return None;
    }
    // The disc the body's box lies in, grown by the capsule and the room.
    let grown = r * std::f32::consts::SQRT_2 + crate::unit::SOLDIER_RADIUS + LOOK_CLEAR;
    let d = to / len;
    let perp = Vec3::new(-d.z, 0.0, d.x);
    // The side `want` already passes the centre on; dead on, the tie's.
    let lean = want.dot(perp);
    let s = if lean.abs() < 1e-3 {
        f32::from(side)
    } else {
        lean.signum()
    };
    // (Inside the grown disc the heading is along its rim.)
    let sin = (grown / len).fmin(1.0);
    let cos = (1.0 - sin * sin).fmax(0.0).sqrt();
    let h = d * cos + perp * (s * sin);
    // `want` already clears the disc: the sweep met a corner the disc holds.
    if want.dot(d) <= cos {
        return None;
    }
    open(h).then_some((h, SteerPick::Round))
}

#[cfg(test)]
mod tests;
