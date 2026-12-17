//! The MOVER of a bot on foot: [`run`] turns the tick's one [`MoveRequest`]
//! into the move sticks — the commitment to a destination and the ARRIVED
//! latch (card MOVR: at the post, on a held position, on a point walked
//! straight at), the stand in hold range, the walk block (the side-step
//! offset, the steering's heading picked every third tick and held, the
//! short step, the last step's scale, a lost bot's jump), the routeless
//! dodge's strafe, the D13 stance controller and the dodge as a roll — and
//! then calls the navigator's stuck window ([`progress`]) and keeps a lost
//! bot's return window and the last resort's watch ([`super::stall`]). It
//! answers the walk's outcome ([`Walk`]). Card
//! SPL11, `analysis/bot-design.md` 3 and 4.7: this is the ONLY writer of a
//! foot soldier's `pad.lx` / `pad.ly` and of ROLL_STANCE and JUMP. The
//! heading itself is the avoidance's ([`super::avoid::pick`], card OBST). The
//! arrival, deadband, blocked-walk, short step and hold range tests are in
//! mover/tests.rs.

use super::avoid;
use super::brain::behaviours::recover::lost_jump;
use super::brain::intent::Acts;
use super::brain::Tick;
use super::route::{progress, sidestep_tick, sub_point};
use super::state::{AiState, HoldState, NavTick, SteerPick, Walk, WalkAsk};
use super::steer::floor_ahead;
use super::{
    ARRIVED_SLACK, CORNER_ARRIVE, DEST_DEADBAND, HEADING_PERIOD, HOLD_BLOCKED, HOLD_ENDGAME,
    HOLD_WALK_DIST, HOLD_WALK_STICK, LEDGE_DROP, LOST_DOWN, SIDESTEP_OFFSET, STUCK_PROGRESS,
    STUCK_WINDOW,
};
use crate::cp::CommandPost;
use crate::fmath;
use crate::fmath::FloatExt;
use crate::nav;
use crate::sim::{buttons, PadState, Sim};
use crate::soldier::Stance;
use glam::Vec3;

/// What the running behaviour asks of the mover this tick — exactly one a
/// tick (`brain::think`): today's priority chain as one value.
#[derive(Clone, Copy)]
pub(super) struct MoveRequest<'a> {
    /// Which link of the chain walks the bot ([`WalkAsk::RETURN`] ..
    /// [`WalkAsk::MEND`]), as recorded by the black box.
    pub kind: u8,
    /// The point to walk at this tick (the destination, or the navigator's
    /// point on the way to it); `None` = nowhere to be.
    pub goal: Option<Vec3>,
    /// Card MOVR: the DESTINATION and its arrive radius, when the walk ends
    /// somewhere (a held position, the last leg's point, a post with no
    /// graph). The bot stands once it is there, until this moves by more
    /// than [`DEST_DEADBAND`] or `kind` changes. `None`: a walk with no end
    /// of its own (a leg to a hub, the return to the level, a run from a
    /// grenade, the walk to a vehicle).
    pub arrive: Option<(Vec3, f32)>,
    /// The post the bot is sent to, for the arrival test on the last leg.
    pub post: Option<&'a CommandPost>,
    /// The bot defends that post: it arrives at its defence spot.
    pub defending: bool,
    /// A seen enemy is inside [`super::HOLD_RANGE`]: stand and fight.
    pub in_range: bool,
    /// A lost bot's return point (`goal` is this point then).
    pub ret: Option<Vec3>,
    /// The position held, as the tick's steps left it.
    pub hold: Option<HoldState>,
    /// The bot runs from a grenade.
    pub flee: bool,
    /// The bot has a boarding claim.
    pub boarding: bool,
    /// The bot is in reach of its repair target and ready to use its cutter.
    pub serving: bool,
    /// Excused from the last resort's watch (card RCYC).
    pub excused: bool,
    pub acts: Acts,
}

pub(super) enum MoverMode {
    Serve,
    SupplyCollect((i16, i16)),
    Droideka { stop: bool },
}

