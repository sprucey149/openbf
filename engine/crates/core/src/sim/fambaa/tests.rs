use super::*;
use crate::collision::{HullPart, Layers, Shape};
use crate::sim::{buttons, Event, PadState};
use crate::unit::{Controller, UnitHandle, UnitSpec};
use crate::vehicle::BlastSetup;
use crate::weapon::{DamageDesc, ExplosionClass, Repair, WeaponClass};
use glam::{Mat4, Vec3};

const TEN_MINUTES: u32 = 10 * 60 * crate::TICK_HZ;

fn cutter() -> WeaponClass {
    let mut health = [0.0; 8];
    health[3] = 60.0;
    health[4] = 60.0;
    health[5] = 20.0;
    health[6] = 30.0;
    WeaponClass {
        name: "fusioncutter".into(),
        repair: Some(Repair { health }),
        target_team: 6,
        lock_on_range: 3.0,
        lock_on_angle: 30.0 * crate::weapon::DEG,
        shot_delay: [0.5; 2],
        heat_per_shot: 0.0,
        ..WeaponClass::default()
    }
}

/// The shield fambaa's spawn for `owner`: 10000 health, the class's seat
/// ring as the game layer reads it (one self-piloted TURRET1), which
/// [`Sim::add_fambaa`] drops.
fn spec(owner: Option<u8>) -> VehicleSpec {
    VehicleSpec {
        kind: VehicleKind::Turret,
        class: 0,
        home_team: owner,
        neutral_when_empty: true,
        spawn_pad: Some(0),
        pos: Vec3::ZERO,
        yaw: 0.0,
        max_health: 10_000.0,
        health_type: HealthType::Vehicle,
        seats: vec![crate::vehicle::SeatKind::Gunner(0)],
    }
}

/// Flat ground, one fambaa class (a 4 x 10 x 16 m box hull, no blast unless
/// `blast`), the shield fambaa at the origin owned by team 0.
fn world(blast: Option<ExplosionClass>) -> (Sim, VehicleHandle) {
    let mut s = Sim::empty(11);
    s.heightfield = Some(super::super::tests::flat_ground());
    s.battle = crate::battle::Battle::new([100; 2]);
    s.hover_params = vec![None];
    s.walker_params = vec![None];
    s.seat_setup = vec![None];
    s.blast_setup = vec![Some(BlastSetup {
        explosion: blast,
        sphere_centre: Vec3::new(0.0, 6.0, 0.0),
        sphere_radius: 11.0,
    })];
    s.hull_parts = vec![Some(std::sync::Arc::from(vec![HullPart::new(
        Mat4::from_translation(Vec3::new(0.0, 5.0, 0.0)),
        Shape::Box {
            half: Vec3::new(2.0, 5.0, 8.0),
        },
        Layers::ALL,
    )]))];
    let h = s.add_fambaa(FambaaRole::Shield, spec(Some(0)));
    (s, h)
}

fn engineer(s: &mut Sim, team: u8, pos: Vec3) -> UnitHandle {
    s.weapon_classes.push(cutter());
    let mut u = UnitSpec::player(team, pos);
    u.weapon_class = s.weapon_classes.len() - 1;
    s.spawn(&u).unwrap()
}

/// BuildingScale 0.5, every other scale 1.
fn building_half(damage: f32) -> DamageDesc {
    let mut scales = [1.0; 7];
    scales[HealthType::Building as usize] = 0.5;
    DamageDesc {
        damage,
        scales,
        shield_scale: 1.0,
    }
}

fn press(b: u32) -> PadState {
    PadState {
        buttons: b,
        ..Default::default()
    }
}

