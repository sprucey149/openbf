//! The countdown on foot and in a ground vehicle (`re-boundary.md` T1, T2, M2, M3).

use crate::boundary::Boundary;
use crate::sim::tests::flat_ground;
use crate::sim::{DeathCause, Event, PadState, Sim};
use crate::soldier::GroundRules;
use crate::unit::{Controller, UnitHandle, UnitSpec};
use crate::vehicle::{SeatKind, SeatSetup, VehicleHandle, VehicleKind, VehicleSpec};
use crate::weapon::HealthType;
use glam::Vec3;

/// A 100 m square round the origin, wound clockwise as the disc's shapes are.
fn square() -> Boundary {
    let mut b = Boundary::default();
    b.add_shape(&[[-50.0, -50.0], [-50.0, 50.0], [50.0, 50.0], [50.0, -50.0]]);
    b
}

fn world(rules: GroundRules) -> Sim {
    let mut s = Sim::empty(7);
    s.heightfield = Some(flat_ground());
    s.ground_rules = rules;
    s.boundary = square();
    s
}

/// A soldier at `(x, 0, 0)`: a bot, or the player (slot 0).
fn soldier(s: &mut Sim, x: f32, ai: bool) -> UnitHandle {
    let at = Vec3::new(x, 0.0, 0.0);
    let spec = if ai {
        UnitSpec {
            controller: Controller::Ai,
            ..UnitSpec::trooper(0, at)
        }
    } else {
        UnitSpec::player(0, at)
    };
    s.spawn(&spec).unwrap()
}

fn step(s: &mut Sim) {
    s.step(&[PadState::default()]);
}

fn cause_of(s: &Sim, h: UnitHandle) -> Option<DeathCause> {
    s.events.iter().find_map(|e| match e {
        Event::EnvDeath { unit, cause } if *unit == h => Some(*cause),
        _ => None,
    })
}

/// Hold unit `h` at `x` (a bot would walk off; the test is the timer's).
fn hold(s: &mut Sim, h: UnitHandle, x: f32) {
    if let Some(u) = s.unit_mut(h) {
        u.soldier.pos.x = x;
        u.soldier.pos.z = 0.0;
    }
}

/// The PS2's death trials (M2): BF1 dies on the 300th update outside, BF2 on the
/// 196th, counting the first outside update as 1; the warning shows from the first.
#[test]
fn boundary_on_foot_kills_on_bf1_update_300_and_bf2_update_196() {
    for (rules, updates) in [(GroundRules::Bf1, 300), (GroundRules::Bf2, 196)] {
        let mut s = world(rules);
        let p = soldier(&mut s, 80.0, false);
        let tickets = s.battle.teams[0].reinforcements;
        for t in 1..updates {
            step(&mut s);
            assert!(s.unit(p).is_some(), "{rules:?} update {t}");
            assert!(s.is_leaving(p), "{rules:?} update {t}");
        }
        step(&mut s);
        assert!(s.unit(p).is_none(), "{rules:?}: dead on update {updates}");
        assert_eq!(cause_of(&s, p), Some(DeathCause::Boundary));
        assert!(
            !s.events.iter().any(|e| matches!(e, Event::Kill { .. })),
            "no killer"
        );
        assert_eq!(s.units[p.index as usize].leaving, None, "cleared at death");
        assert_eq!(
            s.battle.teams[0].reinforcements,
            tickets - 1.0,
            "one ticket"
        );
        assert_eq!(s.units[p.index as usize].kills, 0);
    }
}

#[test]
fn boundary_warning_shows_on_the_first_outside_update() {
    let mut s = world(GroundRules::Bf2);
    let p = soldier(&mut s, 0.0, false);
    step(&mut s);
    assert!(!s.is_leaving(p));
    assert_eq!(s.unit(p).unwrap().leaving, None);
    hold(&mut s, p, 80.0);
    step(&mut s);
    assert!(s.is_leaving(p));
    assert_eq!(s.unit(p).unwrap().leaving, Some(6.5 - crate::TICK_DT));
}

