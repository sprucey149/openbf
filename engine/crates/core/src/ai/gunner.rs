//! A bot's seat gun (card VTAI): the pad a seated bot makes for its seat's
//! weapons. `Sim::seat_gun` then moves the look and the aimer and fires, as
//! it does for a human, and holds the shot to the fairness rule.
//!
//! The rules are on foot's (`brain::think`, `gunner_foot::run`): the target is the one this
//! bot's perception SEES (`perception::scan` looks from the seat's eye along
//! the gun's look), aimed at through the lead point and the aim error (BF2: the target's own);
//! FIRE waits for the tier's reaction, the weapon's range, D11's bursts and
//! pauses, and the gun within [`AIM_TOLERANCE`] of the aim point. Card
//! BRSTU: a seat gun with unlimited rounds bursts on its heat, not a shot
//! count, and a single-shot seat gun is tapped.
//!
//! OURS, PROVISIONAL (the PS2's AI gunner, B1 FUN_00223850's MountedTurret
//! acquisition, re-vehicles §9, is located, not transcribed): the look goes
//! straight at the aim point at the aimer's full stick rates — the seat's
//! rates stand in for on foot's D9 tracker (for a building turret the aim
//! point first goes through [turret_track], OURS, PROVISIONAL: within
//! [TURRET_AIM_FREE] of the point its turn changes by at most
//! [TURRET_AIM_ACCEL]); the tolerance
//! is a cone about the BARREL (on foot's is per axis about the look); with
//! nothing seen the look returns to the aimer's rest (card TURR: a turret
//! gunner's to the last known point of what it can hit). Card STCHG shares
//! on foot's charge release policy (re-turret-ai §7; re-ai-difficulty
//! §4.4), before tap dispatch.
//! A building turret's look turns by the PS2's rate law (card VTURL,
//! `gun::Turn`): the bot asks for the rate that would stop on its aim -
//! at most what the filter can brake from (BF1 `gap x filter`, BF2
//! `sqrt(2 filter gap)`) and the gap in one tick - and turns the short way
//! round a turret that wraps. Its AIMER takes the point [`aim`] returns
//! (`ai::ManState::aim`, card TURR) in place of the camera ray's hit, as the
//! PS2's does for a seat with no player (B1 `FUN_0026d748` hands it the AI's
//! own aim, `FUN_00236700`, B1:191963-191967); and it sees from its muzzle
//! (`perception::scan`).
//!
//! A ground seat (a hover's, a walker's, a building turret's) fires the seat
//! weapon its think chose (`seat_fight::pick`: weapon 0 on FIRE, weapon 1 on
//! SECONDARY_FIRE) with that weapon's heat, and holds its fire at a vehicle
//! none of its weapons may be used on (the PS2's seat refusal,
//! `analysis/re-turret-ai.md` C9). OURS, PROVISIONAL: a hover driver's shot
//! at a ground vehicle is on when the barrel's line crosses that vehicle's
//! sphere, since the hull it is held to settles a few degrees off its aim.

use super::gunner_foot::{charge, droid_aim, fire_discipline, seen_aim, tap, turret_aim, Meter};
use super::state::AiState;
use super::AIM_TOLERANCE;
use crate::collision::lead_point;
use crate::fmath;
use crate::fmath::FloatExt;
use crate::perception;
use crate::sim::{buttons, PadState, Sim};
use crate::unit::UnitHandle;
use crate::vehicle::{gun, VehicleKind};

const FLYER_AIM_CONE: f32 = 22.5 * std::f32::consts::PI / 180.0;
const FLYER_NEAR: f32 = 50.0;
const FLYER_MISS: f32 = 200.0;
const HUMAN_HOLD: f32 = 50.0;
const HUMAN_SPHERE: f32 = 1.0;

