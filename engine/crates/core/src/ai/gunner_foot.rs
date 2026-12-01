//! The GUNNER of a bot on foot: [`run`] turns the tick's one [`AimRequest`]
//! into the look sticks and the trigger — the aim point ([`seen_aim`]: BF1's
//! lead point offset by the shooter's tracked error, [`track_error`]; BF2's
//! offset by the TARGET's own error block
//! through [`radius`], along the shooter's tumbling direction, scaled by
//! target, range and the weapon class's AIBubble keys in `error_vector`;
//! cards CLSE, CLSE2), the D9 aim tracker and its
//! slew, the D11 fire discipline ([`fire_discipline`]: bursts, pauses, the
//! charge), card STTAP's tap of a single-shot weapon (`tap`), card FFLN's
//! "no shot with a friend in the line of fire" (`friend_in_line`; card
//! HVYW: a missile's line is wider by what is walked in its wind-up) and card
//! GRAI's weapon of the think ([`super::arsenal`]: the switch press, the
//! grenade's low-arc aim and its tap on SECONDARY_FIRE) — with
//! [`yaw_toward`]. Card SPL11, `analysis/bot-design.md` 3 and 4.8: this is
//! the ONLY writer of a foot soldier's `pad.rx` / `pad.ry` and of FIRE (a
//! seated bot's gun is [`super::gunner`], which shares the aim point and the
//! bursts and charge release). The aim and fire tests live here.

use super::arsenal::{self, Armed};
use super::brain::Tick;
use super::draw::{unit_dir, unit_unit, SALT_BURST, SALT_CHARGE, SALT_ERR_DIR, SALT_TAP};
use super::fix::ServePlan;
use super::state::{AiState, NavTick};
use super::{
    AIM_TOLERANCE, CHARGE_MIN, ERR_GROWTH, ERR_MAX, ERR_NO_TARGET, ERR_SPEED_TERM, LINE_CLEAR,
    LINE_PAST, LINE_SPREAD, SLEW_COS, SLEW_SIN, THINK_PERIOD,
};
use crate::autoturret::Turret;
use crate::collision::lead_point;
use crate::fmath;
use crate::fmath::FloatExt;
use crate::perception::{self, Contact};
use crate::remote::Droid;
use crate::sim::{buttons, PadState, Sim};
use crate::soldier::Stance;
use crate::unit::{Unit, UnitHandle};
use crate::weapon::{FireState, OrdKind, WeaponClass};
use glam::Vec3;