#[test]
fn boundary_back_inside_resets_the_timer_to_full() {
    let mut s = world(GroundRules::Bf1);
    let p = soldier(&mut s, 80.0, false);
    for _ in 0..200 {
        step(&mut s);
    }
    assert!(s.unit(p).unwrap().leaving.unwrap() < 4.0);
    hold(&mut s, p, 0.0);
    step(&mut s);
    assert_eq!(s.unit(p).unwrap().leaving, None);
    assert!(!s.is_leaving(p));
    hold(&mut s, p, 80.0);
    step(&mut s);
    assert_eq!(s.unit(p).unwrap().leaving, Some(10.0 - crate::TICK_DT));
    for _ in 0..298 {
        step(&mut s);
    }
    assert!(s.unit(p).is_some(), "a full 10 s again");
}

/// M3: bots outside die like the player.
#[test]
fn boundary_kills_an_ai_unit() {
    let mut s = world(GroundRules::Bf2);
    let b = soldier(&mut s, 80.0, true);
    for t in 1..196 {
        hold(&mut s, b, 80.0);
        step(&mut s);
        assert!(s.unit(b).is_some(), "update {t}");
        assert!(s.is_leaving(b));
    }
    hold(&mut s, b, 80.0);
    step(&mut s);
    assert!(s.unit(b).is_none());
    assert_eq!(cause_of(&s, b), Some(DeathCause::Boundary));
}

/// T1: the boundary's kill runs the invincibility test.
#[test]
fn boundary_cheat_spares_a_human() {
    let mut s = world(GroundRules::Bf2);
    s.cheats.invincible = true;
    let p = soldier(&mut s, 80.0, false);
    for _ in 0..400 {
        step(&mut s);
    }
    assert!(s.unit(p).is_some());
    assert!(s.is_leaving(p), "the warning stays up");
}

/// T1: a spared player's timer below 0 is set to the full time on the next
/// update outside, so the warning drops for that update and starts again: a new
/// excursion for the HUD and the line (BF2 every 6.5 s, BF1 every 10 s).
#[test]
fn boundary_cheat_rearms_a_spared_players_timer() {
    for (rules, time, updates) in [(GroundRules::Bf2, 6.5, 196), (GroundRules::Bf1, 10.0, 300)] {
        let mut s = world(rules);
        s.cheats.invincible = true;
        let p = soldier(&mut s, 80.0, false);
        for t in 1..updates {
            step(&mut s);
            assert!(s.is_leaving(p), "{rules:?} update {t}");
        }
        step(&mut s);
        assert!(s.unit(p).is_some(), "{rules:?}: spared");
        assert!(s.unit(p).unwrap().leaving.unwrap() < 0.0);
        assert!(!s.is_leaving(p), "{rules:?}: the warning drops below 0");
        step(&mut s);
        assert_eq!(
            s.unit(p).unwrap().leaving,
            Some(time - crate::TICK_DT),
            "{rules:?}: re-armed from the full time"
        );
        assert!(s.is_leaving(p));
        // And again a full countdown later.
        for _ in 1..updates {
            step(&mut s);
        }
        assert!(!s.is_leaving(p), "{rules:?}: the second run ends");
        step(&mut s);
        assert!(s.is_leaving(p), "{rules:?}: the third starts");
    }
}

/// BF1 Yavin and eight BF2 maps carry no shapes: nothing ever counts down there.
#[test]
fn boundary_map_with_no_shapes_never_kills() {
    let mut s = world(GroundRules::Bf2);
    s.boundary = Boundary::default();
    let p = soldier(&mut s, 5000.0, false);
    for _ in 0..400 {
        step(&mut s);
        assert!(!s.is_leaving(p));
    }
    assert!(s.unit(p).is_some());
}

/// A countdown that never starts leaves the hash as it was: rounds where nobody
/// leaves keep their hashes.
#[test]
fn boundary_hash_holds_until_someone_leaves() {
    let mut s = world(GroundRules::Bf2);
    let p = soldier(&mut s, 0.0, false);
    step(&mut s);
    let before = s.hash();
    s.unit_mut(p).unwrap().leaving = Some(1.0);
    assert_ne!(s.hash(), before, "the countdown is sim state");
    s.unit_mut(p).unwrap().leaving = None;
    assert_eq!(s.hash(), before);
}

