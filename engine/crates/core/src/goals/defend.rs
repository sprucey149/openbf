//! Defend-goal hint holding, noise search, shuffling and target position lookup.

use super::{
    CtfStep, DefendHold, GoalKind, GoalTarget, HoldState, HINT_ANCHOR, HINT_BOX, HINT_COVER,
    HINT_DEFEND, HINT_KEEP, HINT_NEAR, HINT_RETRY, HINT_WAIT, LOOK_FACED, LOOK_HOLD, LOOK_MAX,
    LOOK_MIN, LOOK_REACH, LOOK_TURNS, NOISE_FLOOR, NOISE_HUMAN, NOISE_SEEN, NOISE_SHOT,
    NOISE_SPEED, NOISE_SPEED_MAX, NOISE_UP, NOISE_UP_NEAR, NOISE_WALK, SHUFFLE_BARRIER,
    SHUFFLE_BOX, SHUFFLE_OVER, SHUFFLE_REACH, THINK_FIGHT, THINK_STAND, THINK_WALK,
};
use crate::sim::Sim;
use crate::unit::{Controller, UnitHandle};
use glam::{Vec3, Vec3Swizzles};

/// The defend helper of every Defend member, in unit order (`FUN_002d31a8`
/// on the agent's think clock).
pub(super) fn defend_hints(sim: &mut Sim) {
    let n = sim.units.len();
    sim.ai_goals.hold.resize(n, None);
    for i in 0..n {
        let next = defend_hold(sim, i);
        sim.ai_goals.hold[i] = next;
    }
}

/// Resume defending after an interruption. Keep the reserved hint and
/// check for a nearby position on the first walk update (`FUN_002d2168`).
fn walk(hold: &mut DefendHold) {
    hold.state = HoldState::Walk;
    hold.clock = u64::MAX;
    hold.via = None;
}

/// The mover is done with a walk to `p`: arrived at a destination the
/// request to `p` set (`FUN_002bc2b8` no longer busy).
pub(super) fn walked(u: &crate::unit::Unit, p: Vec3) -> bool {
    u.ai.mv.arrived && crate::nav::xz_dist(u.ai.mv.dest, p) <= crate::ai::ARRIVED_SLACK
}

fn hint_pos(sim: &Sim, k: Option<u32>) -> Option<Vec3> {
    Some(sim.nav.as_ref()?.hints.get(k? as usize)?.pos)
}

/// The end of the walk to hint `k` (state 5, `FUN_002bc378`): the hint,
/// moved out of a barrier it stands in ([`crate::nav::NavGraph::clear_goal`],
/// `FUN_002eefc8`). BF2 DEA1's type "7" hints 14-16 stand in the barriers of
/// the gallery 8.5 m over CAM_CP1's hallway: 14 and 15 move out onto the
/// hallway's floor, so their walks end over [`HINT_NEAR`] from the hint and
/// the helper walks to the target again (state 2); 16 moves out onto the
/// gallery's walkway.
fn hint_goal(sim: &Sim, k: Option<u32>) -> Option<Vec3> {
    let nav = sim.nav.as_ref()?;
    let p = nav.hints.get(k? as usize)?.pos;
    let q = nav.clear_goal(p.xz(), crate::unit::SOLDIER_RADIUS, crate::nav::SOLDIER);
    Some(Vec3::new(q.x, p.y, q.y))
}

