//! Ground CTF offense agent and flag escort/fetch helpers for AI goals.

use super::defend::walked;
use super::{
    CtfMember, CtfStep, GoalKind, GoalTarget, ESCORT_JITTER, ESCORT_NEAR, ESCORT_RESEED,
    ESCORT_ROW, ESCORT_SCALE, ESCORT_SIDE, ESCORT_SLOTS,
};
use crate::sim::Sim;
use crate::unit::{Controller, UnitHandle};
use glam::{Vec3, Vec3Swizzles};

/// The CTF offense agent of every CTFOffense member, in unit order. A new
/// state starts a new defend helper (`FUN_002c53c8` builds it on entry to
/// states 6 and 7).
///
/// PROVISIONAL (ours): a state's test runs at the member's think
/// (`FUN_002c5a88` on the agent's clock); the fight (state 8, entered from
/// the message handler `FUN_002c5e38`) is the port's fight, and the aim on
/// the way (`FUN_002c58b0`) the port's aim. replace: state 8 and
/// `FUN_002c58b0`.
pub(super) fn ctf_agents(sim: &mut Sim) {
    let n = sim.units.len();
    sim.ai_goals.ctf.resize(n, None);
    for i in 0..n {
        let prev = sim.ai_goals.ctf[i];
        let next = ctf_agent(sim, i);
        let key = |m: Option<CtfMember>| m.map(|m| (m.goal, m.life, m.step));
        if key(next) != key(prev) {
            if let Some(h) = sim.ai_goals.hold.get_mut(i) {
                *h = None;
            }
        }
        sim.ai_goals.ctf[i] = next;
    }
    for i in 0..n {
        let Some(mut m) = sim.ai_goals.ctf[i] else {
            continue;
        };
        let Some(c) = m.carrier.filter(|_| m.step == CtfStep::Escort) else {
            continue;
        };
        let slot = sim.ai_goals.ctf[..i]
            .iter()
            .flatten()
            .filter(|o| o.step == CtfStep::Escort && o.carrier == Some(c))
            .count();
        m.offset = escort_offset(c, slot, sim.tick);
        sim.ai_goals.ctf[i] = Some(m);
    }
}