/// A skiff-like hover with a pilot and two gunners at `x`.
fn hover(s: &mut Sim, x: f32) -> VehicleHandle {
    s.hover_params = vec![Some(crate::vehicle::hover::tests::skiff())];
    s.seat_setup = vec![Some(SeatSetup {
        radius: 5.0,
        body_active: vec![],
        boardable: vec![true; 3],
        exit_drop: 10.0,
        ai_size: 1,
        guns: Vec::new(),
    })];
    s.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Hover,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: true,
        spawn_pad: None,
        pos: Vec3::new(x, 2.0, 0.0),
        yaw: 0.0,
        max_health: 1000.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Pilot, SeatKind::Gunner(0), SeatKind::Gunner(1)],
    })
}

/// A gunner whose countdown ends in a hover outside takes it with him: he dies of
/// the boundary, the rest of the crew with the vehicle.
#[test]
fn boundary_gunner_in_a_hover_outside_takes_the_vehicle() {
    let mut s = world(GroundRules::Bf2);
    let v = hover(&mut s, 80.0);
    let pilot = soldier(&mut s, 80.0, false);
    let gunner = soldier(&mut s, 80.0, true);
    let other = soldier(&mut s, 80.0, true);
    assert!(s.seat_unit(pilot, v, 0));
    assert!(s.seat_unit(gunner, v, 1));
    assert!(s.seat_unit(other, v, 2));
    step(&mut s);
    assert!(s.is_leaving(gunner) && s.is_leaving(pilot) && s.is_leaving(other));
    // The gunner set out first: only his countdown ends this update.
    s.unit_mut(gunner).unwrap().leaving = Some(0.01);
    step(&mut s);
    assert!(s.vehicle(v).is_none(), "the vehicle goes");
    assert_eq!(cause_of(&s, gunner), Some(DeathCause::Boundary));
    assert_eq!(cause_of(&s, pilot), Some(DeathCause::VehicleDestroyed));
    assert_eq!(cause_of(&s, other), Some(DeathCause::VehicleDestroyed));
}

/// OURS, PROVISIONAL: a bot whose countdown ends in a vehicle carrying a spared
/// player dies alone; the vehicle and the player stay.
#[test]
fn boundary_spared_player_keeps_his_vehicle() {
    let mut s = world(GroundRules::Bf2);
    s.cheats.invincible = true;
    let v = hover(&mut s, 80.0);
    let pilot = soldier(&mut s, 80.0, false);
    let gunner = soldier(&mut s, 80.0, true);
    assert!(s.seat_unit(pilot, v, 0));
    assert!(s.seat_unit(gunner, v, 1));
    for _ in 0..200 {
        step(&mut s);
    }
    assert!(s.unit(gunner).is_none(), "the bot goes");
    assert!(s.vehicle(v).is_some(), "the vehicle stays");
    assert!(s.unit(pilot).is_some(), "the player stays");
}

/// Inside the boundary a seated unit counts nothing; an empty vehicle outside is
/// never tested.
#[test]
fn boundary_empty_vehicle_outside_is_not_tested() {
    let mut s = world(GroundRules::Bf2);
    let v = hover(&mut s, 80.0);
    for _ in 0..300 {
        step(&mut s);
    }
    assert!(s.vehicle(v).is_some());
}

/// Card BNDY2 (OURS): a bot whose post stands outside the boundary walks out
/// toward it, turns back to the nearest hub inside each time it is counting down,
/// and so never runs its countdown out.
#[test]
fn boundary_bot_walks_back_in_before_its_countdown_ends() {
    let (mut s, b) = crate::ai::tests::l_sim();
    s.ground_rules = GroundRules::Bf2;
    // Hubs 0 (0, 0) and 1 (0, -40) inside; the post at hub 2 (40, -40) outside.
    let mut edge = Boundary::default();
    edge.add_shape(&[[-10.0, -50.0], [-10.0, 10.0], [10.0, 10.0], [10.0, -50.0]]);
    s.boundary = edge;
    let mut outside = 0;
    let mut least = f32::MAX;
    for t in 0..1800 {
        s.step(&[PadState::default()]);
        let u = s.unit(b).unwrap_or_else(|| panic!("died on tick {t}"));
        if let Some(left) = u.leaving {
            outside += 1;
            least = least.min(left);
        }
    }
    assert!(outside > 0, "the bot did walk out");
    assert!(least > 3.0, "it turned back early: {least} s left at worst");
}