#[test]
fn a_fambaa_takes_building_scaled_damage_and_dies_at_zero() {
    let (mut s, h) = world(None);
    let foe = s
        .spawn(&UnitSpec::trooper(1, Vec3::new(0.0, 0.0, 40.0)))
        .unwrap();
    let v = s.vehicle(h).unwrap();
    assert_eq!(
        (v.kind, v.seats.len(), v.team, v.home_team, v.spawn_pad),
        (VehicleKind::Turret, 0, Some(0), Some(0), None)
    );
    assert_eq!(v.health.health_type, HealthType::Building);
    assert!(!s.collision.hull(h).is_empty(), "it stands as a hull");
    assert_eq!(
        s.damage_vehicle(h, &building_half(1000.0), 1.0, Some((foe, 1))),
        500.0
    );
    assert_eq!(s.vehicle(h).unwrap().health.cur, 9500.0);
    s.events.clear();
    s.damage_vehicle(h, &building_half(19_000.0), 1.0, Some((foe, 1)));
    assert!(s.vehicle(h).is_none(), "gone at 0");
    assert!(s.events.iter().any(|e| matches!(e,
        Event::VehicleDestroyed { vehicle, killer: Some(k), .. } if *vehicle == h && *k == foe)));
    assert_eq!(s.fambaa(h).unwrap().died, Some(s.tick));
    assert!(s.collision.hull(h).is_empty(), "its hull goes with it");
}

/// No pad respawns it and no cutter builds it: an engineer firing his cutter
/// where it stood for 10 minutes finds nothing.
#[test]
fn a_dead_fambaa_never_returns() {
    let (mut s, h) = world(None);
    engineer(&mut s, 0, Vec3::new(0.0, 0.0, 9.0));
    s.destroy_vehicle(h, None);
    let died = s.fambaa(h).unwrap().died;
    for _ in 0..TEN_MINUTES {
        s.step(&[press(buttons::FIRE)]);
    }
    assert_eq!(s.alive_vehicles().count(), 0);
    assert_eq!(s.fambaa(h).unwrap().died, died);
    assert!(s.building_turrets.is_empty());
}

/// Neither the player's use button nor a bot's turret offer seats anyone.
#[test]
fn nobody_can_board_a_fambaa() {
    let (mut s, h) = world(None);
    let me = s
        .spawn(&UnitSpec::player(0, Vec3::new(0.0, 0.0, 9.0)))
        .unwrap();
    let mut bot = UnitSpec::trooper(0, Vec3::new(4.0, 0.0, 9.0));
    bot.controller = Controller::Ai;
    let bot = s.spawn(&bot).unwrap();
    assert_eq!(s.enter_seat(me, h), None);
    assert_eq!(s.enter_seat(bot, h), None);
    for _ in 0..300 {
        s.step(&[press(buttons::ACTION)]);
        s.step(&[PadState::default()]);
    }
    assert!(s.units.iter().all(|u| u.mount.is_none()));
    assert!(s
        .units
        .iter()
        .all(|u| u.ai.ride.is_none_or(|r| r.board != Some(h))));
    assert!(s.vehicle(h).unwrap().is_empty());
}

/// A friendly cutter finds a damaged fambaa no target (OURS, decision 5),
/// where the same spawn as an ordinary turret takes its shots.
#[test]
fn a_fambaa_cannot_be_repaired() {
    let (mut s, h) = world(None);
    let me = engineer(&mut s, 0, Vec3::new(0.0, 0.0, 9.0));
    s.vehicle_mut(h).unwrap().health.cur = 5000.0;
    for _ in 0..300 {
        s.step(&[press(buttons::FIRE)]);
    }
    assert_eq!(s.vehicle(h).unwrap().health.cur, 5000.0);
    assert_eq!(s.cutter_target(me.index as usize), None);
    assert!(!s.events.iter().any(|e| matches!(e, Event::Repair { .. })));

    // The control: the same spawn, not a fambaa, is repaired.
    let (mut s, h) = world(None);
    s.remove_vehicle(h);
    s.fambaas.clear();
    let mut plain = spec(Some(0));
    plain.seats.clear();
    plain.neutral_when_empty = false;
    plain.spawn_pad = None;
    plain.health_type = HealthType::Building;
    let t = s.spawn_vehicle(&plain);
    engineer(&mut s, 0, Vec3::new(0.0, 0.0, 9.0));
    s.vehicle_mut(t).unwrap().health.cur = 5000.0;
    for _ in 0..300 {
        s.step(&[press(buttons::FIRE)]);
    }
    assert!(
        s.vehicle(t).unwrap().health.cur > 5000.0,
        "the cutter reaches it"
    );
}