/// What the running behaviour asks of the gunner this tick — exactly one a
/// tick (`brain::think`). The fire permission is the variant today: only a
/// seen enemy is fired on.
#[derive(Clone, Copy)]
pub(super) enum AimRequest<'a> {
    /// A SEEN enemy and the contact it is known by: tracked at its lead
    /// point under the D10 error, and fired on once the contact is fireable.
    Enemy(&'a Unit, Contact),
    /// A remembered contact's last known position: tracked, never fired on.
    Memory(Vec3),
    /// Nobody known: turn to this point with the gun levelled (the
    /// travelling look).
    Travel(Vec3),
    /// A SEEN enemy remote droid, fired on once its contact is fireable
    /// (`analysis/re-remote-droid.md` 6).
    Droid(&'a Droid, bool),
    /// A SEEN enemy auto-turret, likewise (`re-portable-turret.md` 10).
    Turret(&'a Turret, bool),
    /// A SEEN destructible station targeted by a script `Destroy` AI goal.
    Station(&'a crate::sim::Station, bool),
}

pub(super) enum GunMode {
    Serve(ServePlan),
    Droideka { raise_shield: bool },
}

pub(super) fn finish(pad: &mut PadState, mode: GunMode) {
    match mode {
        GunMode::Serve(plan) => {
            let PadState {
                lx: _,
                ly: _,
                rx,
                ry,
                buttons,
                mx,
                my,
                fire_lag,
                pick,
                ..
            } = pad;
            *rx = plan.rx;
            *ry = plan.ry;
            *buttons = plan.button;
            *mx = 0;
            *my = 0;
            *fire_lag = 0;
            *pick = None;
        }
        GunMode::Droideka { raise_shield } => {
            pad.buttons &= !buttons::SECONDARY_FIRE;
            if raise_shield {
                pad.buttons |= buttons::SECONDARY_FIRE;
                pad.buttons &= !buttons::FIRE;
            }
        }
    }
}

/// What the gunner answers, for the behaviour's position rules.
#[derive(Clone, Copy)]
pub(super) struct GunReport {
    /// Card FFLN: a friend stands in the line of fire at the seen enemy —
    /// the side to step to, away from him (+1 = the unit's right).
    pub line: Option<i8>,
    /// The seen enemy's range from the muzzle (m); `None` with no seen enemy,
    /// or with its line from the muzzle blocked this tick (issue #189).
    pub range: Option<f32>,
    /// Card HVYW: the think's pick is a grenade the bot cannot throw from
    /// here (the arc does not reach, the target is outside its band or too
    /// steep). A throw under way is not one.
    pub no_throw: bool,
    /// Short-range Hunt weapons must close inside their usable range before
    /// the mover chooses a stationary firing position.
    pub close_on: Option<Vec3>,
    /// Card FAMB-3: the line of fire at the seen enemy entered the fambaa's
    /// up dome from outside this tick, so the shot was held: the bot is not
    /// fighting it ([`super::brain`]'s excuse from the stall watch).
    pub domed: bool,
}

/// Yaw (engine convention: 0 = −Z, positive left) that faces `dir`.
pub fn yaw_toward(dir: Vec3) -> f32 {
    fmath::atan2(-dir.x, -dir.z)
}

fn wrap(a: f32) -> f32 {
    let mut a = a % std::f32::consts::TAU;
    if a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    } else if a < -std::f32::consts::PI {
        a += std::f32::consts::TAU;
    }
    a
}

/// A BF1 round (D10): the SHOOTER's tracked-position error, once per think. It decays toward
/// the skill's floor while the target is tracked and grows with how
/// far that target moved since the last think, over the target's own
/// top speed; with NO target it is held at the PS2's constant 1.5 m
/// no-target floor (LEAD ADDENDUM 4a) instead of being reset.
pub(super) fn track_error(sim: &Sim, st: &mut AiState, skill: &crate::skill::Skill) {
    let tracked = st
        .target
        .filter(|_| st.contacts.iter().flatten().any(|c| c.seen_now))
        .and_then(|h| match h {
            perception::Foe::Unit(h) => sim
                .unit(h)
                .map(|o| (o.capsule().center(), o.consts.max_speed)),
            perception::Foe::Droid(id) => {
                let d = sim.live_droid(id)?;
                Some((d.pos, sim.droid_class(d)?.max_speed))
            }
            // It stands still: the error decays as on a still soldier.
            perception::Foe::Turret(id) => sim.live_turret(id).map(|t| (t.centre(), 1.0)),
            perception::Foe::Station(id) => sim
                .stations
                .get(usize::from(id))
                .filter(|s| !s.destroyed)
                .map(|s| (s.sphere_centre, 1.0)),
        });
    match tracked {
        Some((p, top)) => {
            let think_dt = THINK_PERIOD as f32 / crate::TICK_HZ as f32;
            st.err -= think_dt * skill.err_decay;
            if st.err_pos != Vec3::ZERO {
                st.err += ERR_GROWTH * (p - st.err_pos).length() / top.fmax(0.1);
            }
            st.err = st.err.clamp(skill.err_floor, ERR_MAX);
            st.err_pos = p;
        }
        None => st.err = st.err.clamp(ERR_NO_TARGET, ERR_MAX),
    }
}

/// The AI sniper distance table's spread for this tick
/// ([`AiState::dispersion`]), written on every tick of a bot on foot.
/// `seen` is the point of the seen target (a soldier or a droid).
pub(super) fn range_table(tk: &Tick, st: &mut AiState, seen: Option<Vec3>) {
    let Tick {
        eye,
        wc,
        skill,
        tier,
        ..
    } = *tk;
    // D9 (LEAD ADDENDUM 4b): the AI SNIPER DISTANCE TABLE. `think` runs for
    // AI units only, so the PS2's "fire point owner index < 0" is given; the
    // class gates are `ai_distance_table`; the remaining runtime gate is "has
    // a current target", and it is SEEN-only here — a D7 memory target never
    // presses FIRE, so a remembered one could not spend the value anyway.
    // Written every tick, not every think: the PS2 asks its getter at the
    // shot, from the range at that moment. `re-ai-sniper.md` §2.
    st.dispersion = seen.and_then(|p| {
        wc.ai_distance_table().then(|| {
            crate::weapon::ai_sniper_yaw((p - eye).length_squared())
                * skill.dispersion_mult.fmax(tier.sniper_disp_floor)
        })
    });
}

/// One tick of the gunner: the look sticks toward `aim` and, at a seen enemy,
/// the trigger. `None` when there is nothing to turn to (the aim point is the
/// muzzle itself): the caller's tick ends there, the pad untouched.
pub(super) fn run(
    sim: &Sim,
    tk: &Tick,
    st: &mut AiState,
    aim: &AimRequest,
    pad: &mut PadState,
    nt: &mut NavTick,
) -> Option<GunReport> {
    let Tick {
        me,
        u,
        eye,
        wc,
        tier,
        skill,
        rules,
    } = *tk;
    let support = super::ability_input(sim, me);
    let dt = crate::TICK_DT;
    let (enemy, held, memory) = match *aim {
        AimRequest::Enemy(e, c) => (Some(e), Some(c), None),
        AimRequest::Memory(p) => (None, None, Some(p)),
        AimRequest::Travel(_)
        | AimRequest::Droid(..)
        | AimRequest::Turret(..)
        | AimRequest::Station(..) => (None, None, None),
    };
    let droid = match *aim {
        AimRequest::Droid(d, ready) => Some((d.pos, ready)),
        AimRequest::Turret(t, ready) => Some((t.centre(), ready)),
        AimRequest::Station(s, ready) => Some((s.sphere_centre, ready)),
        _ => None,
    };
    // Card TOKN: a human this bot holds none of the tokens of - it shoots
    // beside him, and lobs its grenades short of him.
    let barred = held
        .and_then(|c| c.handle.unit())
        .filter(|&h| super::tokn::bars(sim, me, h));
    // Card GRAI: what the think's weapon choice means this tick.
    let armed = match (enemy.is_some() || droid.is_some()) && support.is_none() {
        true => arsenal::armed(sim, u, st),
        false => Armed::Hand,
    };
    let (wc, weapon) = match armed {
        Armed::Secondary(class, state) => (class, state),
        _ => (wc, &u.weapon),
    };
    let speed = if wc.force.is_some() {
        1e6
    } else {
        wc.saber_throw
            .as_ref()
            .map_or(wc.shot_ordnance().velocity, |p| p.velocity)
    };
    let hand = rules.proxy.and_then(|p| p.hand);
    // A space battle keeps the plain intercept (its rules are its own).
    let swept = rules.round.ground();
    let mut reaches = false;
    // Issue #189: whether the aim's own sight ray this tick reached the seen
    // enemy (`seen_aim_sighted`), for the trigger's line test below.
    let mut sighted = None;
    let look_at = match (*aim, &armed) {
        // A grenade or a shell: the low-arc solution to the target's feet,
        // where it is to land. The tracked error moves that point over the
        // ground only (OURS: on so flat an arc a metre of height is five of
        // range). A shell (the mortar, `OrdKind::Shell` in the hands) is the
        // same solution from the muzzle (issue #29).
        (AimRequest::Enemy(e, _), Armed::Thrown(gc, _) | Armed::Lobbed(gc)) => {
            let c = sim.aim_points(e).0;
            let err = seen_aim(sim, me, st, eye, e, 1e6, wc, false) - c;
            let destination =
                if sim.is_hunt() && gc.ordnance.sticky.is_some() && gc.ordnance.shot_is_direct() {
                    c
                } else {
                    e.soldier.pos
                };
            let mut feet = destination + Vec3::new(err.x, 0.0, err.z);
            if let Some(off) = barred.and_then(|h| super::tokn::short_of(sim, me, h, eye, feet)) {
                feet += off;
            }
            let (p, ok) = arsenal::lob_aim(sim, u, eye, feet, e.soldier.vel, gc);
            reaches = ok;
            p
        }
        (AimRequest::Enemy(e, c), _) => {
            // [ours] A proxy's hand aims as a player does (`proxy::hand`).
            let p = match hand {
                Some(h) => super::proxy::hand::aim(
                    &h,
                    me,
                    sim.tick,
                    c.first_seen,
                    eye,
                    e,
                    speed,
                    super::proxy::hand::Shooter::of(sim, u),
                    super::proxy::hand::moving(sim, e),
                ),
                None => {
                    let (p, clear) = seen_aim_sighted(sim, me, st, eye, e, speed, wc, swept);
                    sighted = clear;
                    p
                }
            };
            let off = barred.and_then(|h| super::tokn::miss_offset(sim, me, h, eye, p));
            p + off.unwrap_or(Vec3::ZERO)
        }
        (AimRequest::Droid(d, _), Armed::Thrown(gc, _) | Armed::Lobbed(gc)) => {
            let (p, ok) = arsenal::lob_aim(sim, u, eye, d.pos, d.vel, gc);
            reaches = ok;
            p
        }
        (AimRequest::Droid(d, _), _) => droid_aim(sim, me, st, eye, d, speed, wc, swept),
        (AimRequest::Turret(t, _), Armed::Thrown(gc, _) | Armed::Lobbed(gc)) => {
            let (p, ok) = arsenal::lob_aim(sim, u, eye, t.pos, Vec3::ZERO, gc);
            reaches = ok;
            p
        }
        (AimRequest::Turret(t, _), _) => turret_aim(sim, me, st, eye, t, wc),
        (AimRequest::Station(s, _), Armed::Thrown(gc, _) | Armed::Lobbed(gc)) => {
            let (p, ok) = arsenal::lob_aim(sim, u, eye, s.sphere_centre, Vec3::ZERO, gc);
            reaches = ok;
            p
        }
        (AimRequest::Station(s, _), _) => station_aim(sim, me, st, eye, s, wc),
        (AimRequest::Memory(p) | AimRequest::Travel(p), _) => p,
    };
    let to = look_at - eye;
    let dist = to.length();
    if dist < 1e-3 {
        support_input(st, pad, support);
        return None;
    }
    let dir = to / dist;
    // Aiming at a KNOWN enemy — seen or remembered — as against levelling the
    // gun on the walk.
    let aiming = enemy.is_some() || memory.is_some() || droid.is_some();
    // D9: the AIM TRACKER. With a target the pad follows a steered direction,
    // not the wanted one: a second-order chase under the skill's acceleration
    // clamp and damping, with a 30° slew when the target is far off the
    // current aim (RE §4.2 steps 3-4). Without a target it is idle and the
    // travel facing is exactly what it was before Phase C.
    let (want_yaw, want_pitch) = if aiming && hand.is_some() {
        // [ours] A proxy's hand follows its aim point straight (the assist
        // rate-matches the target; the hand's own error is in the point),
        // under the stick's turn rate below.
        st.aim_dir = dir;
        st.aim_vel = Vec3::ZERO;
        (yaw_toward(dir), fmath::asin(dir.y.clamp(-1.0, 1.0)))
    } else if aiming {
        // [ours] Every hand weapon counts as a WeaponCannon here: the PS2
        // halves both terms for any other class (grenade, melee, repair).
        // [ours] At a share of the skill (`skill::TRACKER_SHARE`).
        let (accel, damping) = skill.tracker_skill().tracker_for(true);
        let (mut ad, mut av) = (st.aim_dir, st.aim_vel);
        if ad == Vec3::ZERO {
            // Not tracking yet (a new target, or the first tick with one):
            // start where the unit is actually looking.
            ad = u.aim_frame().0;
            av = Vec3::ZERO;
        }
        (st.aim_dir, st.aim_vel) = track_step(ad, av, dir, accel, damping, dt, swept);
        let ad = st.aim_dir;
        // Card GRAI (OURS): a throw's elevation is the solution's itself,
        // not the tracker's — on the grenade's flat arc the tracker's lag of
        // a few degrees is ten metres of range. A shell's is the same.
        let pitch = match armed {
            Armed::Thrown(..) | Armed::Lobbed(..) => dir.y,
            _ => ad.y,
        };
        (yaw_toward(ad), fmath::asin(pitch.clamp(-1.0, 1.0)))
    } else {
        st.aim_dir = Vec3::ZERO;
        st.aim_vel = Vec3::ZERO;
        (yaw_toward(dir), fmath::asin(dir.y.clamp(-1.0, 1.0)))
    };
    let e_yaw = wrap(want_yaw - u.soldier.yaw);
    let e_pitch = if aiming {
        want_pitch - u.soldier.pitch
    } else {
        -u.soldier.pitch // level the gun while travelling
    };
    // Soldier: yaw -= rx·MaxTurnSpeed·dt ; pitch += ry·MaxPitchSpeed·dt.
    let rx = (-e_yaw / (u.consts.max_turn_speed * dt)).clamp(-1.0, 1.0);
    // Match the rate consumed by step_droideka / droideka_pitch (BF1
    // FUN_001d1540, B1:79761-79801; BF2 FUN_001f8548, B2:109461-109467).
    let pitch_speed = u
        .droideka_class()
        .map_or(u.consts.max_pitch_speed, |c| c.max_pitch_speed);
    let ry = (e_pitch / (pitch_speed * dt)).clamp(-1.0, 1.0);
    pad.rx = PadState::quantize(rx);
    pad.ry = PadState::quantize(ry);

    // Firing is unchanged. What changed (design decision 4) is that this is no
    // longer an early return: an engaged unit keeps WALKING ITS ROUTE and only
    // holds inside HOLD_RANGE, so the stuck window and the side-step run in a
    // firefight too — the UTA1 deadlock was a unit frozen against a wall with
    // its stuck timer pinned because `think` returned here.
    //
    // Phase C adds the two gates of decision 2: the shot goes at a contact
    // this unit PERCEIVES (`enemy` is the seen contact's live unit), and only
    // after the tier's reaction time has passed since it first knew of it. A
    // MEMORY target never presses FIRE, and never HOLDS either: the design's
    // "the unit may move toward it" wants it walking, not frozen.
    //
    // D11 adds FIRE DISCIPLINE on top: a burst of `st.burst` shots, then the
    // weapon class's pause, then a freshly drawn length ([`fire_discipline`];
    // card BRSTU: an unlimited weapon's burst runs on its heat, not a count).
    // The counter is decremented when the PREVIOUS tick's press actually
    // produced a shot — `Unit.last_shot_tick` is written in `Sim::step`
    // phase 4, after `think` has already run for this tick — so a weapon
    // that is reloading, overheated or rate-limited costs the bot nothing.
    let meter = Meter {
        heat: weapon.heat,
        unlimited: weapon.rounds(wc).is_none(),
    };
    fire_discipline(sim, me, u, st, wc, meter, &skill);
    // Card FFLN: a friend in the line of fire. The shot waits (below); the
    // behaviour steps a holder with no Tactician's position aside.
    let line = if matches!(*aim, AimRequest::Station(..)) && wc.saber.is_some() {
        None
    } else {
        enemy
            .map(|e| e.capsule().center())
            .or(droid.map(|d| d.0))
            .and_then(|at| {
                let range = match *aim {
                    AimRequest::Station(s, _) => ((at - eye).length() - s.sphere_radius).fmax(0.5),
                    _ => (at - eye).length(),
                };
                // The cone a shot can leave in: the weapon's spread as it is now
                // (a sniper's AI table, the posture, the recoil) round the aim.
                let spread = weapon.yaw_spread(wc).fmax(weapon.pitch_spread(wc));
                friend_in_line(
                    sim,
                    me,
                    u,
                    eye,
                    range,
                    LINE_SPREAD + spread,
                    Some(shot_late(wc)),
                )
                .or_else(|| friend_in_blast(sim, me, u, at, wc))
            })
    };
    let mut no_throw = false;
    let mut close_on = None;
    let mut dome_held = false;
    // A saber swing wanted this tick (in reach and on target): no block.
    let mut swing_wanted = false;
    let target = enemy
        .map(|e| {
            let ready =
                held.is_some_and(|c| perception::fireable(&c, sim.tick, tier.reaction_ticks));
            (e.capsule().center(), ready)
        })
        .or(droid);
    let range = match target {
        Some((at, ready)) => {
            // Playtest C1: no shot while the bot flinches from a hit.
            let ready = ready && sim.tick >= st.flinch_until;
            let range = (at - eye).length();
            // [ours] (the maintainer, 2026-11-20) A bot's trigger opens on
            // an enemy within the disc's reach of the round
            // (`WeaponClass::engage_range`), never the lengthened one; a
            // shooter who shot at the bot from past it is answered out to
            // the round's whole reach, past the class `MaxRange`
            // (`perception::RETURN_FIRE_TICKS`). A proxy's hand plays by a
            // player's rule and fires out to the lengthened reach
            // (`WeaponClass::shot_range`) unprompted, as a player may.
            let answer = held
                .and_then(|c| c.handle.unit())
                .is_some_and(|h| perception::answering(st, h, sim.tick))
                && perception::return_band(sim, u).is_some();
            let open = if answer {
                wc.shot_range()
            } else {
                wc.engage_range()
            };
            let eff_range = match *aim {
                AimRequest::Station(s, _) => (range - s.sphere_radius).fmax(0.1),
                _ => range,
            };
            let in_reach = match armed {
                // Card CLSE4 (`analysis/re-soldier-ai.md` 20.2, both games):
                // the trigger fires a tracked target only strictly inside
                // the weapon in hand's `MaxRange`, eye to target in 3-D (a
                // pistol 24 m, a rifle 64). The bolt's own reach stays a
                // bound for a class whose bolt is the shorter. Not built:
                // the x 2 on the range at a snipe stand.
                // Card HVYW: no shot at a vehicle no weapon of the bot's
                // hurts (`re-soldier-ai.md` 22: it is not attacked at all),
                // nor with a heavy weapon at a soldier it is not for.
                // [ours] A proxy's hand fires out to the round's reach.
                // A shell in the hands (the mortar) is fired by the hand's
                // own gate: the aim on its arc is the whole change (issue
                // #29); the gate is the hand weapon's, unchanged.
                Armed::Lobbed(gc) if sim.is_hunt() && gc.thrown.is_some() => {
                    reaches && eff_range > gc.ai_range[0] && eff_range < gc.ai_range[2]
                }
                Armed::Hand | Armed::Lobbed(_) if hand.is_some() => {
                    eff_range <= wc.shot_range() && !st.arm.spare
                }
                Armed::Hand if wc.saber.is_some() => eff_range < wc.ai_range[2] && !st.arm.spare,
                // A cone cannot honour the token's harmless miss by offsetting
                // the aim point, so a barred bot holds its fire.
                Armed::Hand if wc.emitter.as_ref().is_some_and(|e| e.is_cone()) => {
                    eff_range <= wc.engage_range()
                        && eff_range < wc.ai_range[2]
                        && !st.arm.spare
                        && barred.is_none()
                }
                Armed::Hand | Armed::Lobbed(_) if answer => eff_range <= open && !st.arm.spare,
                Armed::Hand | Armed::Lobbed(_) => {
                    eff_range <= open && eff_range < wc.ai_range[2] && !st.arm.spare
                }
                Armed::Draw(_) => false,
                Armed::Thrown(gc, live) => {
                    live && reaches
                        && e_pitch.abs() < arsenal::LOB_PITCH
                        && gc.ai_range[0] < eff_range
                        && eff_range < gc.ai_range[2]
                }
                Armed::Secondary(class, state) => {
                    let energy = class
                        .force
                        .as_ref()
                        .map(|p| p.energy)
                        .or_else(|| class.saber_throw.as_ref().map(|p| p.energy))
                        .unwrap_or(0.0);
                    let kind = enemy
                        .map_or_else(
                            || match *aim {
                                AimRequest::Station(s, _) => s.health.health_type as u32,
                                _ => 2,
                            },
                            Unit::kind,
                        )
                        .min(31);
                    let clear = !class.force.as_ref().is_some_and(|p| {
                        matches!(p.kind, crate::hero_weapon::ForceKind::Emitter(_))
                    }) || held
                        .and_then(|c| c.handle.unit())
                        .is_none_or(|target| sim.force_emitter_can_reach_unit(me, target));
                    clear && eff_range > class.ai_range[0] && eff_range < arsenal::reach(class)
                        && (matches!(*aim, AimRequest::Station(..))
                            || class.ai_target_kind & (1 << kind) != 0)
                        && (state.force_channel.is_some() || u.soldier.energy >= energy)
                        && state.saber_flight.is_none() && !state.reloading() && !state.overheated
                        // A cone or a broad blade cannot honor the token's
                        // harmless miss by merely offsetting the aim point.
                        && barred.is_none() && !st.arm.spare
                }
            };
            if sim.is_hunt() && !in_reach {
                let throw = match armed {
                    Armed::Lobbed(gc) | Armed::Thrown(gc, _) if gc.thrown.is_some() => Some(gc),
                    _ => None,
                };
                let thrown_out_of_range =
                    throw.is_some_and(|gc| !reaches || range >= gc.ai_range[2]);
                let cone_out_of_range = wc.emitter.as_ref().is_some_and(|emitter| {
                    emitter.is_cone() && range >= wc.engage_range().fmin(wc.ai_range[2])
                });
                if thrown_out_of_range || cone_out_of_range {
                    close_on = enemy.filter(|e| e.mount.is_none()).map(|e| e.soldier.pos);
                }
            }
            no_throw = matches!(armed, Armed::Thrown(_, true)) && !in_reach;
            let tol = match hand {
                Some(_) => super::proxy::hand::tolerance(range),
                None if wc.saber.is_some() => super::melee::AIM_TOLERANCE,
                None => AIM_TOLERANCE,
            };
            let on_target = ready && e_yaw.abs() < tol && e_pitch.abs() < tol && in_reach;
            // Issue #189 (OURS): on target, and the line from the muzzle to
            // the enemy is blocked — no shot ([`line_walled`]).
            let walled = on_target
                && line_walled(
                    sim,
                    me,
                    u,
                    eye,
                    enemy,
                    held,
                    &armed,
                    hand.is_some(),
                    sighted,
                );
            nt.wall_held = u32::from(walled);
            let on_target = on_target && !walled;
            // Card FAMB-3 (OURS, foot bots only; a deliberate difference that
            // waits on the maintainer's yes): the original's bots outside the
            // fambaa's dome see through it and spend their shots on its shell
            // (RE 3.5). A bot on foot whose line of fire enters an up dome
            // from outside holds its fire (and its throw), and walks on along
            // its route, as for a walled line (no range to stand and fight
            // at, below) rather than stand and hold: its next pick prefers a
            // target not behind the dome
            // (`perception::choose_target`). A bot inside fires out freely,
            // and seated gunners and pilots keep shooting the shell.
            // measure: the original's bot shots into the dome a minute
            // (`nab1c_h`).
            // The line to the target, or the gun's own line out to it (the
            // lead and the tracked error aim beside the target).
            let domed = sim.dome().is_some_and(|d| {
                u.mount.is_none()
                    && !d.contains(eye)
                    && (d.blocks(eye, at) || d.entry(eye, u.aim_frame().0, range).is_some())
            });
            nt.dome_held = u32::from(on_target && domed);
            dome_held = domed;
            let on_target = on_target && !domed;
            // Card FFLN: on target, and a friend is in the way — no shot.
            nt.line_held = u32::from(on_target && line.is_some());
            let on_target = on_target && line.is_none();
            let want_fire = match hand {
                // [ours] A held trigger, no bursts, let go near the heat.
                Some(_) => on_target && super::proxy::hand::holds(u.weapon.heat),
                None => on_target && st.burst > 0 && sim.tick >= st.pause_until,
            };
            // Census only: the trigger wanted at an answered shooter past
            // the bot's opening range (`census::LV_ANSWER_FIRE`).
            if want_fire
                && answer
                && hand.is_none()
                && perception::return_band(sim, u).is_some_and(|(o, _)| range > o)
            {
                nt.levers |= super::census::LV_ANSWER_FIRE;
            }
            if let Armed::Draw(button) = armed {
                // The switch is an edge, and dead while a trigger is down.
                if sim.tick.is_multiple_of(2) {
                    pad.buttons |= button;
                }
                st.charge_until = 0;
            } else if let Armed::Thrown(gc, _) = armed {
                // The firing channel is the grenade's: its trigger is tapped
                // (the disc's grenades are TriggerSingle), the other is up.
                if tap(sim, me, st, gc, &skill, on_target) {
                    pad.buttons |= buttons::SECONDARY_FIRE;
                    // The pick is spent: the throw runs on its own fire
                    // state, and the next think picks again.
                    st.arm.pick = None;
                }
                st.charge_until = 0;
            } else if matches!(armed, Armed::Secondary(..))
                && wc
                    .force
                    .as_ref()
                    .is_some_and(|p| matches!(p.kind, crate::hero_weapon::ForceKind::Choke { .. }))
            {
                if want_fire {
                    pad.buttons |= buttons::FIRE;
                }
                st.charge_until = 0;
            } else if wc.max_pressed_time > 0.0 {
                // A charge drawn up is held through a blocked line, as
                // through a friend's (card FAMB-3: and through the dome).
                charge(
                    sim,
                    me,
                    st,
                    wc,
                    &skill,
                    want_fire,
                    line.is_some() || walled || domed,
                    pad,
                );
            } else if wc.trigger_single && hand.is_some() {
                if super::proxy::hand::tap(&mut st.tap_gate, on_target) {
                    pad.buttons |= buttons::FIRE;
                }
            } else if wc.trigger_single {
                swing_wanted = wc.saber.is_some() && on_target;
                // Card STTAP: a single-shot weapon fires on a fresh press
                // only, so the bot TAPS it, by the PS2's own rule and not by
                // D11's bursts (the PS2 sends it past the burst function).
                if tap(sim, me, st, wc, &skill, on_target) {
                    pad.buttons |= buttons::FIRE;
                }
            } else if want_fire {
                pad.buttons |= buttons::FIRE;
            }
            nt.tokn_off = u8::from(barred.is_some() && pad.buttons & buttons::FIRE != 0);
            // Issue #189: a blocked line is no range to stand and fight at;
            // the bot walks on while it aims, until the line opens or the
            // next think drops the target.
            // Card FAMB-3: nor a line into the dome.
            (!walled && !domed).then_some(range)
        }
        None => {
            if wc.trigger_single {
                tap(sim, me, st, wc, &skill, false);
            }
            // A charge abandoned with the target: the bot does not keep a
            // held trigger for an enemy it can no longer see.
            st.charge_until = 0;
            None
        }
    };
    // A saber in hand blocks on the PS2 combat cycle (`melee::MeleeBrain::block`):
    // the combo's block button (`Sim::saber_inputs`) is held while the cycle
    // is on, except while the bot wants a swing. A player stand-in's hand
    // keeps a player's controls.
    if wc.saber.is_some()
        && matches!(armed, Armed::Hand)
        && hand.is_none()
        && u.mount.is_none()
        && u.choked.is_none()
    {
        // The brain starts at combat entry only: `MeleeBrain::begin` also
        // times the close-mode first jump (0-3 s), which an idle start
        // would spend before the fight.
        let combat = enemy.is_some() || memory.is_some();
        let melee = if combat {
            Some(
                st.melee
                    .get_or_insert_with(|| super::melee::MeleeBrain::begin(me, sim.tick)),
            )
        } else {
            st.melee.as_mut()
        };
        let blocking = melee.is_some_and(|m| m.block(me, sim.tick, combat));
        if blocking && !swing_wanted && pad.buttons & buttons::FIRE == 0 {
            pad.buttons |= buttons::SWITCH_WEAPON;
        }
    }
    if matches!(armed, Armed::Secondary(..)) && pad.buttons & buttons::FIRE != 0 {
        pad.buttons = (pad.buttons & !buttons::FIRE) | buttons::SECONDARY_FIRE;
    }
    support_input(st, pad, support);
    Some(GunReport {
        line,
        range,
        no_throw,
        close_on,
        domed: dome_held,
    })
}

/// Issue #189 (OURS): is bot `u`'s line of fire at the seen soldier `enemy`
/// blocked? The trigger holds while it is: a bot cutting a corner, or whose
/// target stepped behind a wall since its last think (perception looks once
/// a think, [`crate::ai::THINK_PERIOD`], and also takes an enemy bot's own
/// sighting of it as seen, `perception::seen_by`), fired into the wall on
/// that sighting. The line is the shot's own: from the muzzle (a droideka's gun)
/// to the target's centre or head, through the terrain and the ORDNANCE
/// bodies past both riders' vehicles and buildings
/// ([`perception::sight_point`], the scan's own test). A soldier on foot is
/// answered by the aim's sight ray of this tick (`sighted`, no new ray);
/// anyone else costs one ray, cast only on a tick the trigger would press.
/// Not a proxy's hand (it plays by a player's rule), nor a thrown or lobbed
/// round, whose arc may clear the wall; a droid, turret or station target is
/// not tested. BF2's trigger casts no such ray: it holds only for 2 s after
/// a bolt struck short of the target while the bot has not moved 1 m
/// (`FUN_002b8028`, B2:239794, fed by `FUN_002b7fc8`); BF1's rule is not
/// traced. The maintainer asked for a clear line (fourth playtest).
/// measure: `SWEEP_WALLS` blocked pulls per round on bf2_cor1 / bf2_tan1 /
/// bf2_tat3, before and after.
#[allow(clippy::too_many_arguments)]
fn line_walled(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    eye: Vec3,
    enemy: Option<&Unit>,
    held: Option<Contact>,
    armed: &Armed,
    proxy: bool,
    sighted: Option<bool>,
) -> bool {
    let (Some(e), Some(h)) = (enemy, held.and_then(|c| c.handle.unit())) else {
        return false;
    };
    if proxy
        || matches!(
            armed,
            Armed::Thrown(..) | Armed::Lobbed(..) | Armed::Draw(_)
        )
    {
        return false;
    }
    let origin = u.droideka_muzzle().unwrap_or(eye);
    match sighted {
        Some(clear) if origin == eye => !clear,
        _ => perception::sight_point(
            sim,
            origin,
            e,
            perception::past_mounts(sim, me, h),
            perception::past_buildings(sim, me, h),
        )
        .is_none(),
    }
}

fn support_input(st: &mut AiState, pad: &mut PadState, input: Option<u32>) {
    if let Some(button) = input {
        pad.buttons &= !(buttons::FIRE
            | buttons::SECONDARY_FIRE
            | buttons::SWITCH_WEAPON
            | buttons::SWITCH_SECONDARY);
        pad.buttons |= button;
        st.charge_until = 0;
    }
}

/// Shared charge-release policy (STCHG, re-ai-difficulty §4.4): draw once
/// at the press, hold until the deadline, then release for one tick.
/// Callers clear the deadline when no target is seen, as on foot.
///
/// Card TKFIX (OURS, FFLN at the release): a charge weapon shoots when the
/// trigger comes UP, so the press's FFLN check is not the shot's. While
/// `friend_in_line` the trigger stays down past the deadline (the charge
/// holds at full; it never fires on its own) and comes up once the line is
/// clear.
#[allow(clippy::too_many_arguments)]
pub(super) fn charge(
    sim: &Sim,
    me: UnitHandle,
    st: &mut AiState,
    wc: &WeaponClass,
    skill: &crate::skill::Skill,
    want_fire: bool,
    friend_in_line: bool,
    pad: &mut PadState,
) {
    if want_fire && st.charge_until == 0 {
        // A staged shell needs an idle press edge to clear the last shot's
        // accumulator. Starting during cooldown can release its sticky stage.
        if !sim.space_round()
            && wc.ordnance.kind == OrdKind::Shell
            && wc
                .stages
                .first()
                .is_some_and(|s| s.class.ordnance.sticky.is_some())
            && sim.unit(me).is_some_and(|u| {
                !u.is_human()
                    && u.mount.is_none()
                    && (u.weapon.state != FireState::Idle || u.weapon.reloading())
            })
        {
            return;
        }
        let draw = unit_unit(me.index, sim.tick, me.gen, SALT_CHARGE);
        let frac = CHARGE_MIN + (skill.charge_hi - CHARGE_MIN).fmax(0.0) * draw;
        let ticks = (frac * wc.max_pressed_time * crate::TICK_HZ as f32).round();
        st.charge_until = sim.tick + (ticks.fmax(1.0) as u64);
    }
    if st.charge_until > 0 {
        if sim.tick < st.charge_until || friend_in_line {
            pad.buttons |= buttons::FIRE;
        } else {
            // The release edge: the trigger comes up THIS tick.
            st.charge_until = 0;
        }
    }
}

/// How late a shot of class `wc` leaves and how fast it flies (s, m/s), for
/// [`friend_in_line`]. Card HVYW (OURS): a missile leaves a wind-up late and
/// flies slowly. Card TEAM (OURS): any other shot leaves after this tick's
/// walk - the sim moves the units, then fires - so a friend crossing a metre
/// in front of the muzzle met it (a mortar's shell, one tick old: 40 of the
/// BF2 maps' 53 mortar team kills in 8 seeds, the friend 1-2 m out).
fn shot_late(wc: &crate::weapon::WeaponClass) -> (f32, f32) {
    let late = match wc.ordnance.kind {
        crate::weapon::OrdKind::Missile => wc.initial_salvo_delay,
        _ => 1.0 / crate::TICK_HZ as f32,
    };
    (late, wc.shot_ordnance().velocity)
}

/// Card FFLN: is a unit of `u`'s own team in its line of fire — the unit's
/// own aim from `eye`, out to `range` (its target) and [`LINE_PAST`] beyond,
/// where a miss flies on? A friend is in the line when its capsule's axis is
/// within [`LINE_CLEAR`] of it, widening by `spread` per metre ([`LINE_SPREAD`]
/// and the weapon's own spread). A friend beside or behind the muzzle counts
/// when it is that close to the muzzle itself. The answer is the side to step
/// to, away from the nearest such friend (+1 = the unit's right). OURS: the PS2's bots shoot through their friends
/// (`analysis/re-blaster-damage.md` section 6.3). Riders are behind their
/// vehicle's hull and are not counted.
///
/// Card HVYW (OURS): `late` is a MISSILE's wind-up (s) and speed (m/s). The
/// rocket leaves the tube a quarter of a second after the trigger and takes
/// a third of a second more to a tank 30 m off, and it kills the friend it
/// meets outright where a rifle's bolt wounds him: its line is cleared by
/// what the shooter walks in the wind-up and what the friend walks until
/// the rocket is where he is, on top of [`LINE_CLEAR`].
/// Card TEAM: the fastest a soldier walks or a shooter is carried, for the
/// grid's bound on [`friend_in_line`] (m/s; a sprint is under 10).
const LINE_WALK_BOUND: f32 = 20.0;

fn friend_in_line(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    eye: Vec3,
    range: f32,
    spread: f32,
    late: Option<(f32, f32)>,
) -> Option<i8> {
    let (dir, right, _) = u.aim_frame();
    let line = Line {
        team: u.team,
        me: Some(me),
        eye,
        dir,
        right,
        own: u.soldier.vel.length(),
    };
    friend_on_line(sim, &line, range, spread, late)
}

/// A line of fire for [`friend_on_line`]: whose it is (`me` is skipped; an
/// item has no body in the way), where it starts and its aim frame, and how
/// fast the shooter moves (a missile's wind-up).
pub(crate) struct Line {
    pub team: u8,
    pub me: Option<UnitHandle>,
    pub eye: Vec3,
    pub dir: Vec3,
    pub right: Vec3,
    pub own: f32,
}

/// Card TKFIX (OURS, FFLN's rule carried to a bot's items): the auto-turret's
/// and a bot-flown remote droid's gun hold their shot while a friend on foot
/// is in the line of fire, as a soldier's does ([`friend_in_line`]). Their
/// guns fire inside a wide cone round the target and a salvo, once started,
/// runs on while the gun still swings, so both ends are asked: the gun's aim
/// (`aim`, its look frame) and the line from `muzzle` to the target `at`.
/// `spread` is the gun's own cone (radians); [`LINE_SPREAD`] is added here.
pub(crate) fn item_line_blocked(
    sim: &Sim,
    team: u8,
    muzzle: Vec3,
    aim: (Vec3, Vec3, Vec3),
    at: Vec3,
    spread: f32,
) -> bool {
    let range = (at - muzzle).length();
    let to = (at - muzzle).normalize_or_zero();
    let side = to.cross(Vec3::Y).normalize_or_zero();
    [(aim.0, aim.1), (to, side)]
        .into_iter()
        .any(|(dir, right)| {
            let line = Line {
                team,
                me: None,
                eye: muzzle,
                dir,
                right,
                own: 0.0,
            };
            friend_on_line(sim, &line, range, LINE_SPREAD + spread, None).is_some()
        })
}

/// Card TKFIX (OURS, RKEX's rule carried to a bot's droid): a unit of `team`
/// on foot within `r` + [`BLAST_CLEAR`] of `at`, where a bot's droid would
/// set off its destruct.
pub(crate) fn friend_near_blast(sim: &Sim, team: u8, at: Vec3, r: f32) -> bool {
    if r <= 0.0 {
        return false;
    }
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(at, r + BLAST_CLEAR, &mut near);
    near.iter().any(|&i| {
        let o = &sim.units[i as usize];
        sim.allied(team, o.team)
            && o.mount.is_none()
            && o.alive
            && o.capsule().center().distance(at) < r + BLAST_CLEAR
    })
}

/// [`friend_in_line`]'s geometry, for any line of fire.
fn friend_on_line(
    sim: &Sim,
    line: &Line,
    range: f32,
    spread: f32,
    late: Option<(f32, f32)>,
) -> Option<i8> {
    let Line {
        team,
        me,
        eye,
        dir,
        right,
        own,
    } = *line;
    let reach = range + LINE_PAST;
    let mut best: Option<(f32, i8)> = None;
    // Card TEAM: a friend in the line stands within the line's reach and
    // its widest clearance of the eye, plus what a unit at
    // [`LINE_WALK_BOUND`] walks before the shot is there; a missile's
    // walked term is longer, so it asks every unit.
    let wide = reach + LINE_CLEAR + spread.fmax(0.0) * reach + 1.0;
    let bound = match late {
        None => wide,
        Some((wind, speed)) if wind < 0.1 && speed > 20.0 => {
            wide + 2.0 * LINE_WALK_BOUND * (wind + reach / speed)
        }
        Some(_) => f32::INFINITY,
    };
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(eye, bound, &mut near);
    for &i in &near {
        let (h, o) = (sim.handle(i as usize), &sim.units[i as usize]);
        if Some(h) == me || !sim.allied(team, o.team) || o.mount.is_some() {
            continue;
        }
        let c = o.capsule();
        let (lo, hi) = (
            c.base.y + c.radius,
            c.base.y + (c.height - c.radius).fmax(c.radius),
        );
        // The nearest points of the ray and the (vertical) axis: the ray's
        // parameter for the axis' middle, the axis point at that height, and
        // the parameter once more for that point.
        let mut q = Vec3::new(c.base.x, 0.5 * (lo + hi), c.base.z);
        let mut t = 0.0;
        for _ in 0..2 {
            t = (q - eye).dot(dir).clamp(0.0, reach);
            q.y = (eye.y + dir.y * t).clamp(lo, hi);
        }
        if best.is_some_and(|(bt, _)| bt <= t) {
            continue;
        }
        let off = q - (eye + dir * t);
        let walked = late.map_or(0.0, |(wind, speed)| {
            own * wind + o.soldier.vel.length() * (wind + t / speed.fmax(1.0))
        });
        if off.length() < LINE_CLEAR + spread * t + walked {
            best = Some((t, if off.dot(right) > 0.0 { -1 } else { 1 }));
        }
    }
    best.map(|(_, side)| side)
}

/// Card RKEX (OURS, FFLN's rule carried to the blast): a weapon whose
/// ordnance detonates an impact explosion (the rocket launchers) holds its
/// shot while a unit of `u`'s team on foot stands within the explosion's
/// `DamageRadiusOuter` + [`BLAST_CLEAR`] of the target `at` - the blast that
/// kills the target kills him too. The PS2's bots fire regardless
/// (re-soldier-ai 6: no awareness of an AI friend); the side is the one
/// away from the nearest such friend, as [`friend_in_line`]'s.
fn friend_in_blast(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    at: Vec3,
    wc: &crate::weapon::WeaponClass,
) -> Option<i8> {
    let r = wc.ordnance.explosion.as_ref()?.damage_outer;
    if r <= 0.0 {
        return None;
    }
    let (_, right, _) = u.aim_frame();
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(at, r + BLAST_CLEAR, &mut near);
    let mut best: Option<(f32, i8)> = None;
    for &i in &near {
        let (h, o) = (sim.handle(i as usize), &sim.units[i as usize]);
        if h == me || !sim.allied(u.team, o.team) || o.mount.is_some() || !o.alive {
            continue;
        }
        let off = o.capsule().center() - at;
        let d = off.length();
        if d < r + BLAST_CLEAR && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, if off.dot(right) > 0.0 { -1 } else { 1 }));
        }
    }
    best.map(|(_, side)| side)
}

