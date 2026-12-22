//! Seat guns (card VTUR, `analysis/re-vehicles.md` §5, §9 [O]; the model is
//! `crate::vehicle::gun`): a rider's look, the camera ray, the aimer and
//! the seat's weapons fired through the soldier's weapon code
//! (`WeaponState::update`, `Bolt::spawn`), and the seat switch.
//!
//! - **The gun** (§9): the look moves with the right stick; a 512 m ray
//!   from the eye along the look finds the aim point; the aimer turns
//!   toward it at its rates, inside its limits; the bolt leaves the fire
//!   point along the aimer. A building turret's look and aimer follow the
//!   PS2's MountedTurret law (card VTURL, `gun::Turn`, `Aimer::chase`).
//!
//! A bot rider aims and fires through the same pad (card VTAI): its think
//! (`ai::gunner`) moves the look stick toward its perceived target and
//! presses FIRE, and the shot is held to the on-foot fairness rule here,
//! where it is made. A vehicle's gun states are made when anyone first
//! rides one of its armed seats.

mod seat_switch;
mod sight;

use super::input::{buttons, PadState};
use super::state::{Event, Sim};
use crate::collision::{HullFilter, Layers};
use crate::fmath::FloatExt;
use crate::projectile::{Bolt, Shooter};
use crate::unit::{Controller, UnitHandle};
use crate::vehicle::gun::{self, GunSetup, GunState, AIM_RAY};
use crate::vehicle::VehicleHandle;
use crate::vehicle::{SeatKind, VehicleKind};
use crate::weapon::{shot_direction, FireInput, WeaponState};
use crate::TICK_DT;
use glam::{Quat, Vec3};

/// Where a rider's seat gun looks and points now (card VTAI): read by a bot's
/// perception and aim. Before the vehicle is armed the look and the aim are
/// the aimer's rest.
#[derive(Clone, Debug)]
pub struct SeatLook {
    pub gun: GunSetup,
    /// The camera's (yaw, pitch), model frame.
    pub look: (f32, f32),
    /// The aimer's (yaw, pitch), model frame.
    pub aim: (f32, f32),
    /// The vehicle's rotation.
    pub rot: Quat,
    /// The eye the camera ray leaves, world ([`GunSetup::ray_eye`]).
    pub eye: Vec3,
    /// A building turret's zoomed eye, world (card VTURZ, re-turret-draw 4
    /// [O]): `EyePointOffset` on the AIM frame (the look's yaw AND pitch,
    /// [`gun::frame`]) from the pivot - where the PS2's zoomed camera
    /// stands; [`SeatLook::eye`] while the seat is zoomed.
    pub scope_eye: Vec3,
    /// The look's direction, world.
    pub view: Vec3,
    /// Where the seat's next shot leaves (its first weapon's fire ring), world.
    pub muzzle: Vec3,
    /// The barrel's direction, world.
    pub barrel: Vec3,
}

/// [ours] A seat gun's fire lag (`Sim::drive_seat_gun`): its look before
/// the tick's turn, the look drawn (None: the tick's own) and the share of
/// the turn drawn (`PadState::fire_share`).
pub(super) type SeatLag = ((f32, f32), Option<(f32, f32)>, f32);

impl Sim {
    /// `u`'s seat gun as it stands, or `None` for a seat with no gun.
    pub fn seat_look(&self, u: UnitHandle) -> Option<SeatLook> {
        let m = self.unit(u)?.mount?;
        let gun = self.seat_gun_setup(u)?;
        let v = self.vehicle(m.vehicle)?;
        let (look, _, aim) = gun.rest();
        let st = v.guns.get(usize::from(m.seat)).and_then(Option::as_ref);
        let (look, aim, zoomed) =
            st.map_or((look, aim, false), |g| (g.look, g.aim, g.zoom.is_some()));
        let next = gun.next_point(
            0,
            st.and_then(|g| g.weapons.first()).map_or(0, |w| w.turns()),
        );
        let fixed = gun.pilot && v.kind == VehicleKind::Flyer;
        let (pos, rot) = (v.pos, v.rot);
        let view = (rot * gun::dir(look.0, look.1)).normalize();
        let eye = pos + rot * gun.ray_eye(look, zoomed);
        let eye = self.chase_ray_origin(m, &gun, Some(u.index as usize), look, zoomed, (eye, view));
        let scope_eye = pos + rot * gun.scope_eye(look);
        Some(SeatLook {
            look,
            aim,
            rot,
            eye,
            scope_eye,
            view,
            muzzle: pos + rot * gun.shot_point(0, next, aim, fixed),
            barrel: (rot * gun::dir(aim.0, aim.1)).normalize(),
            gun,
        })
    }