/// Its post falls to the other side, which keeps it 10 minutes: the fambaa
/// keeps its owner and its health.
#[test]
fn a_fambaa_keeps_team_and_health_after_cp1_falls() {
    let (mut s, h) = world(None);
    let cp = s.add_cp(
        super::super::tests::sphere_cp("cp1", Vec3::new(0.0, 0.0, 30.0), 8.0, false),
        Some(0),
    );
    s.spawn(&UnitSpec::player(1, Vec3::new(0.0, 0.0, 30.0)))
        .unwrap();
    let mut fell = None;
    for t in 0..TEN_MINUTES {
        s.step(&[PadState::default()]);
        if fell.is_none() && s.cps[cp].owner == Some(1) {
            fell = Some(t);
        }
    }
    assert!(fell.is_some(), "cp1 fell to team 1");
    assert_eq!(s.cps[cp].owner, Some(1));
    let v = s.vehicle(h).unwrap();
    assert_eq!((v.team, v.home_team), (Some(0), Some(0)));
    assert_eq!(v.health.cur, 10_000.0);
}

/// Empty and alone for 10 minutes: no decay, no team change.
#[test]
fn an_empty_fambaa_takes_no_idle_decay() {
    let (mut s, h) = world(None);
    let before = (s.vehicle(h).unwrap().pos, s.vehicle(h).unwrap().rot);
    for _ in 0..TEN_MINUTES {
        s.step(&[PadState::default()]);
    }
    assert_eq!(
        (s.tick, s.outcome),
        (u64::from(TEN_MINUTES), None),
        "the round ran"
    );
    let v = s.vehicle(h).unwrap();
    assert_eq!((v.pos, v.rot), before);
    assert_eq!((v.team, v.health.cur), (Some(0), 10_000.0));
    assert!(v.is_empty());
}

/// The class's `ExplosionName` as authored: the baked fambaa classes author
/// none (FAMB-1), so a soldier beside it is untouched; a class that authors
/// one detonates it.
#[test]
fn the_fambaa_blast_matches_its_class() {
    for blast in [
        None,
        Some(ExplosionClass {
            damage: 1000.0,
            damage_outer: 10.0,
            ..Default::default()
        }),
    ] {
        let authored = blast.is_some();
        let (mut s, h) = world(blast);
        let near = s
            .spawn(&UnitSpec::trooper(1, Vec3::new(4.0, 0.0, 0.0)))
            .unwrap();
        s.destroy_vehicle(h, None);
        assert!(s.vehicle(h).is_none());
        assert!(s.events.iter().any(|e| matches!(e,
            Event::VehicleExplosion { vehicle, .. } if *vehicle == h)));
        assert_eq!(s.unit(near).is_none(), authored, "authored {authored}");
    }
}

/// Hunt, with tickets: the destroyer's side gains no point, nobody loses a
/// ticket, and no kill is scored.
#[test]
fn a_fambaa_kill_costs_no_ticket_and_no_hunt_points() {
    let (mut s, h) = world(None);
    s.deathmatch = Some(crate::sim::deathmatch::Deathmatch::new(100, [12, 12]));
    let foe = s
        .spawn(&UnitSpec::player(1, Vec3::new(0.0, 0.0, 40.0)))
        .unwrap();
    let tickets = [s.battle.teams[0].tickets(), s.battle.teams[1].tickets()];
    s.damage_vehicle(h, &building_half(1.0e6), 1.0, Some((foe, 1)));
    assert!(s.vehicle(h).is_none());
    assert!(!s.events.iter().any(|e| matches!(e, Event::Kill { .. })));
    s.step(&[PadState::default()]);
    assert_eq!(
        [s.battle.teams[0].tickets(), s.battle.teams[1].tickets()],
        tickets
    );
    assert_eq!(s.deathmatch.as_ref().unwrap().points, [0, 0]);
}

/// The list costs the hash nothing without a fambaa, and its death is hashed.
#[test]
fn the_fambaas_are_hashed_only_when_present() {
    let mut s = Sim::empty(11);
    let empty = s.hash();
    s.fambaas.clear();
    assert_eq!(s.hash(), empty);
    let (mut s, h) = world(None);
    let a = s.hash();
    s.fambaas[0].died = Some(1);
    assert_ne!(a, s.hash());
    let _ = h;
}