/// Card RKSLF (OURS): does the exploding shot bot `i`'s weapon holds land
/// its blast on its own side? Asked where the shot leaves, not at the
/// press: the launcher's cycle releases a salvo after the trigger
/// (InitialSalvoDelay, a second salvo; `weapon::fire_cycle`), by when the
/// muzzle may face the cover beside it. The bolt's own spawn ray along the
/// aim (spread left out); true when the blast point,
/// [`crate::weapon::EXPLOSION_OFFSET`] short of the hit, is within
/// `DamageRadiusOuter` + [`BLAST_CLEAR`] of the bot or a team-mate on foot. The PS2's cycle cancels a salvo only when the weapon
/// is put away (weapon+0xc4), and its bots fire regardless (re-soldier-ai 6).
pub(crate) fn release_blasts_own_side(sim: &Sim, i: usize) -> bool {
    let u = &sim.units[i];
    let wc = &sim.weapon_classes[u.weapon_class];
    let Some(r) = wc.ordnance.explosion.as_ref().map(|e| e.damage_outer) else {
        return false;
    };
    let speed = wc.shot_ordnance().velocity;
    if r <= 0.0 || speed <= 0.0 {
        return false;
    }
    let me = sim.handle(i);
    let (fwd, _, _) = u.aim_frame();
    let who = crate::projectile::Shooter {
        owner: me,
        team: u.team,
        weapon_class: u.weapon_class,
        is_player: u.is_player,
    };
    let b = crate::projectile::Bolt::spawn(
        u.muzzle(),
        fwd,
        speed,
        wc.ordnance.life_span,
        who,
        sim.heightfield.as_ref(),
        sim.water_plane(),
        &sim.collision,
        crate::collision::HullFilter::All,
        sim.alive_units()
            .filter(|(h, _)| *h != me)
            .map(|(h, o)| (h, o.capsule())),
    );
    if matches!(b.hit, crate::projectile::Hit::None) {
        return false;
    }
    let at = b.end - fwd * crate::weapon::EXPLOSION_OFFSET;
    let mut near = crate::ai::team::NearList::new();
    sim.units_within(at, r + BLAST_CLEAR, &mut near);
    near.iter().any(|&j| {
        let o = &sim.units[j as usize];
        o.alive
            && sim.allied(u.team, o.team)
            && (j as usize == i || o.mount.is_none())
            && (o.capsule().center() - at).length() < r + BLAST_CLEAR
    })
}