/// `FUN_002c5a88`'s tests and `FUN_002c53c8` state 1's choice for unit
/// slot `i`. `None` (no flag: state 100) leaves the bot standing.
fn ctf_agent(sim: &Sim, i: usize) -> Option<CtfMember> {
    let u = &sim.units[i];
    if !u.alive || u.controller != Controller::Ai {
        return None;
    }
    let g = sim
        .ai_goals
        .of(i, u.gen)
        .filter(|g| matches!(g.kind, GoalKind::CtfOffense | GoalKind::CtfDefense))?;
    if g.kind == GoalKind::CtfDefense {
        let Some(GoalTarget::Flag(f)) = g.target else {
            return None;
        };
        let flag = sim.ctf.as_ref()?.flags.get(usize::from(f))?;
        let carrier = flag.carrier();
        let step = match flag.status {
            crate::sim::ctf::FlagStatus::AtHome => CtfStep::Guard,
            crate::sim::ctf::FlagStatus::Dropped { .. } => CtfStep::Fetch,
            crate::sim::ctf::FlagStatus::Carried { .. } => CtfStep::Chase,
        };
        return Some(CtfMember {
            goal: g.id,
            life: u.gen,
            step,
            carrier,
            offset: Vec3::ZERO,
        });
    }
    let Some(GoalTarget::Ctf { flag: Some(f), .. }) = g.target else {
        return None;
    };
    let flag = sim.ctf.as_ref()?.flags.get(usize::from(f))?;
    let me = sim.handle(i);
    let carrier = flag.carrier();
    let team_of = |c: UnitHandle| sim.units.get(c.index as usize).map(|o| o.team);
    let mine = carrier == Some(me);
    let friend =
        carrier.is_some_and(|c| c != me && team_of(c).is_some_and(|t| sim.allied(u.team, t)));
    let enemy = carrier.is_some_and(|c| team_of(c).is_some_and(|t| sim.hostile(u.team, t)));
    let prev = sim.ai_goals.ctf[i].filter(|m| m.goal == g.id && m.life == u.gen);
    let thinks = sim.tick > 0 && u.ai.last_think == sim.tick - 1;
    let stays = |step: CtfStep| match step {
        CtfStep::Fetch => carrier.is_none() && !walked(u, flag.current_pos),
        CtfStep::Carry => mine,
        CtfStep::Escort => friend,
        CtfStep::Chase => enemy,
        CtfStep::Guard => !friend,
        CtfStep::Cover => !mine && carrier.is_some(),
        CtfStep::Hold => match carrier {
            None => {
                flag.allow_ai_pickup
                    && one_flag_spare(sim, i, u, g.id, flag.current_pos, ONE_FLAG_FETCH_SLOTS)
            }
            Some(c) => {
                enemy && one_flag_spare(sim, i, u, g.id, carrier_pos(sim, c), ONE_FLAG_CHASE_SLOTS)
            }
        },
    };
    let step = match prev {
        Some(m) if !thinks || stays(m.step) => m.step,
        _ => match carrier {
            None if flag.allow_ai_pickup => {
                if one_flag_spare(sim, i, u, g.id, flag.current_pos, ONE_FLAG_FETCH_SLOTS) {
                    CtfStep::Hold
                } else {
                    CtfStep::Fetch
                }
            }
            None => CtfStep::Guard,
            Some(_) if mine => CtfStep::Carry,
            // OURS (card GCTF): in a ground 1-flag round every friend escorts
            // the carrier, behind him in the original's formation (one more
            // row every two escorts), where the original lets 4 within 50 m
            // escort ([`ESCORT_SLOTS`], [`ESCORT_NEAR`]) and the rest defend
            // the flag. measure: PS2 bots-only 1-flag captures a round.
            Some(_) if friend && one_flag_ground(sim) => CtfStep::Escort,
            Some(c) if friend => {
                let near = sim.unit(c).is_some_and(|o| {
                    o.soldier.pos.distance_squared(u.soldier.pos) < ESCORT_NEAR * ESCORT_NEAR
                });
                let escorts = sim
                    .ai_goals
                    .ctf
                    .iter()
                    .enumerate()
                    .filter(|(j, o)| {
                        *j != i
                            && o.is_some_and(|o| o.step == CtfStep::Escort && o.carrier == Some(c))
                            && sim.units.get(*j).is_some_and(|o| o.team == u.team)
                    })
                    .count();
                if near && escorts < ESCORT_SLOTS {
                    CtfStep::Escort
                } else {
                    CtfStep::Cover
                }
            }
            Some(c) => {
                if one_flag_spare(sim, i, u, g.id, carrier_pos(sim, c), ONE_FLAG_CHASE_SLOTS) {
                    CtfStep::Hold
                } else {
                    CtfStep::Chase
                }
            }
        },
    };
    let offset = match prev {
        // A Hold member keeps the point he took when the step began.
        Some(m) if step == CtfStep::Hold && m.step == CtfStep::Hold => m.offset,
        _ if step == CtfStep::Hold => match g.target {
            Some(GoalTarget::Ctf { region, .. }) => {
                hold_point(sim, i, u, flag.home_pos, region).unwrap_or(Vec3::ZERO)
            }
            _ => Vec3::ZERO,
        },
        _ => prev.map_or(Vec3::ZERO, |m| m.offset),
    };
    Some(CtfMember {
        goal: g.id,
        life: u.gen,
        step,
        carrier,
        offset,
    })
}

/// OURS (card GCTF): where a ground 1-flag Hold member stands: this share
/// of the way from the flag's home to the region his side carries to, plus
/// [`ONE_FLAG_HOLD_SPREAD`] for every other member (three rows), so the
/// spare members wait on the carry way ahead of the flag instead of in the
/// region in the enemy's spawn. measure: tat3 1-flag captures a round (card
/// GCTF).
pub const ONE_FLAG_HOLD_OUT: f32 = 0.4;
pub const ONE_FLAG_HOLD_SPREAD: f32 = 0.1;

/// OURS (card GCTF): a ground 1-flag Hold member walks on past an enemy he
/// sees, shooting as he goes, until he is this close (m) to the region his
/// side carries to ([`ctf_keeps_walking`]).
pub const ONE_FLAG_HOLD_WALK: f32 = 30.0;

/// Whether this is a ground 1-flag round outside a campaign (card GCTF).
fn one_flag_ground(sim: &Sim) -> bool {
    ground_ctf(sim)
        && sim
            .ctf
            .as_ref()
            .is_some_and(|s| s.mode == crate::sim::CtfMode::OneFlag)
}

