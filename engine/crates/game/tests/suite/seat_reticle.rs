//! The maintainer's rule (2026-12-16): a shot always goes exactly where the
//! reticle is drawn - here for a controller gunner in a seat.
//!
//! A seat gun's look was drawn blended between the last two ticks
//! (`render_blend`), behind the tick's own, and a press fired after the
//! next tick's whole turn: up to two ticks of the stick's turn off the drawn
//! reticle. A building turret's seat assist also refilled its pull on the
//! press, so that tick turned further still. Now a gunner's stick look is
//! drawn the frame's share into the next tick's turn (`Sim::look_preview`
//! in a seat) and the press fires there (`PadState::fire_lag` in a seat,
//! the drawn turn of the seat assist).
//!
//! BF1 Rhen Var Harbor from the bake: a building gun turret and the
//! Republic fighter tank's gunner seat, each looking at an enemy trooper
//! 40-60 m off. The real guns with their spread zeroed (the spread is the
//! round's own, not the reticle's). Measured before (no seat preview, no
//! seat fire lag): 5.3 mrad off at the turret, stick 0.2, frame 0; without
//! the seat assist's drawn turn, 0.14 mrad with the assist on.
//!
//! Not covered: a vehicle that moves between ticks. The hover tank bobs
//! (about 3 mm and up to 3 mrad of turn a tick when parked), and the
//! reticle is drawn on its blended pose while the shot leaves from the
//! next tick's: 1.3-1.5 mrad off the drawn reticle. The shot still leaves
//! along the drawn look from the pose it fires at (under 1 microrad), which
//! is what is asserted for it. Skips without the bake.

use super::seat_camera::{map, missions_of};
use core::sim::{buttons, Event, PadState};
use core::unit::{Controller, UnitHandle};
use core::vehicle::{gun, VehicleHandle, VehicleKind};
use glam::Vec3;

const DT: f32 = core::TICK_DT;
const FRAMES: [f32; 4] = [0.0, 0.25, 0.5, 0.75];
/// How far (rad) the look starts short of the chest: inside the turret magnet's
/// cone, far enough that a press's refilled pull turns the look measurably.
const SHORT: f32 = 0.03;

/// The angle between two directions, good to 1e-7 rad.
fn angle(a: Vec3, b: Vec3) -> f32 {
    a.cross(b).length().atan2(a.dot(b))
}

struct Seat {
    walk: game::walk::WalkSim,
    vehicle: VehicleHandle,
    seat: usize,
    enemy: UnitHandle,
    /// The gun look on the enemy's chest.
    on: (f32, f32),
    /// The seat's weapons, ready to fire.
    ready: Vec<core::weapon::WeaponState>,
}

impl Seat {
    fn look(&mut self) -> &mut (f32, f32) {
        let v = &mut self.walk.sim.vehicles[self.vehicle.index as usize];
        &mut v.guns[self.seat].as_mut().expect("armed").look
    }

    /// The gun's weapons as they stood ready at the start.
    fn refill(&mut self) {
        let v = &mut self.walk.sim.vehicles[self.vehicle.index as usize];
        v.guns[self.seat].as_mut().expect("armed").weapons = self.ready.clone();
    }

    fn slot(&self) -> usize {
        let me = self.walk.player;
        self.walk
            .sim
            .players
            .iter()
            .position(|p| *p == Some(me))
            .expect("the player's slot")
    }
}