/// [`friend_in_blast`]'s margin past the explosion's outer radius (m): a
/// standing soldier's blast sphere reaches 0.73 m nearer than his centre
/// (`sim::blast::soldier_blast_sphere`) and a step more. PROVISIONAL (ours).
const BLAST_CLEAR: f32 = 1.0;

/// The aim point at a SEEN enemy `e` from `eye`, for a bolt of `speed` out of
/// a weapon of class `wc` (on foot and in a seat, VTAI). BF2: the lead point
/// offset by the TARGET's own [`radius`] along the SHOOTER's direction
/// (`unit::AimBlock`), through `error_vector` (card CLSE2). BF1: the lead
/// point offset by the shooter's own tracked error `st.err`, whole, in a direction
/// drawn anew each think - D10's model, PROVISIONAL and known wrong: the
/// PS2's BF1 bot aims at the lead point with NO error vector
/// (`analysis/re-soldier-ai.md` 18.5: B1 `FUN_00233200` -> `FUN_00232a70`; a
/// still PS2 bot's view ray passes its target at a flat 0.06 m at every
/// range). That rule is built and measured and held back (card CLSE2B): with
/// it the port's BF1 bots kill from farther off (an enemy within 20 m 10.9
/// -> 8.1 % of unit time on the 16 BF1 maps), away from the PS2, until the
/// far fire is the PS2's (card CLSE4).
///
/// `swept`: the lead is [`swept_lead`]'s, where the bolt's whole-tick
/// sweeps meet the target; otherwise the plain intercept.
#[allow(clippy::too_many_arguments)]
pub(super) fn seen_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    e: &Unit,
    speed: f32,
    wc: &WeaponClass,
    swept: bool,
) -> Vec3 {
    seen_aim_sighted(sim, me, st, eye, e, speed, wc, swept).0
}