/// A BF2 craft in flight at `(x, -256, 0)`, space's height, no ground under it,
/// in a space mission's fly band, the player piloting (a bot pilot with no
/// goal gets out) and a bot gunner: (craft, pilot, gunner).
fn space_flyer(s: &mut Sim, x: f32) -> (VehicleHandle, UnitHandle, UnitHandle) {
    use crate::vehicle::flyer::{FlightPhase, FlyerParams};
    s.heightfield = None;
    // The fly bands bf2_spa1_ass and bf2_spa3_ass set (default -200 / +200).
    s.flight_limits.player = [-1900.0, 2000.0];
    s.flight_limits.ai = [-1900.0, 2000.0];
    s.flyer_params = vec![Some(FlyerParams {
        bf2: true,
        landed_height: 1.0,
        takeoff_height: 2.5,
        takeoff_time: 1.0,
        acceleration: 30.0,
        min_speed: 20.0,
        mid_speed: 50.0,
        max_speed: 82.0,
        ..FlyerParams::default()
    })];
    s.seat_setup = vec![Some(SeatSetup {
        radius: 5.0,
        body_active: vec![],
        boardable: vec![true; 2],
        exit_drop: 10.0,
        ai_size: 1,
        guns: Vec::new(),
    })];
    let pos = Vec3::new(x, -256.0, 0.0);
    let v = s.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Flyer,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: true,
        spawn_pad: None,
        pos,
        yaw: 0.0,
        max_health: 1000.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Pilot, SeatKind::Gunner(0)],
    });
    s.vehicle_mut(v).unwrap().flyer.phase = FlightPhase::Flying;
    let pilot = soldier(s, x, false);
    let gunner = soldier(s, x, true);
    assert!(s.seat_unit(pilot, v, 0));
    assert!(s.seat_unit(gunner, v, 1));
    (v, pilot, gunner)
}

/// Card BNDY2, space: a BF2 craft flown outside a square counts down the 6.5 s
/// (`re-boundary.md` T2, M2: 196 updates) and is destroyed with its crew. The
/// pilot dies of the boundary, the gunner with the craft. The craft flies at
/// y -256 inside the mission's band (-1900 to 2000), so this is the 2-D test
/// alone, not T3b's height flag.
#[test]
fn boundary_bf2_space_craft_outside_goes_with_its_crew_after_6_5_s() {
    let mut s = world(GroundRules::Bf2);
    let (v, pilot, gunner) = space_flyer(&mut s, 80.0);
    let tickets = s.battle.teams[0].reinforcements;
    for t in 1..196 {
        // Held outside at cruise speed (a craft below its min speed stalls).
        let craft = s.vehicle_mut(v).unwrap();
        craft.pos = Vec3::new(80.0, -256.0, 0.0);
        craft.vel = Vec3::new(0.0, 0.0, 50.0);
        step(&mut s);
        assert!(s.vehicle(v).is_some(), "update {t}");
        assert!(s.is_leaving(pilot) && s.is_leaving(gunner), "update {t}");
    }
    let left = s.unit(pilot).unwrap().leaving.unwrap();
    assert!(
        (left - (6.5 - 195.0 * crate::TICK_DT)).abs() < 1e-3,
        "{left}"
    );
    let craft = s.vehicle_mut(v).unwrap();
    craft.pos = Vec3::new(80.0, -256.0, 0.0);
    craft.vel = Vec3::new(0.0, 0.0, 50.0);
    step(&mut s);
    assert!(s.vehicle(v).is_none(), "the craft goes");
    assert!(
        s.unit(pilot).is_none() && s.unit(gunner).is_none(),
        "and its crew"
    );
    assert_eq!(cause_of(&s, pilot), Some(DeathCause::Boundary));
    assert_eq!(cause_of(&s, gunner), Some(DeathCause::VehicleDestroyed));
    assert!(
        !s.events.iter().any(|e| matches!(e, Event::Kill { .. })),
        "no killer"
    );
    assert_eq!(
        s.battle.teams[0].reinforcements,
        tickets - 2.0,
        "a ticket each"
    );
}