/// Hold member `i`'s point: [`ONE_FLAG_HOLD_OUT`] (and his row's
/// [`ONE_FLAG_HOLD_SPREAD`]) of the planning graph's way from the flag's
/// home `from` to `region`, the routing table's first choice at every hub
/// (no draw), moved out of any barrier. `None` with no graph or no way.
fn hold_point(
    sim: &Sim,
    i: usize,
    u: &crate::unit::Unit,
    from: Vec3,
    region: Vec3,
) -> Option<Vec3> {
    let g = sim.nav.as_ref()?;
    let m = crate::ai::route::mover(sim, u);
    let dest = crate::ai::route::unit_goal_hub(sim, g, m, region)?;
    let mut cur = crate::ai::route::unit_goal_hub(sim, g, m, from)?;
    let mut way = vec![from];
    let mut arc = None;
    for _ in 0..g.hubs.len().min(64) {
        way.push(g.hub(cur)?.pos);
        if cur == dest {
            break;
        }
        let (a, next) = g.next_hop(cur, dest, m, arc, None, 0)?;
        arc = Some(a);
        cur = next;
    }
    way.push(region);
    let total: f32 = way
        .windows(2)
        .map(|w| crate::nav::xz_dist(w[0], w[1]))
        .sum();
    let mut ahead = total * (ONE_FLAG_HOLD_OUT + (i % 3) as f32 * ONE_FLAG_HOLD_SPREAD);
    for w in way.windows(2) {
        let leg = crate::nav::xz_dist(w[0], w[1]);
        if leg >= ahead {
            let p = w[0] + (w[1] - w[0]) * (ahead / crate::fmath::max(leg, 1e-3));
            let q = g.clear_goal(p.xz(), crate::unit::SOLDIER_RADIUS, crate::nav::SOLDIER);
            return Some(Vec3::new(q.x, w[1].y, q.y));
        }
        ahead -= leg;
    }
    Some(region)
}

/// OURS (card GCTF): how many members of a team go for the flag in a
/// ground 1-flag round: the nearest fetch it while nobody carries, and the
/// nearest chase an enemy carrier. The original sends every CTF offense
/// member (state 2 and state 5, checked against the original game); with 16
/// a side every pickup was made in a crowd of both teams, carriers lived a
/// few seconds and most 1-flag rounds ended with under one capture. The rest
/// hold the point they carry to ([`CtfStep::Hold`]). measure: PS2 bots-only
/// 1-flag captures a round.
pub const ONE_FLAG_FETCH_SLOTS: usize = 4;
pub const ONE_FLAG_CHASE_SLOTS: usize = 2;

/// Where carrier `c` is (his vehicle when mounted).
fn carrier_pos(sim: &Sim, c: UnitHandle) -> Vec3 {
    sim.unit(c).map_or(Vec3::ZERO, |o| {
        o.mount
            .and_then(|m| sim.vehicle(m.vehicle))
            .map_or(o.soldier.pos, |v| v.pos)
    })
}

/// Whether unit slot `i` (`u`) is past [`ONE_FLAG_FETCH_SLOTS`] / [`ONE_FLAG_CHASE_SLOTS`] for the flag at
/// `at` in a ground 1-flag round: that many members of his goal stand
/// nearer to it (ties: the lower slot).
fn one_flag_spare(
    sim: &Sim,
    i: usize,
    u: &crate::unit::Unit,
    goal: u32,
    at: Vec3,
    slots: usize,
) -> bool {
    let one_flag = sim
        .ctf
        .as_ref()
        .is_some_and(|s| s.mode == crate::sim::CtfMode::OneFlag);
    if !one_flag || !ground_ctf(sim) {
        return false;
    }
    let mine = u.soldier.pos.distance_squared(at);
    let nearer = sim
        .units
        .iter()
        .enumerate()
        .filter(|(j, o)| {
            *j != i
                && o.alive
                && o.team == u.team
                && o.controller == Controller::Ai
                && sim.ai_goals.of(*j, o.gen).is_some_and(|g| g.id == goal)
                && {
                    let d = o.soldier.pos.distance_squared(at);
                    d < mine || (d == mine && *j < i)
                }
        })
        .count();
    nearer >= slots
}

/// `FUN_002e0610` kind 3 times [`ESCORT_SCALE`]: escort `slot`'s place
/// behind carrier `c`, in his frame (the port's local +Z is behind him, as
/// the disc's -Z is).
///
/// PROVISIONAL: the disc seeds its draw with the carrier's address and the
/// clock; the port draws per carrier, slot and 8 s window. The slot is the
/// escort's order among the carrier's escorts in unit order (the disc's
/// claim table order). trace: the frame `FUN_002bc800` applies the place in.
fn escort_offset(c: UnitHandle, slot: usize, tick: u64) -> Vec3 {
    let window = tick / ESCORT_RESEED;
    let draw = |axis: u32| {
        let salt = crate::ai::SALT_FORMATION ^ ((slot as u32) << 4 | axis);
        crate::ai::unit_unit(c.index, window, c.gen, salt) * 2.0 - 1.0
    };
    let side = if slot % 2 == 1 {
        -ESCORT_SIDE
    } else {
        ESCORT_SIDE
    };
    let row = (slot / 2) as f32 + ESCORT_ROW;
    Vec3::new(
        side + draw(1) * ESCORT_JITTER,
        0.0,
        row + draw(2) * ESCORT_JITTER,
    ) * ESCORT_SCALE
}