    /// A building turret's zoom (card VTURZ, `analysis/re-turret-draw.md` 4
    /// [O]): a human gunner's press of ZOOM steps the turret's zoom flag
    /// through the first weapon's toggle (B1:137361-137368, B2:189166-189183:
    /// the weapon has `ZoomMax` > 1; the soldier's toggle B1 `FUN_00283c80`,
    /// `WeaponClass::zoom_press`): on at `ZoomMin`, then on to `ZoomMax` when
    /// the two differ and `ZoomRate` is 0, else off. BF2's turret also runs
    /// the continuous zoom when `ZoomRate` != 0 (B2 `FUN_003258f8` called at
    /// 189182 with T+0x7c, the controllable's (T+0x10) +0x6c: the throttle
    /// slot, re-hover 5) - zoom += `throttle` x zoom x `ZoomRate` x dt inside
    /// [`ZoomMin`, `ZoomMax`]; BF1's turret calls only the toggle (its three
    /// callers of `FUN_00283c18` are the soldier and two vehicle updates). A
    /// seat whose weapon cannot zoom holds none. The port's seat fires its
    /// first weapon on FIRE and has no weapon switch, so the PS2's switch
    /// cancel is the seat switch's pilot change (`Sim::unseat_unit`). Only
    /// a building turret (a [`gun::Turn`]) zooms: a vehicle's turret seat is
    /// not read. OURS: the look's turn is divided by the zoom's divisor as
    /// a soldier's is ([`Sim::seat_turn`]).
    pub(super) fn tick_seat_zoom(&mut self, i: usize, press: bool, throttle: f32) {
        if !matches!(self.units[i].controller, Controller::Player { .. }) {
            return;
        }
        let h = self.handle(i);
        let (Some(m), Some(g)) = (self.units[i].mount, self.seat_gun_setup(h)) else {
            return;
        };
        let bf2 = self.ground_rules == crate::soldier::GroundRules::Bf2;
        let wc = g
            .weapons
            .first()
            .map(|w| &self.weapon_classes[w.class])
            .filter(|wc| g.turn.is_some() && wc.zooms());
        let Some(Some(st)) = self.vehicles[m.vehicle.index as usize]
            .guns
            .get_mut(usize::from(m.seat))
        else {
            return;
        };
        let Some(wc) = wc else {
            st.zoom = None;
            return;
        };
        if press {
            let step = st.zoom.map(|z| u8::from(z != wc.zoom_min));
            st.zoom = wc.zoom_press(step).map(|s| wc.zoom_at(s).0);
        }
        if let Some(z) = st.zoom.as_mut().filter(|_| bf2 && wc.zoom_rate != 0.0) {
            *z = (*z + throttle * *z * wc.zoom_rate * TICK_DT).clamp(wc.zoom_min, wc.zoom_max);
        }
    }

    /// `u`'s seat zoom as the camera takes it (card VTURZ): the turret's
    /// zoom value; `step` 0 at `ZoomMin`, else 1, and the divisor that
    /// step's (the seat's turn reads it, [`Sim::seat_turn`]); `scope` is set (the view is
    /// the eye point's, along the look).
    pub fn seat_zoom(&self, u: UnitHandle) -> Option<crate::unit::Zoom> {
        let m = self.unit(u)?.mount?;
        let value = self
            .vehicle(m.vehicle)?
            .guns
            .get(usize::from(m.seat))?
            .as_ref()?
            .zoom?;
        let g = self.seat_gun_setup(u)?;
        let wc = &self.weapon_classes[g.weapons.first()?.class];
        let step = u8::from(value != wc.zoom_min);
        Some(crate::unit::Zoom {
            step,
            value,
            divisor: wc.zoom_at(step).1,
            scope: true,
        })
    }

    /// A building turret's turn law as seat `g`'s gunner turns it this
    /// tick. OURS (issue #164; card VTURZ left it PROVISIONAL, not read on
    /// the PS2): zoomed, a human gunner's turn and pitch rates are divided
    /// by the first weapon's zoom turn divisor at the zoom's step, as a
    /// zoomed soldier's are (`re-zoom.md` §6), so a 15x scope does not swing
    /// at the unzoomed rate. A bot's turret is never zoomed, and `ai` keeps
    /// it on the class's rates. measure: the original's zoomed turret turn
    /// rate (BF1 `com_bldg_gunturret`, ZoomMax 15) in PCSX2.
    pub(super) fn seat_turn(&self, g: &GunSetup, zoom: Option<f32>, ai: bool) -> Option<gun::Turn> {
        let mut t = g.turn?;
        let wc = g.weapons.first().map(|w| &self.weapon_classes[w.class]);
        if let (Some(z), Some(wc), false) = (zoom, wc, ai) {
            let div = wc.zoom_at(u8::from(z != wc.zoom_min)).1;
            if div > 0.0 {
                t.yaw_speed /= div;
                t.pitch_speed /= div;
            }
        }
        Some(t)
    }

    /// The gun setup of `u`'s seat, if it has one.
    pub(super) fn seat_gun_setup(&self, u: UnitHandle) -> Option<GunSetup> {
        let m = self.unit(u)?.mount?;
        let v = self.vehicle(m.vehicle)?;
        let setup = self.seat_setup.get(v.class as usize)?.as_ref()?;
        setup.guns.get(usize::from(m.seat))?.clone()
    }

    /// Primary weapon class index for the seat `u` currently occupies, if any.
    pub fn seat_primary_weapon(&self, u: UnitHandle) -> Option<usize> {
        self.seat_gun_setup(u)?.weapons.first().map(|w| w.class)
    }

    /// Make every seat's gun state of vehicle `vi` from its class's setup
    /// (each gun at rest, each weapon full), once.
    pub fn arm(&mut self, vi: usize) {
        if !self.vehicles[vi].guns.is_empty() {
            return;
        }
        let class = self.vehicles[vi].class as usize;
        let Some(setup) = self.seat_setup.get(class).and_then(|s| s.as_ref()) else {
            return;
        };
        let n = self.vehicles[vi].seats.len();
        let guns = (0..n)
            .map(|s| {
                let g = setup.guns.get(s)?.as_ref()?;
                let (look, rel, aim) = g.rest();
                Some(GunState {
                    target: None,
                    look,
                    aim,
                    rate: (0.0, 0.0),
                    rel,
                    weapons: g
                        .weapons
                        .iter()
                        .map(|w| {
                            let class = &self.weapon_classes[w.class];
                            if w.infinite {
                                WeaponState::with_clips(class, true, 0)
                            } else {
                                WeaponState::new(class, true, w.reserve_clips)
                            }
                        })
                        .collect(),
                    zoom: None,
                })
            })
            .collect::<Vec<_>>();
        if guns.iter().any(Option::is_some) {
            self.vehicles[vi].guns = guns;
        }
    }