/// PROVISIONAL (ours): the helper's state 2 also walks again when the bot is
/// over 50 m from a target that has moved more than 25 m from the walk's end
/// (`FUN_002d2d30`, 5 m in state 3); the port's walk re-reads the target at
/// every think instead, so a moved target does not restart the clock.
/// replace: `FUN_002d2d30` with the walk's end kept.
fn defend_hold(sim: &Sim, i: usize) -> Option<DefendHold> {
    let u = &sim.units[i];
    if !u.alive || u.controller != Controller::Ai {
        return None;
    }
    let g = sim.ai_goals.of(i, u.gen)?;
    let held = match g.kind {
        GoalKind::Defend => g.target?,
        GoalKind::CtfOffense => match (sim.ai_goals.ctf_of(sim.handle(i))?.step, g.target?) {
            (CtfStep::Guard | CtfStep::Cover, GoalTarget::Ctf { flag: Some(f), .. }) => {
                GoalTarget::Flag(f)
            }
            (CtfStep::Hold, GoalTarget::Ctf { region, .. }) => {
                let at = sim.ai_goals.ctf_of(sim.handle(i))?.offset;
                GoalTarget::Point(if at != Vec3::ZERO { at } else { region })
            }
            _ => return None,
        },
        GoalKind::CtfDefense => match (sim.ai_goals.ctf_of(sim.handle(i))?.step, g.target?) {
            (CtfStep::Guard, GoalTarget::Flag(f)) => GoalTarget::Flag(f),
            _ => return None,
        },
        _ => return None,
    };
    let target = target_pos(sim, held)?;
    let tick = sim.tick;
    let mut hold = sim.ai_goals.hold[i]
        .filter(|h| h.goal == g.id && h.life == u.gen)
        .unwrap_or(DefendHold {
            goal: g.id,
            life: u.gen,
            state: HoldState::Walk,
            anchor: Vec3::ZERO,
            clock: u64::MAX,
            hint: None,
            stamp: 0,
            via: None,
            end: Vec3::ZERO,
            last: tick,
            next: tick,
            noise: Vec3::ZERO,
            since: 0,
            gaze: Vec3::ZERO,
            turn: 0.0,
            turns: 0,
            until: None,
        });
    if u.ai.behaviour == crate::ai::Behaviour::Fight {
        hold.state = HoldState::Fight;
        return Some(hold);
    }
    if hold.state == HoldState::Fight {
        walk(&mut hold);
        hold.last = tick;
        hold.next = tick;
    }
    if hold.via.is_some_and(|v| walked(u, v)) {
        hold.via = None;
    }
    if !matches!(hold.state, HoldState::Noise | HoldState::Look) {
        if let Some(p) = noise(sim, i) {
            hold.state = HoldState::Noise;
            hold.via = None;
            hold.noise = p;
            hold.since = tick;
            hold.next = tick;
        }
    }
    if tick < hold.next {
        return Some(hold);
    }
    let dt = tick - hold.last;
    hold.last = tick;
    match hold.state {
        HoldState::Walk => {
            let saber = |c: usize| sim.weapon_classes.get(c).is_some_and(|w| w.saber.is_some());
            let melee = saber(u.weapon_class) || u.held.iter().any(|w| saber(w.class));
            if u.mount.is_none() && !melee {
                search(sim, &mut hold, target, dt);
            }
        }
        HoldState::ToHint | HoldState::Shuffle => {
            hold.stamp = tick;
            if !moved(&mut hold, target) && hold.via.is_none() {
                let end = match hold.state {
                    HoldState::Shuffle => Some(hold.end),
                    _ => hint_goal(sim, hold.hint),
                };
                if end.is_none_or(|e| walked(u, e)) {
                    let near = hint_pos(sim, hold.hint).is_some_and(|h| {
                        h.distance_squared(u.soldier.pos) <= HINT_NEAR * HINT_NEAR
                    });
                    if near {
                        hold.state = HoldState::AtHint;
                    } else {
                        walk(&mut hold);
                    }
                }
            }
        }
        HoldState::AtHint => {
            hold.stamp = tick;
            let draw = crate::ai::unit_rand(i as u32, tick, u.gen, crate::ai::SALT_DEFEND) % 101;
            if !moved(&mut hold, target) && draw > SHUFFLE_OVER {
                shuffle(sim, i, &mut hold);
            }
        }
        HoldState::Noise => {
            if walked(u, hold.noise) || tick > hold.since + NOISE_WALK {
                hold.state = HoldState::Look;
                hold.noise = u.soldier.pos;
                hold.since = tick;
                hold.turns = 0;
                hold.until = None;
                let unit = crate::ai::unit_unit(i as u32, tick, u.gen, crate::ai::SALT_DEFEND ^ 5);
                let a = (LOOK_MIN + (LOOK_MAX - LOOK_MIN) * unit).to_radians();
                let left =
                    crate::ai::unit_rand(i as u32, tick, u.gen, crate::ai::SALT_DEFEND ^ 6) & 1;
                look(u, &mut hold, if left != 0 { a } else { -a });
            }
        }
        HoldState::Look => {
            let to = (hold.gaze - u.soldier.pos).xz();
            let (fwd, _, _) = u.aim_frame();
            let faced = to.normalize_or_zero().dot(fwd.xz().normalize_or_zero()) > LOOK_FACED;
            if hold.until.is_none() && faced {
                hold.until = Some(tick + (LOOK_HOLD * crate::TICK_HZ as f32) as u64);
            }
            if hold.until.is_some_and(|t| tick > t) {
                if hold.turns < LOOK_TURNS {
                    let turn = hold.turn * -2.0;
                    look(u, &mut hold, turn);
                } else {
                    walk(&mut hold);
                }
            }
        }
        HoldState::Fight => {}
    }
    let stand = match hold.state {
        HoldState::ToHint | HoldState::AtHint => true,
        HoldState::Walk => u.ai.mv.arrived,
        HoldState::Shuffle | HoldState::Fight | HoldState::Noise | HoldState::Look => false,
    };
    let factor = match hold.state {
        HoldState::Noise | HoldState::Look => THINK_FIGHT,
        _ if stand => THINK_STAND,
        _ => THINK_WALK,
    };
    let level = sim.self_level(u.soldier.pos, u.ai_eye(), u.aim_frame().0);
    let secs = factor * crate::sim::self_turrets::LEVEL_THINK[level];
    hold.next = tick + (secs * crate::TICK_HZ as f32) as u64;
    Some(hold)
}