/// [`seen_aim`], and whether its sight ray from `eye` reached the target
/// (`Some(clear)`) when it cast one: a soldier on foot aimed at from foot.
/// Issue #189: the trigger reads the answer ([`run`]) instead of casting
/// its own ray.
#[allow(clippy::too_many_arguments)]
pub(super) fn seen_aim_sighted(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    e: &Unit,
    speed: f32,
    wc: &WeaponClass,
    swept: bool,
) -> (Vec3, Option<bool>) {
    // Issue #182: a soldier on foot whose centre is behind a wall edge but
    // whose head shows is aimed at the head (`perception::sight_point`).
    let on_foot = e.mount.is_none() && sim.unit(me).is_some_and(|u| u.mount.is_none());
    let (c, clear) = match on_foot {
        true => {
            let p =
                perception::sight_point(sim, eye, e, crate::collision::HullFilter::All, [None; 2]);
            (p.unwrap_or_else(|| sim.aim_points(e).0), Some(p.is_some()))
        }
        false => (sim.aim_points(e).0, None),
    };
    let own = sim.unit(me).map_or(Vec3::ZERO, |u| u.soldier.vel);
    let aim = match swept {
        true => eye + swept_lead(c - eye, e.soldier.vel, own, speed, crate::TICK_DT),
        false => lead_point(c - eye, e.soldier.vel, speed).map_or(c, |rel| eye + rel),
    };
    let Some(u) = sim.unit(me) else {
        return (aim, clear);
    };
    // The cap is the shooter's skill's, under the tier's override (Elite).
    // An eased Hunt bot's offset is widened past it, and an adaptive-difficulty
    // drift scales it (`Sim::aim_widen`).
    let cap = sim.skill_of(u).err_cap;
    let moving = e.soldier.vel.length() / e.consts.max_speed.fmax(0.1);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let vis = e.cloak.visibility();
        let r = radius(1.0, 1.0, st.err, moving, vis, cap) * sim.aim_widen(u);
        return (aim + bf1_error_dir(sim, me) * r, clear);
    }
    let r = soldier_error_radius(e, cap) * sim.aim_widen(u);
    let off = error_vector(
        sim,
        me,
        e,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    );
    (aim + off, clear)
}