/// Whose look [`aim`] moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Look {
    /// A gunner: both axes at the aimer's rates.
    Seat,
    /// A hover's pilot: the right stick's x is the driver's turn, so only
    /// the pitch moves.
    Steering,
    /// A walker's pilot (card WAI): the look is the walker's own aim, moved
    /// by its integrator at the class's rates (re-walker §3 I7-I15) — the
    /// PS2's AI aims it with the same one-tick stick (re-walker-ai §4).
    Walker { yaw_rate: f32, pitch_rate: f32 },
}

/// Aim `me`'s seat gun and press FIRE when the shot is on. With no target
/// seen the look goes to `idle` (card TURR: a turret gunner's last known
/// point of what it can hit), else to the rest. Returns the point aimed at
/// (the seen target's aim point, else `idle`).
pub(super) fn aim(
    sim: &Sim,
    me: UnitHandle,
    st: &mut AiState,
    pad: &mut PadState,
    look: Look,
    idle: Option<glam::Vec3>,
) -> Option<glam::Vec3> {
    let (Some(s), Some(u)) = (sim.seat_look(me), sim.unit(me)) else {
        return None;
    };
    // A ground seat fires the weapon its think chose, and holds its fire at
    // a vehicle none of its weapons may be used on (`seat_fight`).
    let ground = super::seat_fight::seat_weapon(sim, u, st);
    let hold = ground.is_some_and(|(_, h)| h);
    let (k, w) = match ground {
        Some((k, _)) => s.gun.weapons.get(k).map(|w| (k, w)).or(s
            .gun
            .weapons
            .first()
            .map(|w| (0, w)))?,
        None => (0, pilot_channel(sim, u, &s)?),
    };
    let wc = &sim.weapon_classes[w.class];
    let skill = sim.skill_of(u);
    let tier = sim.unit_tier(u);
    let held = st.target.and_then(|h| perception::contact_of(st, h));
    let seen = held.filter(|c| c.seen_now);
    let enemy = seen.and_then(|c| c.handle.live_unit(sim));
    let droid = seen
        .and_then(|c| c.handle.droid())
        .and_then(|id| sim.live_droid(id));
    let turret = seen
        .and_then(|c| c.handle.turret())
        .and_then(|id| sim.live_turret(id));
    let station = seen
        .and_then(|c| c.handle.station())
        .and_then(|id| sim.stations.get(usize::from(id)).filter(|s| !s.destroyed));
    let speed = wc.shot_ordnance().velocity;
    let piloting = flyer_pilot(sim, me, &s);
    let tow = wc.ordnance.tow.filter(|_| matches!(look, Look::Seat));
    if tow.is_some() && sim.tow_seat_locked(me) {
        return None;
    }
    let (point, centre) = if let Some(class) = tow {
        let leg = sim.tow_leg_aim(me, &s, class);
        (leg, leg)
    } else {
        // [ours] A proxy's hand aims a gun seat too (`proxy::hand`, its
        // `seat` multiplier); a pilot keeps the flyer's own lead.
        let hand = u.proxy_human.and_then(|p| p.hand);
        let point = enemy
            .map(|e| {
                piloting
                    .then(|| led_flyer(sim, s.eye, e, speed))
                    .flatten()
                    .or_else(|| {
                        let h = hand?;
                        let c = held?;
                        Some(super::proxy::hand::aim(
                            &h,
                            me,
                            sim.tick,
                            c.first_seen,
                            s.eye,
                            e,
                            speed,
                            super::proxy::hand::Shooter::of(sim, u),
                            super::proxy::hand::moving(sim, e),
                        ))
                    })
                    .unwrap_or_else(|| seen_aim(sim, me, st, s.eye, e, speed, wc, false))
            })
            .or_else(|| droid.map(|d| droid_aim(sim, me, st, s.eye, d, speed, wc, false)))
            .or_else(|| turret.map(|t| turret_aim(sim, me, st, s.eye, t, wc)))
            .or_else(|| station.map(|st_ent| st_ent.sphere_centre));
        let centre = enemy
            .map(|e| sim.aim_points(e).0)
            .or(droid.map(|d| d.pos))
            .or(turret.map(|t| t.centre()))
            .or(station.map(|s| s.sphere_centre));
        (point, centre)
    };
    let at = point.or(idle);
    let at = match (look, s.gun.turn) {
        (Look::Seat, Some(_)) => turret_track(st, &s, at),
        _ => at,
    };

    if let (Look::Seat, Some(t)) = (look, s.gun.turn) {
        let want = at.map(|p| gun::angles(s.rot.inverse() * (p - s.eye)));
        turn_stick(&t, s.look, want, pad);
    } else {
        // The look: `Sim::seat_gun` turns yaw by −rx·rate·dt and pitch by
        // +ry·rate·dt, so the stick that closes the gap in one tick, clamped.
        let a = s.gun.aimer;
        let want = at.map_or(a.rest(), |p| gun::angles(s.rot.inverse() * (p - s.eye)));
        let want = (
            want.0.clamp(a.yaw[0], a.yaw[1]),
            want.1.clamp(a.pitch[0], a.pitch[1]),
        );
        let dt = crate::TICK_DT;
        let (yaw_rate, pitch_rate) = match look {
            Look::Walker {
                yaw_rate,
                pitch_rate,
            } => (yaw_rate, pitch_rate),
            _ => (a.yaw_rate, a.pitch_rate),
        };
        let yaws = match look {
            Look::Seat => !s.gun.pilot,
            Look::Steering => false,
            Look::Walker { .. } => true,
        };
        if yaws && yaw_rate > 0.0 {
            pad.rx = PadState::quantize(((s.look.0 - want.0) / (yaw_rate * dt)).clamp(-1.0, 1.0));
        }
        if pitch_rate > 0.0 {
            pad.ry = PadState::quantize(((want.1 - s.look.1) / (pitch_rate * dt)).clamp(-1.0, 1.0));
        }
    }

    // Card BRSTU: the seat gun's own heat, and its rounds - unlimited when
    // the class's `RoundsPerClip` is under 1 or the slot's `WeaponAmmo` is.
    let meter = Meter {
        heat: seat_heat(sim, u, k).unwrap_or(0.0),
        unlimited: w.infinite || wc.infinite_ammo(),
    };
    fire_discipline(sim, me, u, st, wc, meter, &skill);
    // A building turret's aimer was handed last tick's point (`ManState::aim`)
    // and turns about its pivot to this tick's before the shot leaves.
    let last = st.ride.and_then(|r| r.man).and_then(|m| m.aim);
    let pivot = u
        .mount
        .and_then(|m| sim.vehicle(m.vehicle))
        .map(|v| v.pos + s.rot * s.gun.pivot);
    let reach = s.gun.aimer.yaw_rate.fmin(s.gun.aimer.pitch_rate) * crate::TICK_DT;
    // OURS, PROVISIONAL (`seat_fight`): a hover driver's gun is held to the
    // hull, which its steering turns toward the aim point but settles a few
    // degrees off; against a ground vehicle the shot is on when the barrel's
    // line crosses that vehicle's sphere (its blast sphere, else its seat
    // sphere) at the aim point. measure: VEHICLE_CENSUS seat_vhit per seat_shot.
    let hull = matches!(look, Look::Steering)
        .then(|| ground.and(enemy))
        .flatten()
        .and_then(|e| sim.vehicle(e.mount?.vehicle))
        .filter(|v| v.kind != VehicleKind::Flyer)
        .map(|v| {
            let r = sim.vehicle_blast_sphere(v).1;
            if r > 0.0 {
                r
            } else {
                sim.seat_setup
                    .get(v.class as usize)
                    .and_then(Option::as_ref)
                    .map_or(0.0, |x| x.radius)
            }
        });
    let shot = centre.zip(point).is_some_and(|(c, p)| {
        let cos_tol = fmath::sin_cos(AIM_TOLERANCE).1;
        let to = |q: glam::Vec3| (q - s.muzzle).normalize_or_zero();
        // [ours] Or the barrel is on last tick's point and the aimer, at its
        // rate, reaches this tick's: the barrel read here trails the point
        // by a tick. At the Geonosis cannon (muzzle 2.5 m before the pivot)
        // a man walking round it 5 m out moves 3.4 deg a tick seen from the
        // muzzle, past the cone on every tick once the aim point moved
        // smoothly (`gunner_foot::error_dir`); before, only a think's jump
        // against his walk let a shot go.
        let turned = |q: glam::Vec3, o: glam::Vec3| {
            (q - o).normalize_or_zero().dot((p - o).normalize_or_zero()) >= fmath::sin_cos(reach).1
        };
        let on = if piloting {
            flyer_on_target(s.rot * glam::Vec3::Z, p - s.eye)
                && !human_friend_on_nose(sim, u.team, s.muzzle, s.rot * glam::Vec3::Z)
        } else {
            to(p).dot(s.barrel) >= cos_tol
                || hull.is_some_and(|r| {
                    let off = p - s.muzzle;
                    let along = off.dot(s.barrel);
                    along > 0.0 && (off - s.barrel * along).length_squared() < r * r
                })
                || last
                    .zip(pivot)
                    .is_some_and(|(q, o)| to(q).dot(s.barrel) >= cos_tol && turned(q, o))
        };
        let range = (c - s.muzzle).length();
        let ready = tow.is_some()
            || held.is_some_and(|c| perception::fireable(&c, sim.tick, tier.reaction_ticks));
        ready && on && range <= tow.map_or(wc.engage_range(), |class| class.initial_length)
    }) && !hold
        && !(ground.is_some() && explosive_near_friend(sim, me, u.team, &s, wc, point));
    if wc.max_pressed_time > 0.0 {
        if centre.is_some() {
            let want_fire = shot && st.burst > 0 && sim.tick >= st.pause_until;
            charge(sim, me, st, wc, &skill, want_fire, false, pad);
        } else {
            if wc.trigger_single {
                tap(sim, me, st, wc, &skill, false);
            }
            st.charge_until = 0;
        }
    } else if wc.trigger_single {
        // Card BRSTU: a single-shot seat gun is TAPPED, by on foot's rule
        // (card STTAP; one trigger function for every seat on the PS2,
        // `re-soldier-ai.md` 23.2) - a held trigger fires it once.
        if tap(sim, me, st, wc, &skill, shot) {
            pad.buttons |= buttons::FIRE;
        }
    } else if shot && st.burst > 0 && sim.tick >= st.pause_until {
        pad.buttons |= buttons::FIRE;
    }
    // The second seat weapon is on SECONDARY_FIRE (`sim::guns`).
    if k == 1 && pad.buttons & buttons::FIRE != 0 {
        pad.buttons = (pad.buttons & !buttons::FIRE) | buttons::SECONDARY_FIRE;
    }
    at
}