/// `FUN_002cef98`: the next look point, [`LOOK_REACH`] along the bot's
/// facing turned by `turn` about the vertical, at its own height.
fn look(u: &crate::unit::Unit, hold: &mut DefendHold, turn: f32) {
    let (s, c) = crate::fmath::sin_cos(u.soldier.yaw + turn);
    hold.gaze = u.soldier.pos + Vec3::new(-s, 0.0, -c) * LOOK_REACH;
    hold.turn = turn;
    hold.turns += 1;
    hold.until = None;
}

/// A defender on foot investigates a noise from a hostile unit. A shot
/// carries farther than footsteps. The defender walks toward the first
/// eligible sound in unit order and approaches as far as the terrain
/// allows. See `FUN_002de708`, `FUN_002a8ef0`, and `FUN_002ce648`.
///
/// PROVISIONAL. The port uses fixed hearing checks for humans and handles
/// close sightings in the vision pass. replace: trace weapon noise range,
/// shot timing, human hearing cadence and the eligibility checks in
/// `FUN_002de708`, `FUN_002accb0`, and `FUN_002a9e38`.
fn noise(sim: &Sim, i: usize) -> Option<Vec3> {
    let u = &sim.units[i];
    if u.mount.is_some() {
        return None;
    }
    let tick = sim.tick;
    let nav = sim.nav.as_ref()?;
    sim.units.iter().enumerate().find_map(|(j, o)| {
        if j == i || !o.alive || o.mount.is_some() || !sim.hostile(o.team, u.team) {
            return None;
        }
        let human = o.controller != Controller::Ai || o.is_human();
        let every = if human {
            NOISE_HUMAN
        } else {
            crate::ai::THINK_PERIOD
        };
        let pass = if human {
            tick.is_multiple_of(NOISE_HUMAN)
        } else {
            tick > 0 && o.ai.last_think == tick - 1
        };
        if !pass {
            return None;
        }
        let fired = tick
            .checked_sub(o.last_shot_tick)
            .is_some_and(|d| d < every);
        let r = if fired {
            NOISE_SHOT
        } else {
            let v = crate::fmath::min(o.soldier.vel.length() * NOISE_SPEED, NOISE_SPEED_MAX);
            crate::fmath::max(crate::fmath::min(v, NOISE_SHOT), NOISE_FLOOR)
        };
        let d = o.soldier.pos - u.soldier.pos;
        let d2 = d.length_squared();
        let up = d.normalize_or_zero().y.abs() >= NOISE_UP;
        let heard = d2 <= r * r && (!up || d2 < NOISE_UP_NEAR * NOISE_UP_NEAR);
        if !heard || d2 <= NOISE_SEEN * NOISE_SEEN {
            return None;
        }
        let q = nav.clear_goal(
            o.soldier.pos.xz(),
            crate::unit::SOLDIER_RADIUS,
            crate::nav::SOLDIER,
        );
        Some(Vec3::new(q.x, o.soldier.pos.y, q.y))
    })
}