// The steered guided rocket (`re-boundary.md` T2, T3, T2b): the rocket is the
// unit's third entity; its class flag picks BF2's 2.17 s.

struct NoProps;
impl crate::weapon::PropSource for NoProps {
    fn prop(&self, _: &str) -> Option<&str> {
        None
    }
    fn prop_hash(&self, _: u32) -> Option<&str> {
        None
    }
}

/// The player at `(soldier_x, 0, 0)` steering a rocket at `(rocket_x, 20, 0)`
/// flying +x, of a class with the short flag or without.
fn rocket_scene(
    rules: GroundRules,
    soldier_x: f32,
    rocket_x: f32,
    short: bool,
) -> (Sim, UnitHandle) {
    use crate::guided::{GuidedClass, GuidedRocket, GuidedWeapon};
    let mut s = world(rules);
    let mut class = GuidedClass::from_props(&NoProps);
    class.flight.min_speed = 30.0;
    class.flight.mid_speed = 30.0;
    class.flight.max_speed = 30.0;
    class.flight.acceleration = 80.0;
    class.flight.energy_max = 200.0;
    class.flight.energy_auto_restore = -5.0;
    class.short_boundary = short;
    let flying = GuidedRocket::flying(&class);
    let index = s.add_weapon_class(crate::weapon::WeaponClass {
        guided: Some(Box::new(GuidedWeapon {
            class,
            spawn_offset: Vec3::ZERO,
            requires_award: false,
        })),
        ..Default::default()
    });
    let mut spec = UnitSpec::player(0, Vec3::new(soldier_x, 0.0, 0.0));
    spec.weapon_class = index;
    let p = s.spawn(&spec).unwrap();
    s.guided.push(GuidedRocket {
        id: 1,
        owner: p,
        team: 0,
        weapon_class: index,
        seat: None,
        pos: Vec3::new(rocket_x, 20.0, 0.0),
        vel: Vec3::X * 30.0,
        rot: GuidedRocket::body(Vec3::X),
        flyer: flying,
        health: 1.0,
        age: 0.0,
        prev_buttons: 0,
        pending_end: None,
        spent: None,
        blind: 0.0,
    });
    s.next_guided_id = 1;
    (s, p)
}

fn rocket_destroyed(s: &Sim) -> bool {
    s.events.iter().any(|e| {
        matches!(
            e,
            Event::GuidedGone {
                end: crate::guided::GuidedEnd::Destroyed,
                ..
            }
        )
    })
}

/// The update a countdown from `full` goes below 0, counting the first
/// outside update as 1 (f32, the fixed tick, as `tick_boundary` spends it).
fn ends_on(full: f32) -> u32 {
    let (mut t, mut n) = (full, 0);
    loop {
        t -= crate::TICK_DT;
        n += 1;
        if t < 0.0 {
            return n;
        }
    }
}

#[test]
fn boundary_rocket_ends_on_the_bf2_short_update_and_the_soldier_lives() {
    let updates = ends_on(crate::boundary::rocket_leaving_time(GroundRules::Bf2).unwrap());
    assert_eq!(updates, 66, "2.1667 s at 30 Hz");
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 0.0, 80.0, true);
    for t in 1..updates {
        step(&mut s);
        assert_eq!(s.guided.len(), 1, "update {t}");
        assert!(s.is_leaving(p), "the warning shows, update {t}");
    }
    step(&mut s);
    assert!(s.guided.is_empty(), "the rocket ends on update {updates}");
    assert!(rocket_destroyed(&s));
    assert!(s.unit(p).is_some(), "the soldier inside lives");
    assert_eq!(cause_of(&s, p), None);
    step(&mut s);
    assert_eq!(s.unit(p).unwrap().leaving, None, "nothing outside any more");
}

