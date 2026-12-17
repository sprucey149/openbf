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
use super::draw::{unit_unit, SALT_CHARGE};
use super::fix::ServePlan;
use super::state::{AiState, NavTick};
use super::{
    AIM_TOLERANCE, CHARGE_MIN, ERR_GROWTH, ERR_MAX, ERR_NO_TARGET, LINE_SPREAD, THINK_PERIOD,
};
use crate::autoturret::Turret;
use crate::fmath;
use crate::fmath::FloatExt;
use crate::perception::{self, Contact};
use crate::remote::Droid;
use crate::sim::{buttons, PadState, Sim};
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

mod burst;
mod error;
mod line;

pub(crate) use burst::{burst_len, heat_fits, heat_spent, pause_ticks};
pub(super) use burst::{fire_discipline, tap, track_step, Meter};
pub(super) use error::{
    droid_aim, seen_aim, seen_aim_sighted, station_aim, turret_aim, ERR_BOT_SCALE,
};
pub(crate) use error::{radius, soldier_error_radius};
use line::{friend_in_blast, friend_in_line, shot_late};
pub(crate) use line::{friend_near_blast, item_line_blocked, release_blasts_own_side};

#[cfg(test)]
mod tests;