/// `FUN_002d3118`: a target more than [`HINT_ANCHOR`] from the anchor moves
/// the anchor there and sends the helper back to its walk.
fn moved(hold: &mut DefendHold, target: Vec3) -> bool {
    if hold.anchor.distance_squared(target) <= HINT_ANCHOR * HINT_ANCHOR {
        return false;
    }
    hold.anchor = target;
    walk(hold);
    true
}

/// `FUN_002d2f98`: the clock runs while the target stays within
/// [`HINT_ANCHOR`] of the anchor (a farther one moves the anchor and zeroes
/// it); past [`HINT_WAIT`] it is set back by [`HINT_RETRY`] and the nearest
/// free hint is taken (`FUN_002d2e40`: stamped, state 5).
fn search(sim: &Sim, hold: &mut DefendHold, target: Vec3, dt: u64) {
    if hold.anchor.distance_squared(target) < HINT_ANCHOR * HINT_ANCHOR {
        hold.clock = hold.clock.saturating_add(dt);
    } else {
        hold.clock = 0;
        hold.anchor = target;
    }
    if hold.clock <= HINT_WAIT {
        return;
    }
    hold.clock = HINT_WAIT - HINT_RETRY;
    if let Some(k) = free_hint(sim, target) {
        hold.hint = Some(k);
        hold.stamp = sim.tick;
        hold.state = HoldState::ToHint;
    }
}

/// `FUN_002a62e0` over `FUN_002ade38`: hint `k` is taken while any unit's
/// last stamp on it, the asking unit's own included, is under [`HINT_KEEP`]
/// old. OURS: a commander defender's spot on it also holds it.
/// replace: measure how long the PS2 keeps a hint reserved after its holder
/// stops stamping it, then drop the defender hold if it is not needed.
fn taken(sim: &Sim, k: u32, at: Vec3) -> bool {
    let tick = sim.tick;
    sim.ai_goals
        .hold
        .iter()
        .flatten()
        .any(|h| h.hint == Some(k) && tick < h.stamp.saturating_add(HINT_KEEP))
        || sim.commander.iter().any(|plan| {
            (0..sim.units.len()).any(|j| {
                plan.spot(j as u32)
                    .is_some_and(|(p, _)| p.distance_squared(at) < 0.01)
            })
        })
}

/// `FUN_002d2e40` over the type "7" query, then over the Cover one: the
/// nearest free hint to `target` in the [`HINT_BOX`]. PROVISIONAL (ours):
/// the disc's query returns at most 30 hints in its tree's order, and a hint
/// is also taken by a unit stamping it for a fight or a snipe stand; every
/// hint in the box is a candidate here and only the Defend members' stamps
/// count. replace: the tree's order and the hint stamps of the other
/// helpers.
fn free_hint(sim: &Sim, target: Vec3) -> Option<u32> {
    let nav = sim.nav.as_ref()?;
    for kind in [HINT_DEFEND, HINT_COVER] {
        let mut best: Option<(f32, usize)> = None;
        for (k, h) in nav.hints.iter().enumerate() {
            let d = h.pos - target;
            let out = d.x.abs() > HINT_BOX || d.y.abs() > HINT_BOX || d.z.abs() > HINT_BOX;
            if h.kind != kind || out {
                continue;
            }
            let d2 = d.length_squared();
            if best.is_none_or(|(b, _)| d2 < b) && !taken(sim, k as u32, h.pos) {
                best = Some((d2, k));
            }
        }
        if let Some((_, k)) = best {
            return Some(k as u32);
        }
    }
    None
}