/// A fetcher this close to its flag ignores an enemy it sees, m (the
/// PS2's 100 m^2 test in `FUN_002c5e38`).
pub const CTF_FETCH_IGNORE: f32 = 10.0;

/// Whether ground CTF member `h` keeps walking when he sees an enemy
/// instead of stopping to fight: the original's CTF agent message handler
/// (`FUN_002c5e38`, checked against the original game) keeps the carrier
/// (state 3) and an escort (state 4) on their walk, shooting as they go
/// (`FUN_002c26b0`), and a fetcher (state 2) within [`CTF_FETCH_IGNORE`] of
/// the flag ignores the sighting; only the other states enter the fight
/// (state 8). A CTFOffense fetcher farther out does enter it, but the
/// agent's update (`FUN_002c5a88`, state 8, checked against the original
/// game) sends the fight back to state 1 while the flag is in his own hands
/// or nobody's, and state 1 picks the fetch again: while the flag lies
/// uncarried the fight lasts one agent update and the fetcher walks on.
/// PROVISIONAL: that one update (0.8 s) of fight is not modelled; the
/// fetcher keeps walking throughout. measure: a PS2 fetcher's stop per
/// sighting on a 2-flag midfield. Ground rounds outside a campaign only, so
/// space and campaign rounds keep the port's fight as before.
pub fn ctf_keeps_walking(sim: &Sim, h: UnitHandle) -> bool {
    let Some(ctf) = sim
        .ctf
        .as_ref()
        .filter(|c| !c.is_space() && !sim.battle.campaign_rules)
    else {
        return false;
    };
    let Some(m) = sim.ai_goals.ctf_of(h) else {
        return false;
    };
    match m.step {
        CtfStep::Carry | CtfStep::Escort => true,
        CtfStep::Hold => {
            match (
                sim.ai_goals
                    .of(h.index as usize, h.gen)
                    .and_then(|g| g.target),
                sim.unit(h),
            ) {
                (Some(GoalTarget::Ctf { region, .. }), Some(u)) => {
                    crate::nav::xz_dist(region, u.soldier.pos) > ONE_FLAG_HOLD_WALK
                }
                _ => false,
            }
        }
        CtfStep::Fetch
            if sim
                .ai_goals
                .of(h.index as usize, h.gen)
                .is_some_and(|g| g.kind == GoalKind::CtfOffense) =>
        {
            true
        }
        CtfStep::Fetch => {
            let flag = match sim
                .ai_goals
                .of(h.index as usize, h.gen)
                .and_then(|g| g.target)
            {
                Some(GoalTarget::Ctf { flag: Some(f), .. }) | Some(GoalTarget::Flag(f)) => {
                    ctf.flags.get(usize::from(f))
                }
                _ => None,
            };
            match (flag, sim.unit(h)) {
                (Some(f), Some(u)) => {
                    f.current_pos.distance_squared(u.soldier.pos)
                        < CTF_FETCH_IGNORE * CTF_FETCH_IGNORE
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Where ground CTF offense member `h` is fetching a flag, while he is: the
/// flag's place now. Ground rounds outside a campaign only (card GCTF).
pub fn ctf_fetch_target(sim: &Sim, h: UnitHandle) -> Option<Vec3> {
    let ctf = sim
        .ctf
        .as_ref()
        .filter(|c| !c.is_space() && !sim.battle.campaign_rules)?;
    let m = sim.ai_goals.ctf_of(h)?;
    if m.step != CtfStep::Fetch {
        return None;
    }
    let g = sim.ai_goals.of(h.index as usize, h.gen)?;
    if g.kind != GoalKind::CtfOffense {
        return None;
    }
    match g.target {
        Some(GoalTarget::Ctf { flag: Some(f), .. }) => {
            ctf.flags.get(usize::from(f)).map(|f| f.current_pos)
        }
        _ => None,
    }
}

/// Whether this is a ground CTF round outside a campaign (card GCTF).
pub fn ground_ctf(sim: &Sim) -> bool {
    sim.ctf
        .as_ref()
        .is_some_and(|c| !c.is_space() && !sim.battle.campaign_rules)
}