    /// Where a seat's aim ray starts: `eye`, except for a player driving a
    /// hover or a walker in the chase view, whose ray starts at the chase
    /// camera carried to the eye's depth along the aim
    /// (`ChaseSection::ray_origin`, B2:132343-132461; the walker's body task
    /// B2 FUN_00261208 builds the same ray on its own frame,
    /// `ChaseSection::walker_ray_origin`). The PS2 takes the eye itself when
    /// E+0x3e0 is set or the view is first person (B2:132343-132373,
    /// 132462-132472); the port takes it zoomed (which of the two a zoom
    /// sets is not traced). A bot's driven hover keeps the eye too: which
    /// drivers have the E+0x2a0 the branch tests (B2:132335-132342) is not
    /// traced. A player gunner's ray starts the same way at his turret's
    /// camera (`ChaseSection::gunner_ray_origin`) where the drawn camera
    /// hangs on the gun's aim frame: a building turret's or a walker's,
    /// flyer's or hover's gunner seat.
    pub(super) fn chase_ray_origin(
        &self,
        m: crate::vehicle::Mount,
        g: &GunSetup,
        driver: Option<usize>,
        look: (f32, f32),
        zoomed: bool,
        (eye, dir): (Vec3, Vec3),
    ) -> Vec3 {
        let player =
            driver.is_some_and(|i| matches!(self.units[i].controller, Controller::Player { .. }));
        if zoomed || !player {
            return eye;
        }
        let Some(v) = self.vehicle(m.vehicle) else {
            return eye;
        };
        let class = v.class as usize;
        if v.kind == VehicleKind::Turret || m.seat != 0 {
            let framed = matches!(
                v.kind,
                VehicleKind::Turret | VehicleKind::Walker | VehicleKind::Flyer | VehicleKind::Hover
            );
            let section = self
                .seat_chase
                .get(class)
                .and_then(|r| r.get(usize::from(m.seat)))
                .copied()
                .flatten();
            return match section.filter(|_| framed) {
                Some(c) => {
                    let at = if g.framed {
                        g.pivot
                    } else {
                        c.mount.unwrap_or(Vec3::ZERO)
                    };
                    c.gunner_ray_origin(v, at, look, eye, dir)
                }
                None => eye,
            };
        }
        if !g.pilot {
            return eye;
        }
        match v.kind {
            VehicleKind::Flyer => match self
                .seat_chase
                .get(class)
                .and_then(|r| r.first())
                .copied()
                .flatten()
            {
                Some(c) => {
                    let cam = c.camera_on(v.pos, crate::vehicle::flyer::untilted(v), (0.0, 0.0));
                    cam + dir * (eye - cam).dot(dir)
                }
                None => eye,
            },
            VehicleKind::Hover => match self.hover_chase.get(class).copied().flatten() {
                Some(c) => c.ray_origin(v, look.1, eye, dir),
                None => eye,
            },
            VehicleKind::Walker => match self.walker_chase.get(class).copied().flatten() {
                Some(c) => c.walker_ray_origin(v, look, eye, dir),
                None => eye,
            },
            _ => eye,
        }
    }

    /// The first surface or soldier along the camera ray, else its end —
    /// past the seat's own vehicle's hull (card VHULL) and a building
    /// turret's own building (card TURR).
    pub(super) fn aim_point(
        &self,
        eye: Vec3,
        dir: Vec3,
        riders: &[UnitHandle],
        own: VehicleHandle,
    ) -> Vec3 {
        self.first_along(eye, dir, riders, Some(own))
    }

    /// [`Sim::aim_point`] for a shooter with or without a vehicle of its own.
    pub(super) fn first_along(
        &self,
        eye: Vec3,
        dir: Vec3,
        riders: &[UnitHandle],
        own: Option<VehicleHandle>,
    ) -> Vec3 {
        let mut t = AIM_RAY;
        if let Some(h) = self.terrain_ray(eye, dir, t, 0.5) {
            t = t.fmin(h);
        }
        // A building turret's ray passes its own building (the PS2's
        // excludes the owner entity, `ray_past`).
        let building = own.and_then(|h| self.vehicle(h)).and_then(|v| v.instance);
        if let Some(h) = self.collision.ray_past(
            eye,
            dir,
            t,
            Layers::ORDNANCE,
            HullFilter::except(own),
            [building, None],
        ) {
            t = t.fmin(h.t);
        }
        for (h, u) in self.alive_units() {
            if riders.contains(&h) {
                continue;
            }
            if let Some(hit) = u.capsule().ray_hit(eye, dir, t) {
                t = t.fmin(hit);
            }
        }
        eye + dir * t
    }

    /// [`Sim::seat_gun_with`] with no fire lag (the tests' step 4).
    #[cfg(test)]
    pub(super) fn seat_gun(
        &mut self,
        i: usize,
        p: &PadState,
        rows: &[crate::skill::Difficulty; 4],
    ) {
        self.seat_gun_with(i, p, rows, None);
    }