/// OURS, PROVISIONAL: the most a building turret bot's aim direction
/// speeds up or slows down, rad/s^2: 0.0035 rad (0.2 deg) of change in its
/// turn a tick (the `gun_smooth` bound is 0.3 deg). measure: the PS2's
/// seat aim tracker (card VAIM), and bot turret hits per shot.
const TURRET_AIM_ACCEL: f32 = 0.0035 * (crate::TICK_HZ * crate::TICK_HZ) as f32;

/// OURS, PROVISIONAL: the gap (rad, 1 deg) between the look and the
/// wanted point within which [turret_track] takes the aim over. Farther
/// off, the point goes to the look as it is and the gun's own rate law
/// (gun::Turn) makes the large turn, as before the tracker: that settles
/// at once, where a tracker sped up past this gap rang (the Geonosis
/// cannon swung +-4 to 7 deg after coming round). measure: acquisition
/// against the PS2's seat aim tracker (card VAIM).
const TURRET_AIM_FREE: f32 = 0.0175;

/// OURS, PROVISIONAL: the gap (rad, 5 deg) between the tracked direction and
/// the wanted point past which the tracker lets go (a new target): over the
/// step of a man knocked down near the gun (0.15 m at 5 m, 1.7 deg), under
/// a target switch.
const TURRET_AIM_DROP: f32 = 0.087;