pub(crate) fn soldier_error_radius(target: &Unit, cap: f32) -> f32 {
    radius(
        target.consts.aim_size,
        stance_factor(target.soldier.stance),
        target.aim.err,
        target.soldier.vel.length() / target.consts.max_speed.fmax(0.1),
        target.cloak.visibility(),
        cap,
    )
}

/// Below this ordnance speed (m/s) [`swept_lead`] leads nothing: the sweep
/// count divides by the speed.
const MIN_LEAD_SPEED: f32 = 1e-3;

/// Where a bolt of `speed` fired this tick meets a target `rel` from the
/// shooter's eye moving at `vel`, relative to the eye, for a shooter moving
/// at `own`. Both games move the target point on by the two units' relative
/// velocity over a frame before solving the intercept (BF1 `FUN_00232a70`,
/// `analysis/re-soldier-ai.md` 18.5; BF2 the same). The port's own form of
/// that rule: a bot thinks before anyone moves, the bolt leaves after the
/// shooter's move and sweeps a whole tick at a time against targets that
/// stand still within the sweep. So the target is where it is after
/// `first` s of its own move (a tick for a soldier, none for a droid,
/// which moves after the bolts), the shooter's tick of move is taken off,
/// and the flight is counted in whole ticks: the sweep that reaches the
/// target meets it where that tick left it. An ordnance with no speed (a
/// class without one) leads nothing: the aim is the target as it stands.
fn swept_lead(rel: Vec3, vel: Vec3, own: Vec3, speed: f32, first: f32) -> Vec3 {
    if speed.is_nan() || speed <= MIN_LEAD_SPEED {
        return rel;
    }
    let dt = crate::TICK_DT;
    let start = rel - own * dt + vel * first;
    // The least whole number of sweeps `n` with |start + vel (n - 1) dt|
    // <= speed n dt: the intercept time of the point a tick behind `start`,
    // rounded up to whole ticks.
    let n = lead_point(start - vel * dt, vel, speed)
        .map_or(1.0, |p| (p.length() / (speed * dt)).ceil().fmax(1.0));
    start + vel * (dt * (n - 1.0))
}

/// The way `me`'s own aim error points this tick (BF2, [`crate::unit::AimBlock`]).
/// [ours] A bot's block turns its direction once a think (every 5th tick),
/// and the aim point, with every gun that follows it in one tick, jumped
/// with it: 0.3-2 deg each 5th tick on the Geonosis cannon from 5 m
/// (playtest 2026-10-29, "small and fast like a vibration"). Here the
/// direction turns from the last think's to this one's a fifth a tick, so
/// it reaches each think's `dir` on the tick before the next think: the
/// same directions, one think later, with no step. A human's block thinks
/// every tick.
pub(super) fn error_dir(sim: &Sim, me: UnitHandle, u: &Unit) -> Vec3 {
    let b = &u.aim;
    if u.is_human() || b.from == Vec3::ZERO {
        return b.dir;
    }
    let p = crate::unit::AimBlock::PERIOD;
    let f = ((sim.tick + u64::from(me.index)) % p + 1) as f32 / p as f32;
    turn_toward(b.from, b.dir, f)
}

/// BF1's error direction this tick (D10): [ours] turned from this think's
/// drawn direction to the next one's over the think's ticks, as
/// [`error_dir`], in place of a new direction in one tick every think.
fn bf1_error_dir(sim: &Sim, me: UnitHandle) -> Vec3 {
    let k = sim.tick / THINK_PERIOD;
    let f = (sim.tick % THINK_PERIOD + 1) as f32 / THINK_PERIOD as f32;
    let at = |k: u64| unit_dir(me.index, k, me.gen, SALT_ERR_DIR);
    turn_toward(at(k), at(k + 1), f)
}

/// The unit vector `f` of the way round from unit `a` to unit `b`.
fn turn_toward(a: Vec3, b: Vec3, f: f32) -> Vec3 {
    let n = a.cross(b);
    let s = n.length();
    let c = a.dot(b);
    if s < 1e-4 {
        // The same way, or opposite: turn about any axis across `a`.
        if c > 0.0 {
            return b;
        }
        let k = a.any_orthonormal_vector();
        let (si, co) = fmath::sin_cos(std::f32::consts::PI * f);
        return a * co + k * si;
    }
    let (si, co) = fmath::sin_cos(fmath::atan2(s, c) * f);
    let k = n / s;
    a * co + k.cross(a) * si
}

/// BF2's size term of the aim error at a remote droid: 0.17, read live as
/// radius / ((3 - 2 vis) x err) (`analysis/re-soldier-ai.md` 21.3).
pub(super) const DROID_AIM_SIZE: f32 = 0.17;

/// [`seen_aim`] at a remote droid. The error block is the one the droid's
/// controller hangs off (21.3: a unit's block is the controllable it drives):
/// the owner's error, the stance slot's constant 1.0, the droid's own speed
/// over its `MaxSpeed`, no concealment (5.3: 1.0 for what is not a soldier),
/// and a human's only while the human drives it. `swept` as for
/// [`seen_aim`]; a droid moves after the bolts in a tick, so the first
/// sweep meets it where the bot saw it.
#[allow(clippy::too_many_arguments)]
pub(super) fn droid_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    d: &Droid,
    speed: f32,
    wc: &WeaponClass,
    swept: bool,
) -> Vec3 {
    let own = sim.unit(me).map_or(Vec3::ZERO, |u| u.soldier.vel);
    let aim = match swept {
        true => eye + swept_lead(d.pos - eye, d.vel, own, speed, 0.0),
        false => lead_point(d.pos - eye, d.vel, speed).map_or(d.pos, |rel| eye + rel),
    };
    let (Some(u), Some(c)) = (sim.unit(me), sim.droid_class(d)) else {
        return aim;
    };
    let cap = sim.aim_err_cap(u);
    let moving = d.vel.length() / c.max_speed.fmax(0.1);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let r = radius(1.0, 1.0, st.err, moving, 1.0, cap) * sim.aim_widen(u);
        return aim + bf1_error_dir(sim, me) * r;
    }
    let owner = sim.unit(d.owner);
    let err = owner.map_or(0.0, |o| o.aim.err);
    let r = radius(DROID_AIM_SIZE, 1.0, err, moving, 1.0, cap) * sim.aim_widen(u);
    let human = d.controlled && owner.is_some_and(|o| o.is_human());
    aim + bubble(
        sim,
        me,
        human,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    )
}