/// A defender occasionally looks for a reachable hint near its current
/// position. Nearby barrier corners offer places to search from, and a bot
/// keeps its current hint if it finds no better position (`FUN_002d2168`).
///
/// PROVISIONAL. Search uses map index order and movement uses the usual
/// route planner. replace: trace the original query order, barrier
/// clearance (`FUN_002eed40`), and movement flags for a direct step.
fn shuffle(sim: &Sim, i: usize, hold: &mut DefendHold) {
    let u = &sim.units[i];
    let (me, tick, gen) = (i as u32, sim.tick, u.gen);
    let draw = |k: u32| crate::ai::unit_rand(me, tick, gen, crate::ai::SALT_DEFEND ^ k);
    let unit = |k: u32| crate::ai::unit_unit(me, tick, gen, crate::ai::SALT_DEFEND ^ k);
    let pos = u.soldier.pos;
    let r = crate::unit::SOLDIER_RADIUS;
    let ty = crate::nav::SOLDIER;
    let Some(nav) = sim.nav.as_ref() else {
        return;
    };
    let mut via = None;
    if draw(1) & 1 != 0 {
        let near = nav
            .barriers
            .iter()
            .find(|b| b.blocks(ty) && b.contains_r(pos.xz(), SHUFFLE_BARRIER));
        if let Some(b) = near {
            let first = draw(2) & 3;
            via = (0..4)
                .map(|k| b.corner(r * 1.1 + 0.5, first + k))
                .find(|c| !nav.leg_hits_barrier(pos.xz(), *c, r, ty))
                .map(|c| Vec3::new(c.x, pos.y, c.y));
        }
    }
    let via = via.unwrap_or_else(|| {
        let step = |k: u32| (unit(k) - 0.5) * 2.0 * SHUFFLE_REACH;
        let to = Vec3::new(pos.x + step(3), pos.y, pos.z + step(4));
        let t = nav.barrier_stop(pos.xz(), to.xz(), ty);
        if t >= 1.0 {
            return to;
        }
        let d = to - pos;
        let len = d.length();
        pos + d * (crate::fmath::max(t * len - r, 0.0) / crate::fmath::max(len, f32::EPSILON))
    });
    let next = nav
        .hints
        .iter()
        .enumerate()
        .filter(|(_, h)| {
            let d = h.pos - via;
            h.kind == HINT_DEFEND
                && d.x.abs() <= SHUFFLE_BOX
                && d.y.abs() <= SHUFFLE_BOX
                && d.z.abs() <= SHUFFLE_BOX
        })
        .take(10)
        .find(|(k, h)| {
            !taken(sim, *k as u32, h.pos) && !nav.leg_hits_barrier(via.xz(), h.pos.xz(), r, ty)
        });
    hold.end = pos;
    if let Some((k, h)) = next {
        hold.hint = Some(k as u32);
        hold.stamp = tick;
        hold.end = h.pos;
    }
    hold.via = Some(via);
    hold.state = HoldState::Shuffle;
}

/// Where unit `h`'s defend helper walks or stands, and the stances it
/// allows there, while it has a hint to go to, and where it heard a noise
/// (the walk there, then the stop); `None` while it walks to its target or
/// fights.
pub fn defend_walk(sim: &Sim, h: UnitHandle) -> Option<(Vec3, u8)> {
    let hold = sim.ai_goals.hold_of(h)?;
    if matches!(hold.state, HoldState::Noise | HoldState::Look) {
        return Some((hold.noise, 0));
    }
    let hint = sim.nav.as_ref()?.hints.get(hold.hint? as usize)?;
    match hold.state {
        HoldState::ToHint | HoldState::AtHint => {
            Some((hint_goal(sim, hold.hint)?, hint.stance_mask))
        }
        HoldState::Shuffle => Some(match hold.via {
            Some(v) => (v, 0),
            None if hold.end.distance_squared(hint.pos) < 0.01 => (hint.pos, hint.stance_mask),
            None => (hold.end, 0),
        }),
        HoldState::Walk | HoldState::Fight | HoldState::Noise | HoldState::Look => None,
    }
}

/// Where unit `h`'s combat helper looks while it stands after a noise
/// (state 3, `FUN_002cef98`).
pub fn defend_look(sim: &Sim, h: UnitHandle) -> Option<Vec3> {
    let hold = sim.ai_goals.hold_of(h)?;
    (hold.state == HoldState::Look).then_some(hold.gaze)
}

/// Where a Defend member holds: the post, the player, the station, the
/// object or the flag; a CTFOffense goal's region.
pub fn target_pos(sim: &Sim, t: GoalTarget) -> Option<Vec3> {
    match t {
        GoalTarget::Post(c) => sim.cps.get(c as usize).map(|c| c.def.pos),
        GoalTarget::Unit(h) => sim.unit(h).map(|u| u.soldier.pos),
        GoalTarget::Point(p) => Some(p),
        GoalTarget::Station(s) => sim
            .stations
            .get(usize::from(s))
            .filter(|s| !s.destroyed)
            .map(|s| Vec3::new(s.sphere_centre.x, s.pos.y, s.sphere_centre.z)),
        GoalTarget::Ctf { region, .. } => Some(region),
        GoalTarget::Flag(f) => Some(sim.ctf.as_ref()?.flags.get(usize::from(f))?.current_pos),
    }
}