/// A building turret bot's aim point. Once the look is within
/// [TURRET_AIM_FREE] of the wanted point, a tracker from the eye whose
/// turn changes by at most [TURRET_AIM_ACCEL] a tick, at the wanted
/// point's range: it turns as the wanted point did last tick and closes the
/// gap no faster than it can still stop from. The look's stick and the
/// aimer then follow it. Farther off (or once the tracker is
/// [TURRET_AIM_DROP] behind), the wanted point as it is. For a bot in the
/// seat the PS2 hands the aimer's wanted direction to the AI's aim function
/// first (re-turret-draw 2.3, B2 FUN_002a83e0, not read for a seat);
/// OURS: this law in its place. Before, both went straight at the point,
/// so a step in it (a man knocked down by the shot, his aim point 0.15 m
/// lower) turned the Hoth dish 0.4 deg in one tick after a still one. The
/// state is in [super::state::ManState]; with no point it stops.
fn turret_track(
    st: &mut AiState,
    s: &crate::sim::SeatLook,
    at: Option<glam::Vec3>,
) -> Option<glam::Vec3> {
    use glam::Vec3;
    // Only a building turret's bot (`man`) hands its aimer a point.
    let Some(m) = st.ride.as_mut().and_then(|r| r.man.as_mut()) else {
        return at;
    };
    let Some(p) = at else {
        (m.want, m.track, m.track_rate) = (None, Vec3::ZERO, Vec3::ZERO);
        return None;
    };
    let last = m.want.replace(p);
    let to = p - s.eye;
    let d = to.length();
    if d < 1e-3 {
        return at;
    }
    let want = to / d;
    let dt = crate::TICK_DT;
    // The wanted direction's own turn since last tick.
    let turn = last
        .and_then(|q| (q - s.eye).try_normalize())
        .map_or(Vec3::ZERO, |w| (want - w) / dt);
    let (ad, av) = if m.track == Vec3::ZERO {
        // Not tracking: the gun's own law makes a large turn. By the cosine,
        // not the chord, so a point behind the look is far off too.
        if s.view.dot(want) < fmath::sin_cos(TURRET_AIM_FREE).1 {
            return at;
        }
        (s.view, turn - s.view * s.view.dot(turn))
    } else if m.track.dot(want) < fmath::sin_cos(TURRET_AIM_DROP).1 {
        (m.track, m.track_rate) = (Vec3::ZERO, Vec3::ZERO);
        return at;
    } else {
        (m.track, m.track_rate)
    };
    // The rate that lands on it this tick, its part beyond that turn no more
    // than it can still stop from over the gap (at most 5 deg here).
    let gap = want - ad * ad.dot(want);
    let close = gap / dt - turn;
    let most = (2.0 * TURRET_AIM_ACCEL * gap.length()).sqrt();
    let goal = turn + close.clamp_length_max(most);
    let dv = goal - av;
    let max = TURRET_AIM_ACCEL * dt;
    let av = if dv.length() > max {
        av + dv * (max / dv.length())
    } else {
        goal
    };
    let ad = (ad + av * dt).try_normalize().unwrap_or(want);
    // The rate stays across the direction.
    m.track_rate = av - ad * ad.dot(av);
    m.track = ad;
    Some(s.eye + ad * d)
}