/// [`seen_aim`] at an auto-turret: its centre under the shooter's error, as
/// at a still droid, with the droid's size term. PROVISIONAL (the PS2's size
/// term for this model was not read live).
pub(super) fn turret_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    t: &Turret,
    wc: &WeaponClass,
) -> Vec3 {
    let aim = t.centre();
    let Some(u) = sim.unit(me) else {
        return aim;
    };
    let cap = sim.aim_err_cap(u);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let r = radius(1.0, 1.0, st.err, 0.0, 1.0, cap) * sim.aim_widen(u);
        return aim + bf1_error_dir(sim, me) * r;
    }
    let err = sim.unit(t.owner).map_or(st.err, |o| o.aim.err);
    let r = radius(DROID_AIM_SIZE, 1.0, err, 0.0, 1.0, cap) * sim.aim_widen(u);
    aim + bubble(
        sim,
        me,
        false,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    )
}

pub(super) fn station_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    s: &crate::sim::Station,
    wc: &WeaponClass,
) -> Vec3 {
    let aim = s.sphere_centre;
    let Some(u) = sim.unit(me) else {
        return aim;
    };
    let cap = sim.aim_err_cap(u);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let r = radius(1.0, 1.0, st.err, 0.0, 1.0, cap) * sim.aim_widen(u);
        return aim + bf1_error_dir(sim, me) * r;
    }
    let r = radius(DROID_AIM_SIZE, 1.0, st.err, 0.0, 1.0, cap) * sim.aim_widen(u);
    aim + bubble(
        sim,
        me,
        false,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    )
}

/// BF2's error radius at a target (B2 `FUN_002ae4d0`, 18.2 and 18.3; 80 rows
/// of PS2 RAM reproduce it, `tests/radius_rows.rs`): `size` x (3 - 2 x `vis`) x
/// min(`err` x `stance` x (1 + 0.6 x `moving`), `cap`) - `size` the target's
/// model term (`SoldierConstants::aim_size`), `stance` its
/// [`stance_factor`], `err` its block's error, `moving` its speed over its
/// MaxSpeed, `cap` the skill's.
pub(crate) fn radius(size: f32, stance: f32, err: f32, moving: f32, vis: f32, cap: f32) -> f32 {
    size * (3.0 - 2.0 * vis) * (err * stance * (1.0 + ERR_SPEED_TERM * moving)).fmin(cap)
}

/// What a target's stance does to its error, inside the cap (B2
/// `FUN_0024ea00`, 18.2: the stance word's 1 crouch, 2 / 3 / 4 prone, sprint
/// and jump, 5 roll): a crouched target is aimed at half again as badly, a
/// sprinting or jumping one twice, a rolling one three times. `Fall` is not
/// one of the PS2's five and keeps 1.0 (OURS).
pub(super) fn stance_factor(stance: Stance) -> f32 {
    match stance {
        Stance::Crouch => 1.5,
        Stance::Prone | Stance::Sprint | Stance::Jump => 2.0,
        Stance::Roll => 3.0,
        // Not one of the five either (OURS): a thrown or fallen body. The
        // jets are the PS2's states 6 and 7, outside the five: 1.0.
        Stance::Stand
        | Stance::Fall
        | Stance::Jet
        | Stance::Hover
        | Stance::Thrown
        | Stance::Tumble
        | Stance::GetUp
        | Stance::Dead => 1.0,
    }
}

/// BF2 scales a bot's error by 0.3 against a target that carries no human
/// (`analysis/re-soldier-ai.md` 17.2, B2 `FUN_002a4cc8`).
pub(super) const ERR_BOT_SCALE: f32 = 0.3;

/// What BF2 does to the error vector `off` between the block and the aim
/// point `d` metres away, for a shot of weapon class `wc` (cards CLSE and
/// CLSE2, `analysis/re-soldier-ai.md` 17.2 and 18.4: B2 `FUN_002a4cc8`, then
/// `FUN_002a50c0`'s factor): times the class's `AIBubbleSizeMultiplier`; it
/// never points below the aim point; it is nothing when the shooter rides
/// with a human, 0.3 of itself against a target that carries no human and
/// whole against one that does; and it grows with the range, x (d /
/// `AIBubbleScaleDistDivider` + 0.5), at most `AIBubbleScaleClamp`. So a bot
/// hits a bot at arm's length and misses it far off, and a player is three
/// times as hard to hit as a bot. PROVISIONAL (left out): the U(2, 3) m
/// upper clamp of y (above the radius's cap), the perpendicular draw of a
/// shooter at full speed, and the two EntityFlyer terms (x 0.1 against a
/// flyer when the shooter's state is 1; a flyer in state 2 exempt from the
/// clamp - 17.2 steps 4 and 6: the port has no flyer).
fn error_vector(sim: &Sim, me: UnitHandle, e: &Unit, off: Vec3, d: f32, wc: &WeaponClass) -> Vec3 {
    bubble(sim, me, e.is_human() || carries_human(sim, e), off, d, wc)
}

fn bubble(sim: &Sim, me: UnitHandle, human: bool, off: Vec3, d: f32, wc: &WeaponClass) -> Vec3 {
    if sim.unit(me).is_some_and(|u| carries_human(sim, u)) {
        return Vec3::ZERO;
    }
    bubble_offset(human, off, d, wc)
}

pub(crate) fn bubble_offset(human: bool, mut off: Vec3, d: f32, wc: &WeaponClass) -> Vec3 {
    off *= wc.ai_bubble_size;
    off.y = off.y.fmax(0.0);
    // Card DPRX: a proxy is a human target too (the shooter test above
    // stays `is_player`: a proxy shooting aims with a bot's error).
    if !human {
        off *= ERR_BOT_SCALE;
    }
    off * (d / wc.ai_bubble_dist + 0.5).fmin(wc.ai_bubble_clamp)
}

/// Is `u` a human, or riding a vehicle a human rides (B2 `FUN_002a7fd8`:
/// the humans among the occupants of the unit's entity)?
fn carries_human(sim: &Sim, u: &Unit) -> bool {
    u.is_player
        || u.mount
            .and_then(|m| sim.vehicle(m.vehicle))
            .is_some_and(|v| {
                v.seats
                    .iter()
                    .filter_map(|s| s.occupant.and_then(|h| sim.unit(h)))
                    .any(|o| o.is_player)
            })
}

/// [`AiState::burst`] of a weapon with unlimited rounds: a burst that no
/// shot count ends (card BRSTU).
pub(super) const HEAT_BURST: u8 = u8::MAX;

/// The weapon a burst is fired with, as [`fire_discipline`] reads it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Meter {
    /// The weapon's heat now, 0..1 (`WeaponState::heat`).
    pub heat: f32,
    /// Unlimited rounds: `RoundsPerClip` under 1 or an endless reserve.
    pub unlimited: bool,
}

/// D11's burst counter, once per tick before the fire decision (on foot and
/// in a seat, VTAI); FIRE goes down only while a burst runs (`st.burst > 0`)
/// and the pause has passed. `wc` is the weapon fired: the bounds and the
/// pause are its class's Barrage keys (card CLSE4).
///
/// Card BRSTU (`analysis/re-soldier-ai.md` 23.2, B2 `FUN_002bac98`, B1
/// `FUN_0023c9c8`): the PS2's n counts ROUNDS spent, so a weapon with
/// unlimited rounds (every seat gun, the repeater, the chaingun) is never
/// held to n ([`HEAT_BURST`]). The meter is the heat: a burst starts only
/// when n shots' heat fits in what is left ([`heat_fits`]) and ends when
/// one more salvo would not ([`heat_spent`]), then the class's pause from
/// that tick. With `HeatPerShot` 0 an unlimited burst lasts as long as the
/// bot fires. A counted weapon's burst: the previous tick's shot spends one
/// and an empty burst starts the pause, counted from that last shot.
/// Not built: a bot that stops wanting to fire owes no pause on the PS2
/// (23.3), and its next burst draws a new n. So the n a waiting burst tests
/// is redrawn each tick here: an n kept until the want drops would hold a
/// gun whose n shots cost exactly a full meter (not over 1, so not capped:
/// BF1 Hoth's turret cannon, 4 x 0.25) off for as long as it has a target.
pub(super) fn fire_discipline(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    st: &mut AiState,
    wc: &crate::weapon::WeaponClass,
    m: Meter,
    skill: &crate::skill::Skill,
) {
    // A weapon switch across the two kinds ends the burst, owing nothing.
    if (st.burst == HEAT_BURST) != m.unlimited && st.burst != 0 {
        st.burst = 0;
    }
    if st.burst > 0 && st.burst != HEAT_BURST && sim.tick > 0 && u.last_shot_tick == sim.tick - 1 {
        st.burst -= 1;
        if st.burst == 0 {
            st.pause_until = u.last_shot_tick + pause_ticks(sim.ground_rules, wc, skill);
        }
    }
    if st.burst > 0 && heat_spent(wc, m.heat) {
        st.burst = 0;
        st.pause_until = sim.tick + pause_ticks(sim.ground_rules, wc, skill);
    }
    if st.burst == 0 && sim.tick >= st.pause_until {
        let n = burst_len(sim.ground_rules, wc, me, sim.tick, skill);
        if heat_fits(wc, n, m.heat) {
            st.burst = if m.unlimited { HEAT_BURST } else { n };
        }
    }
}