/// The player seated in seat `seat` of a `class` vehicle (a building turret
/// when `turret`) on BF1 Rhen Var Harbor, its gun looking at an enemy
/// trooper standing in clear view 40-60 m off. `None` without the bake.
fn seat(class: &str, seat: usize, turret: bool) -> Option<Seat> {
    let root = game::assets::baked_root();
    let dir = root.join("bf1_rhn1");
    let mission = missions_of("bf1_rhn1")
        .into_iter()
        .find(|m| m.factions().iter().any(|f| f == "cis"))?;
    let mut m = map(&dir, &mission.factions())?;
    let ci = m
        .build
        .classes
        .iter()
        .position(|c| c == class)
        .unwrap_or_else(|| panic!("no {class} in {:?}", m.build.classes));
    for _ in 0..30 {
        m.walk.step_tick(&[PadState::default()]);
    }
    let mut walk = m.walk;
    // No edge to the battlefield, no endgame.
    walk.sim.boundary = core::boundary::Boundary::default();
    for t in &mut walk.sim.battle.teams {
        t.reinforcements = 200.0;
    }
    let me = walk.player;
    let team = walk.sim.unit(me)?.team;
    let candidates: Vec<VehicleHandle> = walk
        .sim
        .alive_vehicles()
        .filter(|(_, v)| v.class as usize == ci && (v.kind == VehicleKind::Turret) == turret)
        .map(|(h, _)| h)
        .collect();
    let enemy_spec = walk.teams[1].spec(1 - team.min(1), Vec3::ZERO, 0.0, Controller::Idle, 0);
    let enemy = walk.sim.spawn(&enemy_spec)?;
    walk.sim.unit_mut(enemy)?.consts.collision_damage_immune = true;
    for h in candidates {
        if walk.sim.unit(me)?.mount.is_some() {
            walk.sim.unseat_unit(me);
        }
        if !walk.sim.seat_unit(me, h, seat as u8) {
            continue;
        }
        walk.sim.arm(h.index as usize);
        for _ in 0..5 {
            walk.step_tick(&[PadState::default()]);
        }
        let Some(l) = walk.sim.seat_look(me) else {
            continue;
        };
        let inst = walk.sim.vehicle(h)?.instance;
        for k in 0..24 {
            for dist in [40.0, 50.0, 60.0] {
                let a = k as f32 * std::f32::consts::TAU / 24.0;
                let flat = Vec3::new(a.sin(), 0.0, a.cos());
                let mut at = l.eye + flat * dist;
                at.y = walk.sim.spawn_ground(at);
                let chest = at + Vec3::Y * 1.2;
                let to = |d: Vec3| l.rot.inverse() * d;
                let want = gun::angles(to(chest - l.eye));
                let clear = [0.3, 1.2, 1.7].iter().all(|&y| {
                    core::perception::los_seat(
                        &walk.sim,
                        l.eye,
                        at + Vec3::Y * y,
                        core::collision::HullFilter::All,
                        [inst, None],
                    )
                });
                if !clear || (chest.y - l.eye.y).abs() > 8.0 {
                    continue;
                }
                let u = walk.sim.unit_mut(enemy)?;
                (u.soldier.pos, u.soldier.vel) = (at + Vec3::Y * 0.2, Vec3::ZERO);
                let mut s = Seat {
                    walk,
                    vehicle: h,
                    seat,
                    enemy,
                    on: want,
                    ready: Vec::new(),
                };
                // Lay the look on the chest (the eye moves with the look).
                for _ in 0..4 {
                    *s.look() = s.on;
                    let l = s.walk.sim.seat_look(me)?;
                    s.on = gun::angles(l.rot.inverse() * (chest - l.eye));
                }
                *s.look() = s.on;
                for _ in 0..300 {
                    s.walk.step_tick(&[PadState::default()]);
                }
                let v = &s.walk.sim.vehicles[h.index as usize];
                s.ready = v.guns[seat].as_ref()?.weapons.clone();
                if s.walk.sim.unit(enemy).is_some_and(|u| u.alive)
                    && (s.walk.sim.seat_look(me)?.look.0 - s.on.0).abs() < 1e-3
                {
                    return Some(s);
                }
                walk = s.walk;
            }
        }
    }
    panic!("{class}: no seat with a clear view of a spot 40-60 m off");
}

/// What one press gave: the drawn frame's reticle point (where its camera
/// ray meets the world, `Sim::seat_aim_point`), the point of the drawn look
/// from the vehicle's pose at the shot (a hover bobs between ticks), and
/// the shot's origin and direction.
struct Press {
    drawn: Vec3,
    drawn_at_shot: Vec3,
    shot: (Vec3, Vec3),
}