/// OURS (card TKFIX's rule carried to a ground seat): a seat's missile or
/// shell is not fired while a friend on foot is in its line of fire
/// (`gunner_foot::item_line_blocked`) or within [`SEAT_BLAST_CLEAR`] of the
/// aim point - the fighter tank's missile, newly fired at vehicles, killed
/// the friends round its target. It holds against every target, a soldier
/// as much as a vehicle (a tank shell or a mortar turret's round at a
/// soldier with a friend beside him included). measure: VEHICLE_CENSUS
/// teamkill by seat.
fn explosive_near_friend(
    sim: &Sim,
    me: UnitHandle,
    team: u8,
    s: &crate::sim::SeatLook,
    wc: &crate::weapon::WeaponClass,
    point: Option<glam::Vec3>,
) -> bool {
    use crate::weapon::OrdKind;
    let Some(p) = point else {
        return false;
    };
    if !matches!(wc.ordnance.kind, OrdKind::Missile | OrdKind::Shell) && wc.guided.is_none() {
        return false;
    }
    let right = s.barrel.cross(glam::Vec3::Y).normalize_or_zero();
    let up = right.cross(s.barrel);
    super::gunner_foot::item_line_blocked(sim, team, s.muzzle, (s.barrel, right, up), p, 0.0)
        || sim.alive_units().any(|(h, o)| {
            h != me
                && o.team == team
                && o.mount.is_none()
                && o.soldier.pos.distance_squared(p) < SEAT_BLAST_CLEAR * SEAT_BLAST_CLEAR
        })
}