#[test]
fn boundary_rocket_without_the_flag_takes_the_full_time() {
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 0.0, 80.0, false);
    step(&mut s);
    assert_eq!(s.unit(p).unwrap().leaving, Some(6.5 - crate::TICK_DT));
}

#[test]
fn boundary_rocket_bf1_rules_never_use_the_short_time() {
    let (mut s, p) = rocket_scene(GroundRules::Bf1, 0.0, 80.0, true);
    step(&mut s);
    assert_eq!(s.unit(p).unwrap().leaving, Some(10.0 - crate::TICK_DT));
    for t in 2..300 {
        step(&mut s);
        assert_eq!(s.guided.len(), 1, "update {t}");
    }
    step(&mut s);
    assert!(s.guided.is_empty(), "BF1's 10 s, update 300");
    assert!(s.unit(p).is_some());
}

/// T2: both entities still counted outside are killed.
#[test]
fn boundary_rocket_and_soldier_both_outside_both_go() {
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 80.0, 90.0, true);
    for _ in 1..66 {
        step(&mut s);
        assert!(s.unit(p).is_some());
    }
    step(&mut s);
    assert!(s.unit(p).is_none(), "the soldier dies on the short update");
    assert_eq!(cause_of(&s, p), Some(DeathCause::Boundary));
    assert!(s.guided.is_empty() && rocket_destroyed(&s));
}

/// T2: the flag is read before the outside test, so steering a short-class
/// rocket inside gives the soldier outside the short time too; the rocket
/// inside is not killed, it ends only as its owner dies.
#[test]
fn boundary_rocket_inside_still_shortens_the_soldiers_countdown() {
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 80.0, -40.0, true);
    step(&mut s);
    assert_eq!(
        s.unit(p).unwrap().leaving,
        crate::boundary::rocket_leaving_time(GroundRules::Bf2).map(|t| t - crate::TICK_DT)
    );
    for _ in 2..66 {
        step(&mut s);
    }
    step(&mut s);
    assert_eq!(cause_of(&s, p), Some(DeathCause::Boundary));
    assert!(!rocket_destroyed(&s), "not killed as an entity outside");
}

/// T1: a countdown already running keeps its time when a rocket starts.
#[test]
fn boundary_rocket_does_not_restart_a_running_countdown() {
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 80.0, 90.0, true);
    s.units[p.index as usize].leaving = Some(5.0);
    step(&mut s);
    assert_eq!(s.unit(p).unwrap().leaving, Some(5.0 - crate::TICK_DT));
}

/// T1: the cheat spares the player, and his rocket with him [H].
#[test]
fn boundary_rocket_cheat_spares_the_players_rocket() {
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 0.0, 80.0, true);
    s.cheats.invincible = true;
    for _ in 0..70 {
        step(&mut s);
    }
    assert_eq!(s.guided.len(), 1);
    assert!(s.unit(p).is_some());
}

/// T3: the class property 0xc6e9c80b = 1 sets the flag; no property, no flag.
#[test]
fn boundary_rocket_flag_loads_from_the_class_property() {
    struct Flag;
    impl crate::weapon::PropSource for Flag {
        fn prop(&self, _: &str) -> Option<&str> {
            None
        }
        fn prop_hash(&self, h: u32) -> Option<&str> {
            (h == 0xc6e9_c80b).then_some("1")
        }
    }
    assert!(crate::guided::GuidedClass::from_props(&Flag).short_boundary);
    assert!(!crate::guided::GuidedClass::from_props(&NoProps).short_boundary);
}

/// T3b [H]: a human's rocket above the player's fly ceiling counts outside.
#[test]
fn boundary_rocket_above_the_players_ceiling_counts() {
    let (mut s, p) = rocket_scene(GroundRules::Bf2, 0.0, -40.0, true);
    s.flight_limits.player = [-200.0, 10.0];
    step(&mut s);
    assert!(s.is_leaving(p));
}