/// One salvo's heat (`HeatPerShot` x `ShotsPerSalvo`), and the salvo's shot
/// count (at least one).
fn salvo_heat(wc: &WeaponClass) -> (f32, f32) {
    let s = wc.shots_per_salvo.max(1) as f32;
    (wc.heat_per_shot * s, s)
}

/// The PS2's start test (state 2): n shots' heat, whole salvos, capped at
/// 0.99, under what is left of the meter.
pub(crate) fn heat_fits(wc: &WeaponClass, n: u8, heat: f32) -> bool {
    let (h, s) = salvo_heat(wc);
    let mut cost = (f32::from(n) / s).ceil() * h;
    if cost > 1.0 {
        cost = 0.99;
    }
    cost < 1.0 - heat
}

/// The PS2's end test (state 3): the heat is within one salvo (capped at
/// 0.99) and 0.0001 of full.
pub(crate) fn heat_spent(wc: &WeaponClass, heat: f32) -> bool {
    let (mut h, _) = salvo_heat(wc);
    if h >= 1.0 {
        h = 0.99;
    }
    1.0 - h - 0.0001 <= heat
}

/// Card STTAP: one tick of a bot's trigger on a `TriggerSingle` weapon
/// (`analysis/re-round-stalls.md` §2 C4) — is FIRE down this tick? `want` is
/// the fire decision before any cadence. A press that lands in the weapon's
/// ShotDelay, reload or overheat fires nothing, as on the PS2.
///
/// - **BF2** (`FUN_002baf70`): a press lasts one tick, sets the gate and draws
///   the re-arm `U(0.2, 2.0) × tap_x` s; every other wanting tick releases,
///   and clears the gate once the re-arm has passed. An idle tick sets the
///   gate with nothing to wait for, so the first press comes on the second
///   wanting tick. A sniper (TriggerSingle and ZoomMax ≥ 6, `FUN_002ace10`)
///   goes to `FUN_002baa38` instead: one press, then `U(2, 3)` s.
/// - **BF1** (`FUN_0023cc20` inside `FUN_0023cd40`): the trigger byte runs
///   1 → 2 → −1 → −2 → 1 while the bot wants to fire, a fresh press every
///   fourth tick; a sniper first passes `FUN_0023c698`'s `U(2, 3)` s cooldown.
///   PROVISIONAL: that function's `weapon+0xcc == 0` test is taken as true.
pub(super) fn tap(
    sim: &Sim,
    me: UnitHandle,
    st: &mut AiState,
    wc: &crate::weapon::WeaponClass,
    skill: &crate::skill::Skill,
    want: bool,
) -> bool {
    let hz = crate::TICK_HZ as f32;
    let draw = unit_unit(me.index, sim.tick, me.gen, SALT_TAP);
    let sniper = wc.zoom_max >= 6.0;
    match sim.ground_rules {
        crate::soldier::GroundRules::Bf2 if sniper => {
            if !want || sim.tick < st.snipe_until {
                return false;
            }
            st.snipe_until = sim.tick + ((2.0 + draw) * hz).ceil() as u64;
            true
        }
        crate::soldier::GroundRules::Bf2 => {
            if !want {
                st.tap_until = 0;
                st.tap_gate = true;
                false
            } else if !st.tap_gate {
                st.tap_gate = true;
                let secs = skill.tap_x * (0.2 + 1.8 * draw);
                st.tap_until = sim.tick + (secs * hz) as u64;
                true
            } else {
                if sim.tick > st.tap_until {
                    st.tap_gate = false;
                }
                false
            }
        }
        crate::soldier::GroundRules::Bf1 => {
            let mut want = want;
            if sniper {
                if sim.tick <= st.snipe_until {
                    want = false;
                } else if want {
                    st.snipe_until = sim.tick + ((2.0 + draw) * hz) as u64;
                }
            }
            let b = st.tap_byte;
            let press = want && (b == 0 || b == 1 || b <= -2);
            st.tap_byte = match (press, b) {
                (true, 0) => 2,
                (true, b) if b < 0 => 1,
                (true, b) => (b + 1).min(100),
                (false, 0) => -2,
                (false, b) if b < 0 => (b - 1).max(-100),
                (false, _) => -1,
            };
            // A byte that was never set goes straight to 2, which the
            // weapon's predicate (byte == 1) does not fire on.
            press && b != 0
        }
    }
}

/// D11: the next burst length with `wc` (card CLSE4,
/// `analysis/re-soldier-ai.md` 20.3). BF2 (`FUN_002bac98`): `max(2,
/// trunc(min + U[0, max − min)·t))`, t the skill's - 3 at the lowest level
/// and 3..5 at the highest for the class defaults 3 / 6. BF1
/// (`FUN_0023c9c8`): a uniform integer of min..=max, no skill term.
pub(crate) fn burst_len(
    rules: crate::soldier::GroundRules,
    wc: &crate::weapon::WeaponClass,
    me: UnitHandle,
    tick: u64,
    skill: &crate::skill::Skill,
) -> u8 {
    let [min, max] = wc.barrage.map(f32::from);
    let draw = unit_unit(me.index, tick, me.gen, SALT_BURST);
    match rules {
        crate::soldier::GroundRules::Bf2 => {
            ((min + draw * (max - min).fmax(0.0) * skill.burst_t) as u8).max(2)
        }
        // (At least one: a burst of none is the port's "between bursts".)
        crate::soldier::GroundRules::Bf1 => {
            ((min + (draw * (max - min + 1.0).fmax(1.0)).floor()).fmin(max.fmax(min)) as u8).max(1)
        }
    }
}

/// D11: ticks of the inter-burst pause with `wc`: BF2 `(1.5 − 0.8·t) ×
/// BarrageDelay` (`FUN_002bac98`, state 2), BF1 the delay flat.
pub(crate) fn pause_ticks(
    rules: crate::soldier::GroundRules,
    wc: &crate::weapon::WeaponClass,
    skill: &crate::skill::Skill,
) -> u64 {
    let factor = match rules {
        crate::soldier::GroundRules::Bf2 => skill.pause_mult,
        crate::soldier::GroundRules::Bf1 => 1.0,
    };
    (factor * wc.barrage_delay * crate::TICK_HZ as f32)
        .round()
        .fmax(0.0) as u64
}

/// One tick of the D9 aim tracker (RE §4.2; B2 `FUN_002a83e0`, B1
/// `FUN_00236700`): `ad` the aim direction, `av` its rate, `dir` the wanted
/// direction. More than 30° off, `ad` slews 30° toward `dir` and the rate is
/// zeroed; then, in the same call, the second-order step: the acceleration
/// that would reach `dir` next tick, `((dir − ad)/dt − av)/dt`, clamped to
/// `accel`, MINUS `av · damping` (the damping is outside the clamp), then
/// `av += a·dt`, `ad = unit(ad + av·dt)`. `ground`: a ground round, where a
/// point almost straight behind is slewed round the vertical ([`slew`]).
pub(super) fn track_step(
    ad: Vec3,
    av: Vec3,
    dir: Vec3,
    accel: f32,
    damping: f32,
    dt: f32,
    ground: bool,
) -> (Vec3, Vec3) {
    let (mut ad, mut av) = (ad, av);
    if ad.dot(dir) < SLEW_COS {
        ad = slew(ad, dir, ground);
        av = Vec3::ZERO;
    }
    let mut a = ((dir - ad) / dt - av) / dt;
    let mag = a.length();
    if mag >= accel && mag > 0.0 {
        a *= accel / mag;
    }
    av += (a - av * damping) * dt;
    let next = ad + av * dt;
    let ad = if next.length() < 1e-6 {
        dir
    } else {
        next.normalize()
    };
    (ad, av)
}

/// cos 160°: a wanted direction within 20° of straight behind the tracked
/// one is slewed round the vertical ([`slew`]). OURS; replace: see `slew`.
const BEHIND_COS: f32 = -0.9397;

/// Rotate `from` 30° toward `to` about their common perpendicular (D9's slew,
/// RE §4.2 step 3). Falls back to `to` when the two are (anti)parallel, where
/// the axis is undefined. `ground`: a ground round (the vertical-axis turn
/// below is a ground rule; a space round's bots slew as they did).
fn slew(from: Vec3, to: Vec3, ground: bool) -> Vec3 {
    let axis = from.cross(to);
    let len = axis.length();
    if len < 1e-6 {
        return to;
    }
    let mut k = axis / len;
    // A point almost straight behind: the common perpendicular is set by
    // the few centimetres of height difference, and the 30° steps went over
    // the pole — a bot with a contact behind it stared at the floor for
    // five ticks (playtest C4's pose, by another road). OURS: the turn is
    // made round the vertical, the way a soldier turns; replace: the PS2's
    // own answer at the antiparallel case, if its slew (RE §4.2 step 3)
    // has one.
    if ground && from.dot(to) < BEHIND_COS && from.y.abs() < 0.9 && to.y.abs() < 0.9 {
        k = if axis.y < 0.0 { -Vec3::Y } else { Vec3::Y };
    }
    // Rodrigues at 30°, in `fmath`-free constants (no libm in core).
    (from * SLEW_COS + k.cross(from) * SLEW_SIN + k * k.dot(from) * (1.0 - SLEW_COS)).normalize()
}

#[cfg(test)]
mod tests;