/// OURS: a seat's explosive is held with a friend on foot this near its aim
/// point, m - a little past the launchers' 4 m outer blast and the fighter
/// tank missile's. measure: VEHICLE_CENSUS teamkill by seat.
const SEAT_BLAST_CLEAR: f32 = 8.0;

pub(super) fn free_fire(sim: &Sim, me: UnitHandle, st: &mut AiState, pad: &mut PadState) {
    let (Some(s), Some(u)) = (sim.seat_look(me), sim.unit(me)) else {
        return;
    };
    let Some(w) = pilot_channel(sim, u, &s) else {
        return;
    };
    if human_friend_on_nose(sim, u.team, s.muzzle, s.rot * glam::Vec3::Z) {
        return;
    }
    let wc = &sim.weapon_classes[w.class];
    let skill = sim.skill_of(u);
    if wc.max_pressed_time > 0.0 {
        let want = st.burst > 0 && sim.tick >= st.pause_until;
        charge(sim, me, st, wc, &skill, want, false, pad);
    } else if wc.trigger_single {
        if tap(sim, me, st, wc, &skill, true) {
            pad.buttons |= buttons::FIRE;
        }
    } else if st.burst > 0 && sim.tick >= st.pause_until {
        pad.buttons |= buttons::FIRE;
    }
}

fn pilot_channel<'a>(
    sim: &Sim,
    u: &crate::unit::Unit,
    s: &'a crate::sim::SeatLook,
) -> Option<&'a crate::vehicle::gun::GunWeapon> {
    let channel = s
        .gun
        .pilot
        .then(|| u.mount.and_then(|m| sim.vehicle(m.vehicle)))
        .flatten()
        .map_or(0, |v| usize::from(v.flyer.ai.channel));
    s.gun.weapons.get(channel).or(s.gun.weapons.first())
}

pub(super) fn friend_on_nose(sim: &Sim, me: UnitHandle) -> bool {
    match (sim.seat_look(me), sim.unit(me)) {
        (Some(s), Some(u)) => human_friend_on_nose(sim, u.team, s.muzzle, s.rot * glam::Vec3::Z),
        _ => false,
    }
}

fn flyer_pilot(sim: &Sim, me: UnitHandle, s: &crate::sim::SeatLook) -> bool {
    s.gun.pilot
        && sim
            .unit(me)
            .and_then(|u| u.mount)
            .and_then(|m| sim.vehicle(m.vehicle))
            .and_then(|v| {
                sim.flyer_params
                    .get(v.class as usize)
                    .and_then(Option::as_ref)
                    .map(|p| v.kind == VehicleKind::Flyer && p.bf2)
            })
            .unwrap_or(false)
}

fn led_flyer(sim: &Sim, eye: glam::Vec3, e: &crate::unit::Unit, speed: f32) -> Option<glam::Vec3> {
    let v = sim
        .vehicle(e.mount?.vehicle)
        .filter(|v| v.kind == VehicleKind::Flyer)?;
    let centre = sim.vehicle_blast_sphere(v).0;
    Some(lead_point(centre - eye, v.vel, speed).map_or(centre, |rel| eye + rel))
}