    /// Step 4, for a rider: move its seat's look and aimer and fire the
    /// seat's weapons (FIRE the first, SECONDARY_FIRE the second). A bot's
    /// pad is its think's (`ai::gunner`).
    /// `rows` are the teams' tiers ([`Sim::skill_rows`]), read once per pass;
    /// `lag` a human's fire lag ([`SeatLag`]).
    pub(super) fn seat_gun_with(
        &mut self,
        i: usize,
        p: &PadState,
        rows: &[crate::skill::Difficulty; 4],
        lag: Option<SeatLag>,
    ) {
        let ai = match self.units[i].controller {
            Controller::Player { .. } => false,
            Controller::Ai => true,
            _ => return,
        };
        let h = self.handle(i);
        let Some(m) = self.units[i].mount else { return };
        let Some(g) = self.seat_gun_setup(h) else {
            return;
        };
        let bot_aim = (ai && g.turn.is_some())
            .then(|| {
                self.units[i]
                    .ai
                    .ride
                    .and_then(|r| r.man)
                    .and_then(|m| m.aim)
            })
            .flatten();
        let bot_aim = bot_aim.or_else(|| {
            let class = g.weapons.first().filter(|_| ai)?.class;
            let tow = self.weapon_classes.get(class)?.ordnance.tow?;
            self.tow_leg_aim(h, &self.seat_look(h)?, tow)
        });
        // On foot's D9 spread multiplier for a bot (step 4).
        let spread = ai.then(|| self.skill_with(&self.units[i], rows).spread_mult);
        self.drive_seat_gun(m, g, p, Some(i), bot_aim, spread, lag);
    }

