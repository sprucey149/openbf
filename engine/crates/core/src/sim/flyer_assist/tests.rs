use super::*;
use crate::sim::{buttons, Event, PadState};
use crate::unit::UnitSpec;
use crate::vehicle::flyer::{FlightPhase, FlyerParams};
use crate::vehicle::gun::{Aimer, GunSetup, GunWeapon};
use crate::vehicle::{SeatKind, SeatSetup, VehicleKind, VehicleSpec};
use crate::weapon::HealthType;

fn fighter(s: &mut Sim, team: u8, pos: Vec3) -> VehicleHandle {
    let v = s.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Flyer,
        class: 0,
        home_team: Some(team),
        neutral_when_empty: false,
        spawn_pad: None,
        pos,
        yaw: 0.0,
        max_health: 100.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Pilot],
    });
    s.vehicles[v.index as usize].team = Some(team);
    s.vehicles[v.index as usize].flyer.phase = FlightPhase::Flying;
    v
}

/// A pilot of team 0 at the origin and an enemy fighter `off` degrees off the
/// nose, 300 m out, crossing at 60 m/s.
fn duel(off: f32) -> (Sim, UnitHandle, VehicleHandle, Vec3, Vec3) {
    let mut s = Sim::empty(1);
    s.flyer_params = vec![Some(FlyerParams::default())];
    let w = &mut s.weapon_classes[0];
    w.ordnance.velocity = 600.0;
    w.ordnance.life_span = 2.0;
    w.ordnance.gravity = 0.0;
    s.seat_setup = vec![Some(SeatSetup {
        radius: 5.0,
        body_active: vec![],
        boardable: vec![true],
        exit_drop: 10.0,
        ai_size: 1,
        guns: vec![Some(GunSetup {
            weapons: vec![GunWeapon {
                class: 0,
                infinite: true,
                reserve_clips: 0,
                fire_points: Vec::new(),
                fire_limits: Vec::new(),
                fire_pivots: Vec::new(),
            }],
            fire_point: Vec3::ZERO,
            pivot: Vec3::ZERO,
            eye: Vec3::ZERO,
            aimer: Aimer::default(),
            pilot: true,
            turn: None,
            framed: false,
            aimer_bind: Quat::IDENTITY,
            weapon_aimer: None,
            follows_owner: false,
            gunner: None,
        })],
    })];
    let own = fighter(&mut s, 0, Vec3::ZERO);
    let p = s.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
    assert!(s.seat_unit(p, own, 0));
    let nose = s.vehicles[own.index as usize].rot * crate::vehicle::gun::dir(0.0, 0.0);
    let vel = nose.cross(Vec3::Y).normalize() * 60.0;
    let lead = Quat::from_rotation_y(off.to_radians()) * nose;
    // Placed so its lead point is on `lead`: back along its path by the
    // bolt's 0.5 s flight.
    let foe = fighter(&mut s, 1, lead * 300.0 - vel * 0.5);
    s.vehicles[foe.index as usize].vel = vel;
    (s, p, own, nose, lead)
}

fn aim(s: &Sim, h: UnitHandle, own: VehicleHandle, nose: Vec3) -> Option<Vec3> {
    s.flyer_shot_assist(own, h, &s.weapon_classes[0], (Vec3::ZERO, nose))
}

#[test]
fn a_near_miss_is_bent_onto_the_lead_point_and_a_wide_one_is_not() {
    let (s, h, own, nose, lead) = duel(1.0);
    let d = aim(&s, h, own, nose).expect("one degree off is helped");
    assert!(d.dot(lead) > 0.999_999, "{d:?} {lead:?}");
    let (s, h, own, nose, _) = duel(3.0);
    assert_eq!(aim(&s, h, own, nose), None, "three degrees off is a miss");
}

#[test]
fn the_setting_the_team_and_the_round_decide_it() {
    let (mut s, h, own, nose, _) = duel(1.0);
    s.assist_intensity = 0.0;
    assert_eq!(aim(&s, h, own, nose), None, "intensity 0");
    s.assist_intensity = 1.0;
    s.assist_armed = false;
    assert_eq!(aim(&s, h, own, nose), None, "off");
    s.assist_armed = true;
    s.weapon_classes[0].ordnance.gravity = 1.0;
    assert_eq!(aim(&s, h, own, nose), None, "a bomb");
    s.weapon_classes[0].ordnance.gravity = 0.0;
    assert!(aim(&s, h, own, nose).is_some());
    for v in &mut s.vehicles {
        v.team = Some(0);
    }
    assert_eq!(aim(&s, h, own, nose), None, "a friend");
}

#[test]
fn the_turn_lands_on_its_mark() {
    let (from, to) = (Vec3::Z, Vec3::new(0.02, -0.01, 1.0).normalize());
    assert!((turn_onto(from, to) * from - to).length() < 1e-6);
}

/// Through the step: only the mouse's shot is bent.
#[test]
fn a_controllers_shot_keeps_the_nose() {
    let shot = |mouse: u32| {
        let (mut s, _, _, _, _) = duel(1.0);
        let pad = PadState {
            buttons: buttons::FIRE | mouse,
            ..Default::default()
        };
        for _ in 0..10 {
            s.step(&[pad]);
            if s.events.iter().any(|e| matches!(e, Event::Shot { .. })) {
                let b = s.bolts.first().expect("a bolt");
                return b.vel.normalize();
            }
        }
        panic!("no shot");
    };
    let (straight, bent) = (shot(0), shot(buttons::MOUSE_AIM));
    let off = straight.dot(bent).clamp(-1.0, 1.0).acos().to_degrees();
    assert!((0.3..=FLYER_ASSIST_DEG + 0.1).contains(&off), "{off}");
}