pub fn flyer_on_target(nose: glam::Vec3, to: glam::Vec3) -> bool {
    let d2 = to.length_squared();
    if nose.dot(to.normalize_or_zero()) <= fmath::sin_cos(FLYER_AIM_CONE).1 {
        return false;
    }
    d2 < FLYER_NEAR * FLYER_NEAR || to.cross(nose).length_squared() < FLYER_MISS * FLYER_MISS
}

/// PS2 `FUN_002bb900` (lines 230103–230200): vetoes firing during free burst
/// when a friendly human player is within 50 m on the nose (inside the target's
/// bounding sphere). Friendly AI craft are not checked by the PS2.
fn human_friend_on_nose(sim: &Sim, team: u8, from: glam::Vec3, nose: glam::Vec3) -> bool {
    sim.players.iter().flatten().any(|&h| {
        let Some(o) = sim
            .unit(h)
            .filter(|o| o.alive && !sim.hostile(team, o.team))
        else {
            return false;
        };
        let (at, r) = match o.mount.and_then(|m| sim.vehicle(m.vehicle)) {
            Some(v) => sim.vehicle_blast_sphere(v),
            None => (o.capsule().center(), HUMAN_SPHERE),
        };
        let off = at - from;
        off.length_squared() < HUMAN_HOLD * HUMAN_HOLD
            && off.dot(nose) > 0.0
            && off.cross(nose).length_squared() < r * r
    })
}

/// The heat of weapon `k` of `u`'s seat gun.
fn seat_heat(sim: &Sim, u: &crate::unit::Unit, k: usize) -> Option<f32> {
    let m = u.mount?;
    let g = sim
        .vehicle(m.vehicle)?
        .guns
        .get(usize::from(m.seat))?
        .as_ref()?;
    Some(g.weapons.get(k)?.heat)
}