pub(super) fn finish(pad: &mut PadState, mode: MoverMode) {
    pad.lx = 0;
    match mode {
        MoverMode::Serve => pad.ly = 0,
        MoverMode::SupplyCollect((lx, ly)) => {
            pad.lx = lx;
            pad.ly = ly;
        }
        MoverMode::Droideka { stop } => {
            pad.buttons &=
                !(buttons::ROLL_STANCE | buttons::JUMP | buttons::SPRINT | buttons::ACTION);
            if stop {
                pad.ly = 0;
            }
        }
    }
}

/// What [`run`] answers: the walk's outcome, and whether the bot stands AT
/// ITS POST (the behaviour's dwell counter reads it).
#[derive(Clone, Copy)]
pub(super) struct Moved {
    pub walk: Walk,
    pub at_post: bool,
}

/// Is this arc one a soldier jumps at the start of? `Arc::JET_JUMP` is `ai::jet`'s.
fn arc_jumps(sim: &Sim, arc: u16) -> bool {
    sim.nav
        .as_ref()
        .and_then(|g| g.arcs.get(usize::from(arc)))
        .is_some_and(|a| a.flags & crate::nav::Arc::JUMP != 0)
}

/// One tick of the mover: the move sticks, the stance, the roll and the jump
/// for `mv`, then the progress books. Card MOVR (`analysis/bot-design.md`
/// 4.7): a bot that has arrived STANDS (the latch and the deadband), the last
/// step is scaled so it does not overshoot (the PS2, `FUN_00249f80`), the
/// heading is picked every [`HEADING_PERIOD`]-th tick and held between, and
/// a progress window with no progress is a FAILED walk ([`Walk::Failed`]) —
/// what is done about it beyond the window's own re-plan and side-step is
/// the behaviour's (the recovery ladder).
pub(super) fn run(
    sim: &Sim,
    tk: &Tick,
    st: &mut AiState,
    mv: &MoveRequest,
    pad: &mut PadState,
    nt: &mut NavTick,
) -> Moved {
    let Tick { me, u, .. } = *tk;
    let pos = u.soldier.pos;
    if super::jet::run(sim, tk, st, mv, pad) {
        return Moved {
            walk: Walk::Following,
            at_post: false,
        };
    }
    let MoveRequest {
        goal,
        post,
        defending,
        ret,
        acts: Acts { roll, .. },
        ..
    } = *mv;
    let (walk_kind, holding, hold) = (mv.kind, mv.hold, mv.in_range);
    let route_leg = st.route().filter(|r| !r.is_last());

    // THE COMMITMENT. A destination within the deadband of the one the mover
    // is committed to (and asked by the same link of the chain) is that one
    // still: a request that barely moves neither restarts the walk nor ends
    // an arrival.
    let same = |p: Vec3| {
        st.mv.kind == mv.kind
            && nav::xz_dist(p, st.mv.dest) <= DEST_DEADBAND
            && (p.y - st.mv.dest.y).abs() <= SPOT_FLOOR_TOL
    };
    match mv.arrive {
        Some((p, _)) if same(p) => {}
        Some((p, _)) => {
            st.mv.dest = p;
            st.mv.kind = mv.kind;
            st.mv.arrived = false;
        }
        None => {
            st.mv.dest = Vec3::ZERO;
            st.mv.kind = 0;
            st.mv.arrived = false;
        }
    }
    let dest = mv.arrive.map(|(_, r)| (st.mv.dest, r));
    // The point walked at: the committed destination when the request walks
    // straight at its own.
    let goal = match (goal, mv.arrive, dest) {
        (Some(g), Some((p, _)), Some((d, _))) if g == p => Some(d),
        _ => goal,
    };

    // ARRIVAL, in XZ, at the destination's radius — on a last leg the PS2's
    // last-node radius as RE_LOG "Arrival and locate" has it (1.0 m for an
    // EntitySoldier; re-soldier-ai 2 reads 0.5 m for BF2 — measured with the
    // port's steering, 0.5 m costs: card MOVR's report, and again card
    // MOVR2's on card OBST's steering).
    // At a post it used to be "anywhere inside the capture volume", which
    // stops a unit dead the instant it crosses the boundary — on BF1 NAB1
    // that left all sixteen attackers and one defender frozen in a ring 21 m
    // out round cp3's building, none of them able to see or shoot any other,
    // and the round never resolved.
    // Phase B: a DEFENDER's destination is its defence spot, which may be a
    // Cover/Snipe hint outside the capture volume, so it arrives at the SPOT.
    // Card STEND: ...and on the spot's own FLOOR. A bot under it (inside the
    // shell of a post's platform, where a walker left it: BF1 GEO1 seed 42,
    // 9 v 2 at 60,000 ticks) or on a roof over it (TAT1's cp2, 5 m over the
    // floor) is in the capture volume and a metre from the centre in XZ, and
    // it has not arrived: it stood there unseen and held the post contested
    // for the rest of the round.
    // Card PARR: an attacker's destination is a point of the capture region
    // too (`route::post_point`: the PS2 walks to a random point of it and is
    // at the post inside it, re-conquest-goal section 4), so it arrives at
    // its leg's point, inside the region. With no leg (no graph) the centre.
    let at_spot = |slack: f32| {
        dest.is_some_and(|(d, r)| {
            let in_region = match post {
                Some(cp) if walk_kind == WalkAsk::LEG => {
                    route_leg.is_none()
                        && ((defending && st.route().is_some()) || cp.def.capture.contains(pos))
                        && !off_floor(sim, pos, d.y)
                }
                _ => true,
            };
            in_region && nav::xz_dist(pos, d) <= r + slack
        })
    };
    // Card MOVR: THE LATCH. Arrived, the bot stands until the request
    // changes — or until it is pushed [`ARRIVED_SLACK`] out of the radius.
    if at_spot(0.0) {
        st.mv.arrived = true;
    } else if !(st.mv.arrived && at_spot(ARRIVED_SLACK)) {
        st.mv.arrived = false;
    }
    let arrived = st.mv.arrived;
    // AT ITS POST: arrived there — or, when another link of the chain walks
    // the bot (a holder on its post's point is at the post), inside the
    // latch's outer radius of the point.
    let at_post = match walk_kind {
        WalkAsk::LEG => arrived && post.is_some(),
        _ => post.is_some_and(|cp| {
            let p = st.route().map_or(cp.def.pos, |r| r.waypoint);
            route_leg.is_none()
                && ((defending && st.route().is_some()) || cp.def.capture.contains(pos))
                && nav::xz_dist(pos, p) <= CORNER_ARRIVE + ARRIVED_SLACK
                && !off_floor(sim, pos, p.y)
        }),
    };
    // A lost or a fleeing bot keeps walking; a bot with a position walks to
    // it and stands on it.
    let hold = hold && holding.is_none() && ret.is_none() && !mv.flee;
    let mut steer = SteerPick::Idle;
    // D13: is this tick a WALKING one? An engaged unit inside hold range and
    // a unit standing on its own defence spot are both staying put, and both
    // may keep an authored stance; anything with somewhere to be stands up.
    let must_walk = !hold && !arrived && goal.is_some();
    if must_walk {
        if let Some(gp) = goal {
            let mut to = Vec3::new(gp.x - pos.x, 0.0, gp.z - pos.z);
            // Card STFAL: the lowest floor a step may land on — a drop
            // below both the feet and the point walked at is a ledge (a
            // corner is at the feet's own y, `sub_point`).
            // Card BNDS: a lost bot does not walk further down.
            // Card RETW: ...but down to the point of its floor walk.
            let low = match ret {
                Some(_) => pos.y.fmin(gp.y) - LOST_DOWN,
                // OURS: a stale hold on a distant lower floor can pull a
                // soldier off an active route after contact ends.
                // measure: Citadel's archived shelf and native hold behavior (#108).
                None if walk_kind == WalkAsk::HOLD
                    && pos.y - gp.y > LEDGE_DROP
                    && nav::xz_dist(pos, gp) > super::HOLD_RANGE
                    && st.target.is_none()
                    && route_leg.is_some_and(|r| r.via_arc.is_some())
                    && u.soldier.grounded =>
                {
                    pos.y - LOST_DOWN
                }
                None => pos.y.fmin(gp.y) - LEDGE_DROP,
            };
            // The PS2's contact side-step (`FUN_0026aba8`) offsets the move
            // TARGET 5 m along the path perpendicular while it lasts; ours does
            // the same rather than jamming the strafe axis, so the steering
            // below still gets to probe where it is sending the unit. Card
            // STFAL: not over a drop — a side-step with no floor ahead is
            // dropped for the straight line.
            // Card JITR: nor on the way to a held position — that is not
            // the leg the side-step belongs to.
            let stepping = ret.is_none() && holding.is_none() && walk_kind != WalkAsk::PICKUP;
            if let Some(r) = st.route().filter(|r| r.sidestep.abs() > 1 && stepping) {
                let d = to.normalize_or_zero();
                if d != Vec3::ZERO {
                    let off = to
                        + Vec3::new(-d.z, 0.0, d.x)
                            * (f32::from(r.sidestep.signum()) * SIDESTEP_OFFSET);
                    if floor_ahead(sim, u, off.normalize_or_zero(), low) {
                        to = off;
                    }
                }
            }
            let d = to.normalize_or_zero();
            if d != Vec3::ZERO {
                let side = st
                    .route()
                    .map_or(1, |r| if r.sidestep < 0 { -1 } else { 1 });
                let mut slide = st.slide;
                // Card OBST: the point the walk is measured against — the
                // leg's own point (a corner, the waypoint), not the point
                // ahead on its line.
                let aim = match st.route() {
                    Some(r) if walk_kind == WalkAsk::LEG => sub_point(&r, pos),
                    _ => gp,
                };
                st.walk = WalkAsk {
                    kind: walk_kind,
                    goal: gp,
                    dir: d,
                    low,
                };
                // Card MOVR: the heading is PICKED on this bot's tick of
                // every [`HEADING_PERIOD`] and held between: a clear way is
                // walked straight at the point, a way round is kept as it
                // was picked. (A lost bot's jump asks every tick.)
                let picks = (sim.tick + u64::from(me.index)).is_multiple_of(HEADING_PERIOD)
                    || st.steer == SteerPick::Idle
                    || st.mv.heading == Vec3::ZERO
                    || ret.is_some();
                let (mut m, pick) = if picks {
                    avoid::pick(sim, u, d, low, aim, &mut slide, side, &mut st.mv.round, nt)
                } else if st.steer == SteerPick::Fwd {
                    (d, SteerPick::Fwd)
                } else {
                    (st.mv.heading, st.steer)
                };
                st.mv.heading = m;
                st.slide = slide;
                steer = pick;
                let blocked = !matches!(pick, SteerPick::Fwd | SteerPick::Round);
                if blocked {
                    nt.blocked = 1;
                }
                if st.mv.round.live() {
                    st.mv.round.ticks = st.mv.round.ticks.saturating_add(1);
                }
                // The PS2's last step (`FUN_00249f80`, re-soldier-ai 1.5): a
                // destination nearer than one step is walked at distance /
                // step of the stick, so the step does not overshoot.
                if dest.is_some_and(|(p, _)| p == gp) {
                    let step = u.consts.max_speed * crate::TICK_DT;
                    let dist = to.length();
                    if dist < step {
                        m *= dist / step;
                    }
                }
                // Card TEAM: on its way, a step behind a team-mate walking
                // ahead the same way (`team::follow_ease`) - not on the way
                // to a position, back to the level or away from a grenade.
                if holding.is_none() && ret.is_none() && !mv.flee {
                    m *= super::team::follow_ease(sim, me, m);
                }
                // Card JITR: on the way to a held position a short step is
                // WALKED, and a goal the steering cannot go straight at is
                // given up for where the bot stands.
                if let Some(mut h) = holding {
                    if to.length() <= HOLD_WALK_DIST {
                        m *= HOLD_WALK_STICK;
                    }
                    // (Card OBSF: a way ROUND a body counts too — a hold
                    // point beside a crate was circled along the crate's
                    // rim, the maintainer's Kamino scene: 17 reversals in 10 s.)
                    if pick != SteerPick::Fwd {
                        h.blocked = h.blocked.saturating_add(1);
                        if h.blocked >= HOLD_BLOCKED {
                            h.settle(pos);
                        }
                        st.hold = Some(h);
                    }
                }
                if let (Some(mut l), true) = (st.lost, ret.is_some()) {
                    if lost_jump(sim, u, d, pick, &mut l) {
                        pad.buttons |= buttons::JUMP;
                        m = d;
                    } else if u.soldier.stance == Stance::Jump {
                        // In the air the stick stays AT the wall: it steers
                        // the jump over it (card AIRC), where the slide
                        // would carry him along its face.
                        m = d;
                    }
                    st.lost = Some(l);
                }
                // A leg on an arc flagged to jump starts with a jump toward its
                // far end (BF2 `FUN_002c0220`, `FUN_002f1778`, RE_LOG "BF2 arc
                // flags"), and the stick stays on that line in the air.
                let jump_arc = st
                    .route()
                    .and_then(|r| r.via_arc)
                    .filter(|&a| arc_jumps(sim, a));
                if st.mv.jumped != jump_arc {
                    match jump_arc {
                        Some(_) if !u.soldier.grounded => {}
                        Some(_) => {
                            pad.buttons |= buttons::JUMP;
                            st.mv.jumped = jump_arc;
                            m = d;
                        }
                        None => st.mv.jumped = None,
                    }
                } else if jump_arc.is_some() && !u.soldier.grounded {
                    m = d;
                }
                // The pad is built from the chosen WORLD direction in the
                // soldier's own frame (`Soldier::step`: fwd_axis = (-sin yaw,
                // -cos yaw), right_axis = (cos yaw, -sin yaw)), so the unit
                // moves the intended way while its yaw catches up, with no
                // cone gating the walk (Phase A's `ADVANCE_CONE`).
                let (sy, cy) = fmath::sin_cos(u.soldier.yaw);
                let fwd_axis = Vec3::new(-sy, 0.0, -cy);
                let right_axis = Vec3::new(cy, 0.0, -sy);
                pad.ly = PadState::quantize(m.dot(fwd_axis).clamp(-1.0, 1.0));
                pad.lx = PadState::quantize(m.dot(right_axis).clamp(-1.0, 1.0));
            }
        }
    }
    if steer == SteerPick::Idle {
        st.mv.heading = Vec3::ZERO;
    }
    st.steer = steer;
    // D11: the routeless dodge. It is applied AFTER the walk block and
    // outside its `!hold` guard on purpose — a unit holding its ground in a
    // firefight is exactly the one that has just been hit.
    if sim.tick < st.strafe_until {
        pad.lx = PadState::quantize(f32::from(st.strafe_side));
    } else {
        st.strafe_side = 0;
    }

    // D13: THE STANCE CONTROLLER. The levers are the contextual ROLL_STANCE
    // button (`sim::buttons`) and JUMP. With the stick down the soldier's
    // own tap rule (`Soldier::stance_tap_target`, `[ours]` 2026-10-28) is:
    // a stand crouches; a crouch goes prone on the second tap of a double
    // tap (within `PRONE_DOUBLE_TAP` of the first) and stands up after it; a
    // prone stands up. JUMP stands a crouch or a prone up. So: crouch = one
    // tap, prone = two taps a couple of ticks apart, up = one tap or JUMP.
    //
    // A tap is ONE press on ONE tick, spent only where the soldier will take
    // it (`Soldier::stance_tap_after`: no lock, the button released last
    // tick, the tap's wait). MEASURED — pressing through a prone
    // transition's lock instead (`prone_down_lock`, 40 ticks) leaves the
    // button HELD when the lock clears, so no edge ever arrives.
    //
    // A unit that has to WALK stands up FIRST, and gives up the tick's
    // movement to do it: with the stick down a crouched unit that presses
    // ROLLS instead of standing, and a PRONE one is refused the roll. A
    // crouched one stands with JUMP: a tap inside the double-tap window
    // would put it PRONE (the overshoot: 571 prone entries over 4 maps, none
    // wanted, under the old Stand -> Crouch -> Prone cycle). No press ever
    // lands a unit prone unless it wants prone.
    //
    // Card HOLD: a bot on its position that steps to another spot (a shuffle,
    // a strafe) MOVES IN ITS STANCE — crouched or prone, at that stance's
    // speed — instead of standing up for every step and going down again
    // when it gets there.
    let want = crate::commander::stance_of_code(st.want_stance).map(|w| {
        if sim.prone_off && w == Stance::Prone {
            Stance::Crouch
        } else {
            w
        }
    });
    let stance = u.soldier.stance;
    let in_stance = holding.is_some() && want == Some(stance);
    let aim = if must_walk {
        (!in_stance && matches!(stance, Stance::Crouch | Stance::Prone)).then_some(Stance::Stand)
    } else {
        // Standing still is the soldier's own precondition, so it is ours.
        want.filter(|&w| pad.lx == 0 && pad.ly == 0 && w != stance)
    };
    if let Some(aim) = aim {
        if must_walk {
            pad.lx = 0;
            pad.ly = 0;
        }
        let dt = crate::TICK_DT;
        match u.soldier.stance_tap_after(dt) {
            Some(next) if next != Stance::Prone || aim == Stance::Prone => {
                pad.buttons |= buttons::ROLL_STANCE;
            }
            _ if aim != Stance::Prone && u.soldier.jump_stands_after(dt) => {
                pad.buttons |= buttons::JUMP;
            }
            _ => {}
        }
    }

    if mv.acts.melee_jump && !mv.flee && ret.is_none() {
        pad.buttons |= buttons::JUMP;
    }
    if mv.acts.throw_stand && !mv.flee && ret.is_none() {
        pad.lx = 0;
        pad.ly = 0;
    }

    // Cards HOLD, REACT: a hit bot's roll — the contextual button with the
    // stick hard over (`soldier.rs`: moving = roll), this one tick.
    if roll != 0 && u.soldier.grounded {
        pad.lx = PadState::quantize(f32::from(roll));
        pad.ly = 0;
        pad.buttons |= buttons::ROLL_STANCE;
    }

    // The side-step countdown, then the progress window.
    // A unit standing at a ledge (card STFAL) is still trying to walk: its
    // window runs and it re-plans. Measured (AUDIT of STFAL, 2026-10-01),
    // the re-plan hands back the same leg and the unit stays: what ends a
    // long stand is the behaviour's give-up (card MOVR, the recovery ladder),
    // then the watch below.
    let walking = (pad.lx != 0 || pad.ly != 0 || steer == SteerPick::Ledge) && !mv.boarding;
    // Card BSTK: a bot flying its remote droid stands still on purpose (the
    // droid takes its pad, `Sim::droid_pads`): no window runs, so its stand
    // is not a failed walk, and the last resort's watch waits. The same for
    // an engineer cutting its claimed turret back up (card TBLD).
    let piloting = sim.controlled_droid(me).is_some() || mv.serving;
    let mut failed = false;
    let mut lost_failed = false;
    match (ret, st.lost) {
        _ if piloting => {}
        // A bot on its hold position, or running from a grenade, is not
        // walking its leg: the leg's progress window waits.
        // Card JITR: ...but a side-step it brought along still runs down.
        _ if ret.is_none() && (holding.is_some() || mv.flee) => {
            sidestep_tick(st);
        }
        // The return walk's own progress window: no nearer its hub after a
        // window, the next hub.
        (Some(rp), Some(mut l)) => {
            l.window += 1;
            if l.window >= STUCK_WINDOW {
                l.window = 0;
                let d = nav::xz_dist(pos, rp);
                if l.ref_dist > 0.0 && l.ref_dist - d < STUCK_PROGRESS {
                    // Card RETW: a floor walk that got nowhere is looked
                    // for again from here (`brain::think`), and given up
                    // for the hubs after `RETURN_PLANS`.
                    if l.path_at < l.path.len {
                        l.path_at = l.path.len;
                    } else {
                        l.tries = l.tries.wrapping_add(1);
                    }
                    l.ref_dist = 0.0;
                    lost_failed = true;
                    nt.failed(super::why::Why::ReturnFailed);
                } else {
                    l.ref_dist = d;
                }
            }
            st.lost = Some(l);
        }
        _ => {
            // Card MOVR: a window with no progress is a FAILED walk, and a
            // window with progress ends the recovery.
            let was = st.route().map_or(0, |r| r.stuck_run);
            // Card ARCM: back and forth at the window's own waypoint closes
            // the window now, as a failed one - not while the bot goes round
            // a body on its committed side under the allowance (card OBST:
            // along a long wall the way to the waypoint opens and closes).
            let rd = st.mv.round;
            let rounding = rd.live() && !rd.rim && rd.ticks < avoid::ROUND_MAX;
            let osc = match st.route() {
                Some(r) if walking && !mv.excused && !rounding && r.via_arc.is_some() => {
                    st.arcm.osc.step(sub_point(&r, pos), pos, sim.tick)
                }
                _ => {
                    st.arcm.osc = super::arcm::Osc::default();
                    false
                }
            };
            progress(sim, me, st, pos, walking, osc, nt);
            let now = st.route().map_or(0, |r| r.stuck_run);
            if now > was {
                failed = true;
            } else if now == 0 && st.mv.round.ticks < avoid::ROUND_MAX {
                // (Card OBST: not while the allowance of going round is
                // spent — a bot circling what it cannot leave gets nearer
                // its waypoint now and then, and its failures still count.)
                st.mv.recover = 0;
                if !st.mv.round.live() {
                    st.mv.round.ticks = 0;
                }
            }
        }
    }
    // Card RCYC: the last resort. A bot with somewhere to go that makes no
    // net progress is given up — never one that is where it wants to be, on
    // a held position, fighting an enemy it sees, running from a grenade or
    // under a squad order.
    let arrived_at_post = at_post && holding.is_none() && ret.is_none() && !mv.flee;
    // Card RLOOP: a pinned spell's walk that got nowhere is the end of it.
    let pin_failed = lost_failed && st.lost.is_some_and(|l| l.pinned);
    let pinned = super::stall::watch(
        st,
        pos,
        arrived_at_post || goal.is_none(),
        must_walk && !mv.excused && !piloting,
        sim.battle
            .teams
            .get(usize::from(u.team))
            .is_some_and(|team| team.tickets() <= HOLD_ENDGAME),
        if lost_failed { 2 } else { u8::from(failed) },
        nt,
    );
    if pin_failed {
        nt.stalled = 1;
    } else if pinned {
        super::stall::send_off(sim, st, pos, nt);
    }
    let walk = match () {
        _ if failed => Walk::Failed,
        _ if arrived && goal.is_some() => Walk::Arrived,
        _ if must_walk => Walk::Following,
        _ => Walk::Idle,
    };
    Moved { walk, at_post }
}

/// A bot standing at a spot's XZ is off the spot's floor when its feet are
/// more than this from it (m). PROVISIONAL (ours): under a soldier's height,
/// over a step and a kerb ([`super::LEVEL_HUB_REACH`]'s size).
pub const SPOT_FLOOR_TOL: f32 = 1.5;

/// Card STEND: is `pos` on ANOTHER FLOOR than a spot at height `spot_y` —
/// under the slab the spot is on, or on a roof over it? The spot's floor is
/// the one a soldier at the spot's height stands on at the bot's XZ; a spot
/// authored with no floor at its own height (buried, or in the air) has
/// none, and a bot at its XZ has arrived as before.
fn off_floor(sim: &Sim, pos: Vec3, spot_y: f32) -> bool {
    if (pos.y - spot_y).abs() <= SPOT_FLOOR_TOL {
        return false;
    }
    let floor = sim.ground_under(Vec3::new(pos.x, spot_y, pos.z), false);
    (floor - spot_y).abs() <= SPOT_FLOOR_TOL && (pos.y - floor).abs() > SPOT_FLOOR_TOL
}

#[cfg(test)]
mod tests;