/// One press from a swinging gunner's stick `rx` onto the enemy, in frame
/// `alpha` of the next tick's turn.
fn swing_press(s: &mut Seat, rx: f32, alpha: f32) -> Press {
    let me = s.walk.player;
    s.walk.blend.on = true;
    let pad = |b: u32| PadState {
        buttons: b,
        rx: PadState::quantize(rx),
        ..Default::default()
    };
    // Short of the chest, the aimer settled on it.
    *s.look() = (s.on.0 + rx.signum() * SHORT, s.on.1);
    for _ in 0..35 {
        s.walk.step_tick(&[PadState::default()]);
    }
    s.refill();
    let lag = (alpha * DT - s.walk.accum()).rem_euclid(DT);
    s.walk.advance(lag, &[PadState::default()]);
    s.walk.advance(DT, &[pad(0)]);
    let turret = s.walk.sim.vehicle(s.vehicle).unwrap().kind == VehicleKind::Turret;
    if turret && s.walk.sim.assist_intensity >= 1.0 {
        let slot = s.slot();
        assert!(
            s.walk.sim.magnet[slot].is_some(),
            "the turret's magnet is on the enemy"
        );
    }
    game::render_blend::blend_in_looking(&mut s.walk, &pad(0));
    let drawn = s.walk.sim.seat_aim_point(me).expect("a seat gun");
    let drawn_look = s.walk.sim.seat_look(me).unwrap().look;
    s.walk.blend_out();
    s.walk.blend.stamp(pad(0));
    let p = s.walk.blend.stamp(pad(buttons::FIRE));
    let ticks = s.walk.advance(DT, &[p]);
    s.walk.blend.consumed(ticks);
    let shot = s
        .walk
        .sim
        .events
        .iter()
        .find_map(|e| match e {
            Event::Shot {
                unit, origin, dir, ..
            } if *unit == me => Some((*origin, *dir)),
            _ => None,
        })
        .expect("the shot fired in the press's tick");
    let own = std::mem::replace(s.look(), drawn_look);
    let drawn_at_shot = s.walk.sim.seat_aim_point(me).unwrap();
    *s.look() = own;
    for _ in 0..10 {
        s.walk.step_tick(&[PadState::default()]);
    }
    Press {
        drawn,
        drawn_at_shot,
        shot,
    }
}

/// The press of a gunner's held stick of +-0.2 and +-0.5, in frames 0, 1/4,
/// 1/2 and 3/4 into the next tick's turn, assist on and off: the shot leaves
/// toward the drawn look's point within 0.1 mrad, and (a vehicle that holds
/// still: `still`) toward the drawn reticle's point itself.
fn drawn_reticle_case(class: &str, seat_no: usize, turret: bool, still: bool) -> Option<()> {
    let mut s = seat(class, seat_no, turret)?;
    // The spread is the round's own: zeroed, so the line is the gun's.
    let gun = s.walk.sim.seat_look(s.walk.player)?.gun;
    for w in &gun.weapons {
        let c = &mut s.walk.sim.weapon_classes[w.class];
        (c.pitch_spread, c.yaw_spread, c.spread_per_shot) = (0.0, 0.0, 0.0);
        c.posture_spread = [[0.0; 3]; 3];
    }
    let (mut worst, mut worst_drawn) = ((0.0f32, String::new()), 0.0f32);
    for intensity in [0.0, 1.0] {
        s.walk.sim.assist_intensity = intensity;
        for rx in [0.2, -0.2, 0.5, -0.5] {
            for alpha in FRAMES {
                s.walk.sim.unit_mut(s.enemy).unwrap().health.cur = 1.0e6;
                let p = swing_press(&mut s, rx, alpha);
                let (o, d) = p.shot;
                let what = format!("{class} assist {intensity} rx {rx} frame {alpha}");
                let off = angle(d, p.drawn_at_shot - o);
                let drawn = angle(d, p.drawn - o);
                if off > worst.0 {
                    worst = (off, what.clone());
                }
                worst_drawn = worst_drawn.max(drawn);
                assert!(off < 1e-4, "{what}: {off} rad off the drawn look");
                if still {
                    assert!(drawn < 1e-4, "{what}: {drawn} rad off the drawn reticle");
                }
            }
        }
    }
    eprintln!(
        "{class}: worst {} rad off the drawn look ({}), {worst_drawn} off the drawn reticle",
        worst.0, worst.1
    );
    Some(())
}

#[test]
fn a_gunners_shot_leaves_along_the_drawn_reticle_ray() {
    // (class, seat, building turret, holds still between ticks)
    let cases = [
        ("com_weap_gunturret", 0, true, true),
        ("rep_hover_fightertank", 1, false, false),
    ];
    for (class, seat_no, turret, still) in cases {
        if drawn_reticle_case(class, seat_no, turret, still).is_none() {
            eprintln!("SKIP: bf1_rhn1 is not baked");
            return;
        }
    }
}