/// The sticks that turn a [`gun::Turn`] look toward `want` (the rest when
/// `None`) and stop there.
fn turn_stick(t: &gun::Turn, look: (f32, f32), want: Option<(f32, f32)>, pad: &mut PadState) {
    let want = want.unwrap_or(t.rest());
    let want = t.target(want.0, want.1);
    let dt = crate::TICK_DT;
    let axis = |cur: f32, w: f32, l: [f32; 2], wraps: bool, speed: f32, filter: f32| {
        let gap = if wraps {
            gun::wrap(w - cur)
        } else {
            w.clamp(l[0], l[1]) - cur
        };
        let brake = match t.slew {
            gun::Slew::Exp => gap.abs() * filter,
            gun::Slew::Linear => (2.0 * filter * gap.abs()).sqrt(),
        };
        let rate = brake.fmin(gap.abs() / dt).copysign(gap);
        if speed > 0.0 {
            (rate / speed).clamp(-1.0, 1.0)
        } else {
            0.0
        }
    };
    let y = axis(look.0, want.0, t.yaw, t.yaw_wrap, t.yaw_speed, t.yaw_filter);
    let p = axis(
        look.1,
        want.1,
        t.pitch,
        t.pitch_wrap,
        t.pitch_speed,
        t.pitch_filter,
    );
    pad.rx = PadState::quantize(-y);
    pad.ry = PadState::quantize(p);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::gun::{wrap, Slew, Turn};

    fn off_nose(degrees: f32, distance: f32) -> glam::Vec3 {
        let (sin, cos) = fmath::sin_cos(degrees.to_radians());
        glam::Vec3::new(sin * distance, 0.0, cos * distance)
    }

    #[test]
    fn a_flyer_pilot_fires_inside_the_cone_when_near_or_a_short_miss() {
        let nose = glam::Vec3::Z;
        assert!(flyer_on_target(nose, off_nose(0.0, 900.0)));
        assert!(flyer_on_target(nose, off_nose(20.0, 40.0)));
        assert!(flyer_on_target(nose, off_nose(20.0, 500.0)));
        assert!(!flyer_on_target(nose, off_nose(20.0, 1000.0)));
        assert!(!flyer_on_target(nose, off_nose(25.0, 40.0)));
    }

    #[test]
    fn a_human_friend_on_the_nose_holds_the_fire_and_a_human_foe_does_not() {
        let mut s = Sim::empty(1);
        let at = glam::Vec3::new(0.0, 1.0, 0.0);
        let h = s
            .spawn(&crate::unit::UnitSpec::player(0, at))
            .expect("a player");
        let c = s.unit(h).expect("alive").capsule().center();
        let nose = glam::Vec3::Z;
        let back = |d: f32| c - nose * d;
        assert!(human_friend_on_nose(&s, 0, back(30.0), nose));
        assert!(!human_friend_on_nose(&s, 1, back(30.0), nose));
        assert!(!human_friend_on_nose(&s, 0, back(60.0), nose));
        assert!(!human_friend_on_nose(&s, 0, back(-30.0), nose));
        assert!(!human_friend_on_nose(
            &s,
            0,
            back(30.0) + glam::Vec3::X * 2.0,
            nose
        ));
    }

    #[test]
    fn a_rear_gunner_tracks_across_the_signed_yaw_seam_inside_its_arc() {
        let t = Turn::from_class(
            Some([120.0, 240.0]),
            None,
            (1.0, 1.0),
            (3.75, 3.75),
            Slew::Linear,
        );
        for degrees in [-170.0f32, 170.0] {
            let want = (degrees.to_radians(), 0.0);
            let (mut look, mut rate) = (t.rest(), (0.0, 0.0));
            for _ in 0..120 {
                let mut pad = PadState::default();
                turn_stick(&t, look, Some(want), &mut pad);
                (look, rate) = t.step(
                    look,
                    rate,
                    (PadState::axis(pad.rx), PadState::axis(pad.ry)),
                    crate::TICK_DT,
                );
                assert!((t.yaw[0]..=t.yaw[1]).contains(&look.0));
            }
            assert!(wrap(look.0 - want.0).abs() < 0.005, "{look:?} {want:?}");
        }
    }

    const DEG: f32 = std::f32::consts::PI / 180.0;

    /// Card VTURL: on a full-circle turret (BF2's dish, BF1's gun turret)
    /// the bot's stick turns the look the short way across the seam, and
    /// settles on its aim within a degree without swinging past it by more
    /// than two.
    #[test]
    fn a_bots_stick_turns_a_full_circle_turret_the_short_way_and_stops() {
        for (slew, speed) in [(Slew::Linear, 1.0), (Slew::Exp, 0.85)] {
            let t = Turn::from_class(
                Some([-180.0, 180.0]),
                Some([-10.0, 35.0]),
                (speed, speed),
                (10.0, 10.0),
                slew,
            );
            let want = (170.0 * DEG, -20.0 * DEG);
            let (mut look, mut rate) = ((-170.0 * DEG, 0.0), (0.0, 0.0));
            let mut past = 0.0f32;
            for _ in 0..60 {
                let mut pad = PadState::default();
                turn_stick(&t, look, Some(want), &mut pad);
                let stick = (PadState::axis(pad.rx), PadState::axis(pad.ry));
                (look, rate) = t.step(look, rate, stick, crate::TICK_DT);
                // The short way is DOWN through -180: never up past -170.
                assert!(wrap(look.0 + 170.0 * DEG) <= 1e-4, "{slew:?}: {look:?}");
                past = past.max(-wrap(look.0 - want.0));
            }
            assert!(wrap(look.0 - want.0).abs() < DEG, "{slew:?}: {look:?}");
            assert!((look.1 - want.1).abs() < DEG, "{slew:?}: {look:?}");
            assert!(past < 2.0 * DEG, "{slew:?}: swung {} deg past", past / DEG);
        }
    }
}