    /// Shared mounted weapon path: an occupied seat or a self-piloted building.
    /// An autonomous gun has no soldier and credits no fabricated player.
    /// `ai_spread_mult` is a bot driver's skill spread, None for anyone else.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn drive_seat_gun(
        &mut self,
        m: crate::vehicle::Mount,
        g: GunSetup,
        p: &PadState,
        driver: Option<usize>,
        bot_aim: Option<Vec3>,
        ai_spread_mult: Option<f32>,
        lag: Option<SeatLag>,
    ) {
        let h = driver.map_or(
            UnitHandle {
                index: u32::MAX,
                // A distinct non-unit source per building, so simultaneous
                // self guns do not collapse into one fire sound.
                gen: m.vehicle.index,
            },
            |i| self.handle(i),
        );
        let ai = driver.is_some_and(|i| self.units[i].controller == Controller::Ai);
        let vi = m.vehicle.index as usize;
        self.arm(vi);
        let seat = usize::from(m.seat);
        let dt = TICK_DT;
        let (pos, rot) = (self.vehicles[vi].pos, self.vehicles[vi].rot);
        let riders: Vec<UnitHandle> = self.vehicles[vi]
            .seats
            .iter()
            .filter_map(|s| s.occupant)
            .collect();
        // Out of its slot while it is driven, and back at the end.
        let Some(mut st) = self.vehicles[vi].guns.get_mut(seat).and_then(Option::take) else {
            return;
        };

        // The look: a building turret's by its turn law (card VTURL);
        // otherwise the stick at the aimer's rates, inside its limits. A
        // walker's pilot looks along the walker's own aim (card WALK: the
        // controllable's E+0x50c / +0x510, re-walker §3 I7-I15), which its
        // integrator moved this tick; the aimer then follows it.
        let a = g.aimer;
        let walker = g.pilot && self.vehicles[vi].kind == VehicleKind::Walker;
        let flyer = g.pilot && self.vehicles[vi].kind == VehicleKind::Flyer;
        let turn = g.turn.is_some();
        if !turn && walker {
            let w = &self.vehicles[vi].walker;
            st.look = (w.aim_yaw, w.aim_pitch);
        } else if !turn && flyer {
            // The pilot looks along the untilted craft frame, not a second
            // independently accumulated pitch (B1 FUN_001dbbd8, B2 FUN_00209758).
            st.look = (0.0, self.vehicles[vi].flyer.tilt_pitch);
        } else {
            (st.look, st.rate) = self.seat_stick_look(&g, st.look, st.rate, st.zoom, p, ai);
        }
        if p.has_look() && !walker && !flyer && !g.follows_owner {
            st.look = super::look::seat_look(&g, st.look, p.look(), st.zoom);
        }
        if g.follows_owner {
            // After the turn law, as the PS2 swaps the direction in after
            // its angles (B2 `FUN_0026cea0` B2:188899): the walker's aim.
            let w = &self.vehicles[vi].walker;
            st.look = (w.aim_yaw, w.aim_pitch);
        }
        // [ours] A human's lagged fire edge (`step/fire.rs`): the look the
        // window drew when it was made, put back to the tick's own after
        // the shots.
        let own_look = st.look;
        if let Some((from, drawn, k)) = lag {
            let to = drawn.unwrap_or(st.look);
            st.look = (
                from.0 + gun::wrap(to.0 - from.0) * k,
                from.1 + (to.1 - from.1) * k,
            );
        }

        // The camera ray and the aimer (zoomed, from the zoomed eye). A bot
        // in a building turret hands its aimer its own aim point instead
        // (`ai::ManState::aim`, the PS2's AI seat).
        let target = bot_aim.unwrap_or_else(|| {
            let eye = pos + rot * g.ray_eye(st.look, st.zoom.is_some());
            let dir = rot * gun::dir(st.look.0, st.look.1);
            let eye = self.chase_ray_origin(m, &g, driver, st.look, st.zoom.is_some(), (eye, dir));
            self.aim_point(eye, dir, &riders, m.vehicle)
        });
        let pivot = pos + rot * g.pivot;
        let target_model = rot.inverse() * (target - pos);
        st.target = (flyer
            || g.weapons
                .iter()
                .any(|w| g.point_aim(w, 0, target_model).is_some()))
        .then_some(target_model);
        let mut reach = None;
        if g.turn.is_some() {
            // The PS2's aimer, in the turret's aim frame or the model's. It
            // lays the BARREL's line on the aim point, not the pivot's: in
            // BF2 Mygeeto's recoilless turret (barrels 3.4 m over the
            // pivot) the settled aim point is 0.004 m off the line through
            // the two barrels' midpoint along the aimer's direction and 3.5 m
            // off the pivot's (PS2 RAM, 342 rows, card TURR,
            // `lead_tmp/turr/aim/ps2/barrel_line.py`). The port fires from
            // one fire point, so it aims that one's line (half the barrel
            // spacing, 0.36 m there, off the PS2's centre line).
            //
            // The barrel is the one the first weapon's fire ring fires next
            // (re-blaster-damage 3.1): the PS2's aimer that carries it is
            // the one turning, and a shot leaves from it (the Hoth dish
            // fires from its `barrel`, 1.5 m over the seat's fire point).
            //
            // The line is measured from its point nearest the pivot, not
            // from the muzzle (playtest 2026-10-29, BF2 Geonosis: "jumpy and
            // jittery" while walking round a manned cannon). Both name the
            // same line, so the settled aim is the same; but the muzzle
            // swings with the aim, and a muzzle far ahead of the pivot
            // (the cannon's 2.5 m) moved the asked direction against the
            // turn: from 5 m the aimer flipped about 4 deg every tick.
            let next = g.next_point(0, st.weapons.first().map_or(0, |w| w.turns()));
            let off = g.shot_point(0, next, st.aim, false) - g.pivot;
            let d = gun::dir(st.aim.0, st.aim.1);
            let from = pos + rot * (g.pivot + off - d * off.dot(d));
            let w = (rot.inverse() * (target - from)).normalize_or_zero();
            let w = if g.framed {
                let [x, y, z] = gun::frame(st.look);
                Vec3::new(w.dot(x), w.dot(y), w.dot(z))
            } else if g.aimer_bind != Quat::IDENTITY {
                g.aimer_bind.inverse() * w
            } else {
                w
            };
            reach = Some((w, st.rel));
            st.rel = ring_span(&g).unwrap_or(a).chase(st.rel, w, dt);
            st.aim = g.aim_of(st.look, st.rel);
        } else {
            let mut want = gun::angles(rot.inverse() * (target - pivot));
            let hold_yaw = g.pilot && !walker;
            if hold_yaw {
                want.0 = 0.0;
            }
            st.aim = g.weapon_aimer.unwrap_or(a).turn(st.aim, want, dt);
            if hold_yaw {
                st.aim.0 = 0.0;
            }
            st.rel = st.aim;
        }

        // The weapons.
        let origin = pos + rot * g.muzzle(st.aim);
        let fwd = (rot * gun::dir(st.aim.0, st.aim.1)).normalize();
        let bf2_flyer = self.ground_rules == crate::soldier::GroundRules::Bf2
            && self.vehicles[vi].kind == VehicleKind::Flyer;
        let fixed_guns = g.pilot && self.vehicles[vi].kind == VehicleKind::Flyer;
        let lock_ray = bf2_flyer.then(|| {
            (
                pos + rot * g.ray_eye(st.look, st.zoom.is_some()),
                (rot * gun::dir(st.look.0, st.look.1)).normalize_or_zero(),
            )
        });
        let is_player = driver.is_some_and(|i| self.units[i].is_player);
        let team = driver.map_or(self.vehicles[vi].team.unwrap_or(u8::MAX), |i| {
            self.units[i].team
        });
        let (infinite_cheat, no_reload_cheat) =
            driver.map_or((false, false), |i| self.ammo_cheats(i));
        let free_burst = g.pilot && self.vehicles[vi].flyer.ai.fire_held;
        let armed_target = g
            .pilot
            .then_some(self.vehicles[vi].flyer.ai.armed_target)
            .flatten();
        let channel = (ai
            && g.pilot
            && self.vehicles[vi].kind == VehicleKind::Flyer
            && self
                .flyer_params
                .get(self.vehicles[vi].class as usize)
                .and_then(Option::as_ref)
                .is_some_and(|p| p.bf2))
        .then_some(usize::from(self.vehicles[vi].flyer.ai.channel));
        let armed_station = g.pilot && self.vehicles[vi].flyer.ai.armed_station.is_some();
        let perceived = !ai || free_burst || armed_target.is_some() || armed_station || {
            let st = &self.units[driver.unwrap()].ai;
            st.target
                .is_some_and(|t| st.contacts.iter().flatten().any(|c| c.handle == t))
        };
        // Both PS2 flyer updates clear pilot AND mounted-turret triggers
        // outside Flying; BF2 also clears them in a landing region
        // (B1:86443–86482, B2:118975–119007).
        let vehicle = &self.vehicles[vi];
        let flight_blocked = vehicle.kind == VehicleKind::Flyer
            && (vehicle.flyer.phase != crate::vehicle::flyer::FlightPhase::Flying
                || (self
                    .flyer_params
                    .get(vehicle.class as usize)
                    .and_then(Option::as_ref)
                    .is_some_and(|p| p.bf2)
                    && self.flyer_region_coverage(vehicle).0));
        // A bot's launcher candidate: the target its AI handed the gun
        // (B2 `FUN_002bbb98` writes the current weapon's W+0x10c, which
        // `FUN_0033a658` reads for a non-human owner; B1 `FUN_0023d1f8`'s
        // W+0x128), here the threat vehicle it is armed against, else its
        // combat target.
        let bot_candidate = driver.filter(|_| ai).and_then(|i| {
            armed_target
                .map(crate::missile::MissileTarget::Vehicle)
                .or_else(|| {
                    self.units[i]
                        .ai
                        .target
                        .and_then(|f| f.unit())
                        .map(crate::missile::MissileTarget::Unit)
                })
        });
        let mut shots = Vec::new();
        for (k, w) in g.weapons.iter().enumerate() {
            let held = match (channel, k) {
                (Some(c), _) => c == k && p.pressed(buttons::FIRE),
                (None, 0) => p.pressed(buttons::FIRE),
                (None, 1) => p.pressed(buttons::SECONDARY_FIRE),
                _ => false,
            };
            let wc = &self.weapon_classes[w.class];
            let tow_track = ai && held && wc.ordnance.tow.is_some();
            let held = held
                && (!tow_track
                    || wc
                        .ordnance
                        .tow
                        .is_some_and(|class| self.bot_tow_shot(m, team, origin, fwd, class)));
            let ws = &mut st.weapons[k];
            // A seat stands still: the class's standing, unmoving spread.
            ws.set_posture(wc, 0, 0.0, false);
            if let Some(m) = ai_spread_mult {
                ws.spread_mult = m;
            }
            // A bot's launcher dwells as a human's does (`re-ordnance-kinds.md`
            // §5.2): its clock counts while the candidate stays and restarts
            // when it changes (B2 `FUN_0033a950`), and only the current weapon
            // holds a candidate. A salvo under way keeps its lock.
            if ai && wc.lock_time > 0.0 && wc.ordnance.missile.is_some() && ws.salvo_counter < 1 {
                let candidate = bot_candidate.filter(|_| channel.is_none_or(|c| c == k));
                if candidate != ws.lock_target {
                    ws.lock_target = candidate;
                    ws.lock_held = 0.0;
                } else if candidate.is_some() {
                    ws.lock_held += dt;
                }
            }
            let player_guided = is_player && wc.guided.is_some();
            let guided_up = player_guided
                && driver.is_some_and(|i| {
                    let owner = self.handle(i);
                    self.guided.iter().any(|r| r.owner == owner)
                });
            let guided_release = player_guided && ws.remote_press == 2 && held;
            if !held {
                ws.remote_press = 0;
            }
            let input = FireInput {
                held: held && !flight_blocked && !guided_up && !guided_release,
                blocked: flight_blocked,
                infinite_ammo: infinite_cheat,
                no_reload: no_reload_cheat,
                ai_dispersion: None,
            };
            shots.clear();
            let was_reloading = ws.reloading();
            let ring = reach
                .filter(|_| !fixed_guns)
                .and_then(|(want, rel)| ring_reach(&g, w, want, rel, dt, st.target));
            let turn0 = ws.turns();
            ws.update_ring(dt, wc, input, ring, &mut self.lcg, &mut shots);
            let reload_began = !was_reloading && ws.reloading();
            if shots.is_empty() && ws.salvo_counter < 1 && k < super::lock_on::LOCK_CHANNELS {
                if let Some(i) = driver {
                    if let crate::unit::Controller::Player { slot } = self.units[i].controller {
                        if let Some(lock) = self.lock_on.get_mut(slot as usize) {
                            lock.salvo_target[k] = None;
                        }
                    }
                }
            }
            if let Some(i) = driver.filter(|_| reload_began) {
                let unit = self.handle(i);
                self.events.push(Event::Reload {
                    unit,
                    weapon_class: w.class as u32,
                });
            }
            if shots.is_empty() {
                continue;
            }
            if let Some(i) = driver {
                self.units[i].last_shot_tick = self.tick;
            }
            let who = Shooter {
                owner: h,
                team,
                weapon_class: w.class,
                is_player,
            };
            let mut turns = (turn0..).filter(|t| ring.is_none_or(|r| r.opens(*t)));
            for spec in shots.iter() {
                let turn = turns.next().unwrap_or(turn0);
                let sight::BarrelLine {
                    point,
                    origin,
                    frame: (fwd, right, up),
                } = sight::Barrels {
                    gun: &g,
                    pos,
                    rot,
                    look: st.look,
                    rel: st.rel,
                    aim: st.aim,
                    aimed: st.target,
                    target,
                    fixed: fixed_guns,
                }
                .line(k, w, turn);
                // OURS, measure: mouse pilots' hit share against a pad's. A mouse
                // pilot's shot near a lead point goes to it.
                let bend = driver
                    .filter(|_| fixed_guns && p.mouse_aim())
                    .map(|i| self.handle(i))
                    .and_then(|h| {
                        let c = &self.weapon_classes[w.class];
                        self.flyer_shot_assist(m.vehicle, h, c, (origin, fwd))
                    })
                    .map_or(Quat::IDENTITY, |to| super::flyer_assist::turn_onto(fwd, to));
                let (fwd, right, up) = (bend * fwd, bend * right, bend * up);
                let beam_seat = super::beam::SeatBeam {
                    mount: m,
                    weapon: k as u8,
                    point: point.map(|k| k as u8),
                };
                // The round's speed and life at its charge (the Hoth dish
                // turret's charge points, re-weapon-charge §4).
                let blend = self.weapon_classes[w.class].ordnance.charged(spec.charge);
                let (speed, life) = (blend.velocity, blend.life_span);
                let d = shot_direction(
                    &mut self.lcg,
                    fwd,
                    right,
                    up,
                    spec.pitch_spread,
                    spec.yaw_spread,
                    spec.tilt,
                );
                if ai {
                    self.nav_stats.ai_shots += 1;
                    self.nav_stats.seat_shots += 1;
                    // Design decision 2's rule, as on foot: a pressed shot
                    // goes only at a contact this bot's perception holds.
                    if held {
                        debug_assert!(
                            perceived || tow_track,
                            "AI rider {driver:?} fired at an unperceived target at tick {}",
                            self.tick
                        );
                        if !perceived && !tow_track {
                            self.nav_stats.unperceived_shots += 1;
                        }
                    } else {
                        self.nav_stats.carry_shots += 1;
                    }
                }
                if let Some(class) = self.weapon_classes[w.class].ordnance.tow {
                    self.fire_tow(m, who, class, origin, d, speed, life);
                    continue;
                }
                let bolt = Bolt::fire(
                    origin,
                    d,
                    speed,
                    life,
                    who,
                    self.heightfield.as_ref(),
                    self.water_plane(),
                    &self.collision,
                    HullFilter::except(Some(m.vehicle)),
                )
                .shaped(&self.weapon_classes[w.class].ordnance);
                if is_player && self.weapon_classes[w.class].guided.is_some() {
                    if let Some(i) = driver {
                        self.launch_seat_guided(i, w.class, m.vehicle, m.seat, origin, d);
                    }
                    continue;
                }
                let mut bolt = bolt;
                bolt.charge = spec.charge;
                // A seat's missile (card UORD §4): the cannon-class wrist
                // rockets pass their held target at every shot
                // (`re-ordnance-kinds.md` §5), so the vehicle gun's own
                // `ai.target` / crewman's target is its lock, with no dwell.
                // A launcher (`LockTime > 0`) passes its target only with
                // the dwell full (vt+0x34 is its ready byte W+0x17c), for a
                // bot too.
                if let Some(mc) = self.weapon_classes[w.class].ordnance.missile {
                    let ord = self.weapon_classes[w.class].ordnance.clone();
                    let target = self
                        .units
                        .get(h.index as usize)
                        .filter(|u| u.gen == h.gen)
                        .and_then(|u| u.ai.target)
                        .and_then(|f| f.unit())
                        .map(crate::missile::MissileTarget::Unit);
                    let (lock_origin, lock_dir) = lock_ray.unwrap_or((origin, d));
                    let locked = driver
                        .and_then(|i| self.seat_lock_target(i, w.class, lock_origin, lock_dir));
                    let armed = armed_target.map(crate::missile::MissileTarget::Vehicle);
                    let wc = &self.weapon_classes[w.class];
                    let ws = &st.weapons[k];
                    let target = if ai && wc.lock_time > 0.0 {
                        ws.lock_target.filter(|_| ws.locked(wc))
                    } else {
                        locked.or(armed).or(target)
                    };
                    bolt.as_missile(&ord, &mc, target, &mut self.lcg);
                }
                self.note_bolt_shot(&mut bolt, origin, d);
                self.launch_round_from(bolt, false, Some(beam_seat));
                if self.weapon_classes[w.class].secondary.is_some() {
                    let round = st.weapons[k].count_secondary_round();
                    self.fire_secondary(who, w.class, round, origin, d, spec.charge, false);
                }
            }
            // The salvo's end leaves the fire state, which clears the ready
            // byte (B2 `FUN_0033a620`), and the dwell state's entry zeroes
            // the clock (`FUN_0033a840`, both under class +0x305 && +0x304):
            // every shot spends a bot's lock, guided or not.
            let wc = &self.weapon_classes[w.class];
            if ai
                && wc.lock_time > 0.0
                && wc.ordnance.missile.is_some()
                && st.weapons[k].salvo_counter < 1
            {
                st.weapons[k].lock_held = 0.0;
            }
            if st.weapons[k].salvo_counter < 1 && k < super::lock_on::LOCK_CHANNELS {
                if let Some(i) = driver {
                    if let crate::unit::Controller::Player { slot } = self.units[i].controller {
                        if let Some(lock) = self.lock_on.get_mut(slot as usize) {
                            lock.salvo_target[k] = None;
                        }
                    }
                }
            }
        }
        if lag.is_some() {
            st.look = own_look;
            if g.turn.is_some() {
                st.aim = g.aim_of(st.look, st.rel);
            }
        }
        self.vehicles[vi].guns[seat] = Some(st);
    }

    /// The look a seat's stick turns `look` to in one tick: a building
    /// turret's turn law (its rate kept in `rate`), else the stick at the
    /// aimer's rates inside its limits (a pilot's yaw held at 0).
    pub(super) fn seat_stick_look(
        &self,
        g: &GunSetup,
        look: (f32, f32),
        rate: (f32, f32),
        zoom: Option<f32>,
        p: &PadState,
        ai: bool,
    ) -> ((f32, f32), (f32, f32)) {
        let dt = TICK_DT;
        let (rx, ry) = (PadState::axis(p.rx), PadState::axis(p.ry));
        if let Some(t) = self.seat_turn(g, zoom, ai) {
            return t.step(look, rate, (rx, ry), dt);
        }
        let a = g.aimer;
        let yaw = if g.pilot {
            0.0
        } else {
            (look.0 - rx * a.yaw_rate * dt).clamp(a.yaw[0], a.yaw[1])
        };
        let pitch = (look.1 + ry * a.pitch_rate * dt).clamp(a.pitch[0], a.pitch[1]);
        ((yaw, pitch), rate)
    }

    /// [ours] Where `u`'s seat camera ray meets the world now: the point its
    /// gun's aimer lays the shot on, and the drawn reticle's point. Reads
    /// only; `None` on foot and in a seat with no gun.
    pub fn seat_aim_point(&self, u: UnitHandle) -> Option<Vec3> {
        let m = self.unit(u)?.mount?;
        let l = self.seat_look(u)?;
        let riders: Vec<UnitHandle> = self
            .vehicle(m.vehicle)?
            .seats
            .iter()
            .filter_map(|s| s.occupant)
            .collect();
        Some(self.aim_point(l.eye, l.view, &riders, m.vehicle))
    }
}

/// Does `w`'s fire ring hang its barrels on aimers of their own limits (the
/// AT-TE's rear gun: `aimer_Rgun_1` -35..110 deg, `aimer_Rgun_2` -110..35)?
fn ring_differs(w: &gun::GunWeapon) -> bool {
    let l = &w.fire_limits;
    l.len() > 1 && l.iter().any(|x| *x != l[0])
}

/// Which of a turn-law seat's ring barrels reach their aim this tick: each
/// aimer steps from where it rests (the shared aim inside its own limits)
/// toward `want` at the seat's rates, and one whose step leaves its limits
/// on an axis that turns is blocked. The PS2's aimer tick stores B2
/// `FUN_00302a10`'s answer (0 when it clamped the pitch or the yaw, an axis
/// of equal limits never failing; B2:281616-281665) in its byte +0x28
/// (`sb` at 0x3027d4, after the call at 0x3027cc), and the shot loop fires
/// only from an aimer with that byte or class +0x119 set (B2 `FUN_00302d58`,
/// B2:281803-281819), passing the turn either way. The AT-TE's rear gun
/// turned past one barrel's reach fires the other alone (playtest
/// 2026-11-13). `None` where the ring's barrels share their limits.
fn ring_reach(
    g: &GunSetup,
    w: &gun::GunWeapon,
    want: Vec3,
    rel: (f32, f32),
    dt: f32,
    target: Option<Vec3>,
) -> Option<crate::weapon::Ring> {
    if !ring_differs(w) || w.fire_limits.len() != w.fire_points.len() || w.fire_points.len() > 32 {
        return None;
    }
    let free = gun::Aimer {
        yaw: [f32::MIN, f32::MAX],
        pitch: [f32::MIN, f32::MAX],
        ..g.aimer
    };
    let open = w
        .fire_limits
        .iter()
        .enumerate()
        .fold(0u32, |m, (p, [ly, lp])| {
            if let Some((_, open)) = target.and_then(|t| g.point_aim(w, p, t)) {
                return if open { m | 1 << p } else { m };
            }
            let rest = (rel.0.clamp(ly[0], ly[1]), rel.1.clamp(lp[0], lp[1]));
            let (y, pt) = free.chase(rest, want, dt);
            if gun::within(*ly, y) && gun::within(*lp, pt) {
                m | 1 << p
            } else {
                m
            }
        });
    Some(crate::weapon::Ring {
        len: w.fire_points.len() as u8,
        open,
    })
}

/// A turn-law seat's aimer for its one shared aim when the first weapon's
/// barrels hang on aimers of different limits: the seat's rates, the limits
/// spanning every barrel's. The PS2 turns each of a section's aimers on its
/// own toward the turret's aim point inside its own limits
/// (`analysis/re-turret-draw.md` 2.3: B2 `FUN_00302a10` B2:293851-293962,
/// B1 `FUN_0026dd70` B1:192112-192221); the port's one aim per seat, held to
/// the first aimer's limits, held every barrel there, and the AT-TE's rear
/// gun turned 60 deg to its side fired both barrels 25 deg off the reticle
/// (playtest 2026-11-13).
fn ring_span(g: &GunSetup) -> Option<gun::Aimer> {
    let w = g.weapons.first().filter(|w| ring_differs(w))?;
    let mut a = g.aimer;
    let span = |i: usize| {
        w.fire_limits.iter().fold([f32::MAX, f32::MIN], |s, l| {
            [s[0].fmin(l[i][0]), s[1].fmax(l[i][1])]
        })
    };
    (a.yaw, a.pitch) = (span(0), span(1));
    Some(a)
}

/// Barrel `p`'s own aim on a turn-law seat (model frame): the shared aim's
/// angles in the aimer's base frame, `rel`, held inside that barrel's
/// aimer's limits (`GunWeapon::fire_limits`) - `None` where the ring's
/// barrels share their limits and fire along the seat's aim.
pub(super) fn barrel_aim(
    g: &GunSetup,
    w: &gun::GunWeapon,
    p: usize,
    look: (f32, f32),
    rel: (f32, f32),
    target: Option<Vec3>,
) -> Option<(f32, f32)> {
    if let Some((aim, _)) = target.and_then(|t| g.point_aim(w, p, t)) {
        return Some(aim);
    }
    if !ring_differs(w) {
        return None;
    }
    let [ly, lp] = *w.fire_limits.get(p)?;
    Some(g.aim_of(look, (rel.0.clamp(ly[0], ly[1]), rel.1.clamp(lp[0], lp[1]))))
}

/// A shot's frame from one barrel of a weapon's fire ring on a seat without
/// a turn law (a hover pilot's two cannons): the PS2 gives each barrel's
/// aimer its own turn toward the seat's aim point (re-turret-draw 2.3), so
/// the shot leaves along the line from its point to `target`, inside that
/// barrel's aimer chain's limits (`GunWeapon::fire_limits`, else the seat's
/// weapon aimer's); the port's one aim per seat has no per-aimer lag.
pub(super) fn ring_aim(
    g: &GunSetup,
    limits: Option<&[[f32; 2]; 2]>,
    rot: Quat,
    origin: Vec3,
    target: Vec3,
    fwd: Vec3,
) -> (Vec3, Vec3, Vec3) {
    let a = g.weapon_aimer.unwrap_or(g.aimer);
    let [ly, lp] = limits.copied().unwrap_or([a.yaw, a.pitch]);
    let (yaw, pitch) = gun::angles(rot.inverse() * (target - origin));
    let d = (rot * gun::dir(yaw.clamp(ly[0], ly[1]), pitch.clamp(lp[0], lp[1])))
        .try_normalize()
        .unwrap_or(fwd);
    let right = d.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
    (d, right, right.cross(d).normalize())
}

#[cfg(test)]
mod tests;
