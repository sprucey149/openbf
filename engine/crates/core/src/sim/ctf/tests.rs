use super::*;
use crate::unit::UnitSpec;
use crate::vehicle::flyer::FlyerParams;
use crate::vehicle::gun::{Aimer, GunSetup, GunWeapon};
use crate::vehicle::{SeatKind, SeatSetup, VehicleKind, VehicleSpec};
use crate::weapon::HealthType;

fn setup_sim() -> Sim {
    let mut s = Sim::empty(42);
    s.flyer_params = vec![Some(FlyerParams::default())];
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
            aimer_bind: glam::Quat::IDENTITY,
            weapon_aimer: None,
            follows_owner: false,
            gunner: None,
        })],
    })];
    s
}

fn spawn_soldier(sim: &mut Sim, team: u8, pos: Vec3) -> UnitHandle {
    let u = sim.spawn(&UnitSpec::trooper(team, pos)).unwrap();
    sim.unit_mut(u).unwrap().soldier.pos = pos;
    u
}

#[test]
fn test_ctf_hash_invariance_when_none() {
    let s1 = Sim::empty(12345);
    let s2 = Sim::empty(12345);
    assert_eq!(s1.hash(), s2.hash());
    assert!(s1.ctf.is_none());
}

#[test]
fn flag_hash_extends_the_legacy_record_only_for_active_state() {
    let mut ctf = CtfState::new_space_one_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    let bytes = |ctf: &CtfState| {
        let mut out = Vec::new();
        ctf.hash_into(&mut |bytes| out.extend_from_slice(bytes));
        out
    };
    let mut legacy = vec![1];
    legacy.extend_from_slice(&5u32.to_le_bytes());
    legacy.extend_from_slice(&[0; 8]); // Team scores.
    legacy.extend_from_slice(&1u32.to_le_bytes());
    legacy.extend_from_slice(&[ctf.flags[0].team]);
    legacy.extend_from_slice(&[0; 13]); // Position and AtHome.

    assert_eq!(bytes(&ctf), legacy);
    ctf.flags[0].gravity = true;
    assert_eq!(bytes(&ctf), legacy);
    ctf.flags[0].landed = false;
    let falling = bytes(&ctf);
    assert_ne!(falling, legacy);
    ctf.flags[0].vel = Vec3::NEG_Y;
    assert_ne!(bytes(&ctf), falling);
    ctf.flags[0].landed = true;
    assert_eq!(bytes(&ctf), legacy);
    ctf.flags[0].allow_ai_pickup = false;
    assert_ne!(bytes(&ctf), legacy);
}

#[test]
fn test_ctf_space_pickup_soldier_foot() {
    let mut sim = setup_sim();
    let home = Vec3::new(10.0, 0.0, 0.0);
    let ctf = CtfState::new_space_one_flag(
        3,
        home,
        Vec3::new(-100.0, 0.0, 0.0),
        Vec3::new(100.0, 0.0, 0.0),
    );
    sim.install_ctf(ctf);

    // Unit 0 at (10.0, 2.0, 0.0): distance 2.0m <= 2.5m pickup radius
    let u0 = spawn_soldier(&mut sim, 0, Vec3::new(10.0, 2.0, 0.0));
    // Unit 1 at (10.0, 5.0, 0.0): distance 5.0m > 2.5m pickup radius
    let _u1 = spawn_soldier(&mut sim, 1, Vec3::new(10.0, 5.0, 0.0));

    sim.tick_ctf(0.1);
    let ctf_state = sim.ctf.as_ref().unwrap();
    assert_eq!(
        ctf_state.flags[0].status,
        FlagStatus::Carried { carrier: u0 }
    );
    assert_eq!(ctf_state.flags[0].carrier(), Some(u0));
}

#[test]
fn test_ctf_space_pickup_flyer() {
    let mut sim = setup_sim();
    let home = Vec3::new(0.0, 0.0, 0.0);
    let ctf = CtfState::new_space_one_flag(
        5,
        home,
        Vec3::new(-500.0, 0.0, 0.0),
        Vec3::new(500.0, 0.0, 0.0),
    );
    sim.install_ctf(ctf);

    // Spawn a pilot unit and flyer at distance 15m (within 20m flyer pickup radius)
    let flyer_pos = Vec3::new(15.0, 0.0, 0.0);
    let v = sim.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Flyer,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: false,
        spawn_pad: None,
        pos: flyer_pos,
        yaw: 0.0,
        max_health: 1000.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Pilot],
    });
    let pilot = spawn_soldier(&mut sim, 0, flyer_pos);
    assert!(sim.enter_vehicle(pilot, v, 0));

    sim.tick_ctf(0.1);
    let ctf_state = sim.ctf.as_ref().unwrap();
    assert_eq!(
        ctf_state.flags[0].status,
        FlagStatus::Carried { carrier: pilot }
    );
    // Current position of flag tracks vehicle pos + offset
    assert_eq!(
        ctf_state.flags[0].current_pos,
        flyer_pos + SPACE_CARRIED_OFFSET
    );
    sim.vehicles[v.index as usize].rot = glam::Quat::from_xyzw(0.0, 0.70710677, 0.0, 0.70710677);
    sim.tick_ctf(0.1);
    let pos = sim.ctf.as_ref().unwrap().flags[0].current_pos;
    assert!((pos - (flyer_pos + Vec3::new(-1.5, 1.5, 0.0))).length() < 0.001);
}

#[test]
fn test_ctf_capture_scoring_and_win() {
    let mut sim = setup_sim();
    let home = Vec3::new(0.0, 0.0, 0.0);
    let team0_goal = Vec3::new(100.0, 0.0, 0.0);
    let team1_goal = Vec3::new(-100.0, 0.0, 0.0);
    let ctf = CtfState::new_space_one_flag(2, home, team0_goal, team1_goal);
    sim.install_ctf(ctf);

    let u0 = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Carried { carrier: u0 }
    );

    // Move unit 0 into team 0 capture region
    sim.unit_mut(u0).unwrap().soldier.pos = team0_goal;
    sim.tick_ctf(0.1);

    // Score should be 1, flag reset to home
    let ctf_state = sim.ctf.as_ref().unwrap();
    assert_eq!(ctf_state.team_points[0], 1);
    assert_eq!(ctf_state.flags[0].status, FlagStatus::AtHome);
    assert_eq!(ctf_state.flags[0].current_pos, home);
    assert!(sim.outcome.is_none());

    // Second capture to reach score_limit 2
    sim.unit_mut(u0).unwrap().soldier.pos = home;
    sim.tick_ctf(0.1);
    assert_eq!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Carried { carrier: u0 }
    );

    sim.unit_mut(u0).unwrap().soldier.pos = team0_goal;
    sim.tick_ctf(0.1);

    assert_eq!(sim.ctf.as_ref().unwrap().team_points[0], 2);
    assert_eq!(sim.outcome, Some(0)); // Team 0 wins
    assert!(sim
        .events
        .iter()
        .any(|e| matches!(e, Event::TeamDefeated { team: 1 })));
}

/// Card GCTF: a side wins at its own target. Team 1 plays to 1 and
/// team 0 to 2: team 0's first capture does not win, team 1's does.
#[test]
fn a_side_wins_at_its_own_capture_target() {
    let home = Vec3::ZERO;
    let goals = [Vec3::new(100.0, 0.0, 0.0), Vec3::new(-100.0, 0.0, 0.0)];
    let capture = |sim: &mut Sim, u: UnitHandle, goal: Vec3| {
        sim.unit_mut(u).unwrap().soldier.pos = home;
        sim.tick_ctf(0.1);
        sim.unit_mut(u).unwrap().soldier.pos = goal;
        sim.tick_ctf(0.1);
    };
    let mut sim = setup_sim();
    let mut ctf = CtfState::new_space_one_flag(5, home, goals[0], goals[1]);
    ctf.set_side_limits([2, 1]);
    assert_eq!(ctf.limits(), [2, 1]);
    sim.install_ctf(ctf);
    let u0 = spawn_soldier(&mut sim, 0, Vec3::new(0.0, 0.0, 500.0));
    capture(&mut sim, u0, goals[0]);
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
    assert!(sim.outcome.is_none(), "one of team 0's two is not a win");
    sim.unit_mut(u0).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 500.0);
    let u1 = spawn_soldier(&mut sim, 1, Vec3::new(0.0, 0.0, -500.0));
    capture(&mut sim, u1, goals[1]);
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 1]);
    assert_eq!(sim.outcome, Some(1), "team 1 plays to 1");
}

/// Equal targets, set or not, hash as the one shared limit; differing
/// targets add their own record.
#[test]
fn side_limits_hash_only_when_they_differ() {
    let bytes = |ctf: &CtfState| {
        let mut out = Vec::new();
        ctf.hash_into(&mut |b| out.extend_from_slice(b));
        out
    };
    let base = CtfState::new_two_flag(5, Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::Y);
    let mut equal = base.clone();
    equal.set_side_limits([5, 5]);
    assert_eq!(equal.score_limit_side, None);
    assert_eq!(bytes(&equal), bytes(&base));
    let mut sides = base.clone();
    sides.set_side_limits([5, 4]);
    assert_eq!(sides.limits(), [5, 4]);
    assert_ne!(bytes(&sides), bytes(&base));
    // The whole sim's hash too.
    let mut a = Sim::empty(7);
    let mut b = Sim::empty(7);
    a.install_ctf(base.clone());
    b.install_ctf(equal);
    assert_eq!(a.hash(), b.hash());
    b.ctf.as_mut().unwrap().set_side_limits([4, 5]);
    assert_ne!(a.hash(), b.hash());
}

/// A ground capture is entering the authored region: kas2's base
/// cylinder stands with its centre ~9 m over the floor, where the
/// sphere of its radius never reaches a soldier.
#[test]
fn a_ground_capture_uses_the_authored_region() {
    let floor = Vec3::new(117.0, 31.0, -175.0);
    let centre = floor + Vec3::new(0.0, 9.0, 0.0);
    let mut r = CaptureRegion::new(0, centre, 2.5);
    assert!(!r.contains(floor + GROUND_CARRIED_OFFSET));
    r.area = crate::region::Region::from_rows(
        "cylinder",
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        centre.to_array(),
        [1.8, 10.0, 1.8],
    );
    assert!(r.contains(floor + GROUND_CARRIED_OFFSET));
    assert!(!r.contains(floor + Vec3::new(5.0, 1.5, 0.0)));
}

/// The pair scales with the session limit and never passes 60/40.
#[test]
fn side_limits_scale_with_the_session_limit_inside_the_cap() {
    assert_eq!(scaled_side_limits([5, 4], 5), [5, 4]);
    assert_eq!(scaled_side_limits([5, 4], 10), [10, 8]);
    assert_eq!(scaled_side_limits([6, 4], 3), [3, 2]);
    assert_eq!(scaled_side_limits([6, 4], 1), [1, 1]);
    assert_eq!(scaled_side_limits([4, 6], 15), [12, 18]);
    assert_eq!(scaled_side_limits([9, 4], 5), [6, 4]);
    for limit in 1..=15 {
        for a in 1..=8 {
            for b in 1..=8 {
                let [x, y] = scaled_side_limits([a, b], limit);
                assert!(x >= 1 && y >= 1);
                assert!(
                    2 * x.max(y) <= 3 * x.min(y),
                    "{a}:{b} at {limit} -> {x}:{y}"
                );
            }
        }
    }
}

/// A round judged on points weighs each side's points by its own target.
#[test]
fn points_lead_is_the_share_of_each_sides_target() {
    use std::cmp::Ordering;
    let mut c = CtfState::new_two_flag(5, Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::Y);
    c.team_points = [2, 2];
    assert_eq!(c.points_leader(), Ordering::Equal);
    c.set_side_limits([5, 4]);
    assert_eq!(c.points_leader(), Ordering::Less);
    c.team_points = [5, 4];
    assert_eq!(c.points_leader(), Ordering::Equal);
    c.team_points = [3, 2];
    assert_eq!(c.points_leader(), Ordering::Greater);
}

#[test]
fn test_ctf_dropped_timeout_and_cooldown() {
    let mut sim = setup_sim();
    let home = Vec3::new(0.0, 0.0, 0.0);
    let ctf = CtfState::new_space_one_flag(
        3,
        home,
        Vec3::new(100.0, 0.0, 0.0),
        Vec3::new(-100.0, 0.0, 0.0),
    );
    sim.install_ctf(ctf);

    let u0 = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert!(sim.ctf.as_ref().unwrap().flags[0].carrier().is_some());

    // Kill u0 so flag is dropped
    sim.unit_mut(u0).unwrap().alive = false;
    sim.tick_ctf(0.1);

    let ctf_state = sim.ctf.as_ref().unwrap();
    match ctf_state.flags[0].status {
        FlagStatus::Dropped {
            timer,
            pickup_cooldown,
        } => {
            assert!(timer <= SPACE_FLAG_RETURN_TIMEOUT);
            assert!(pickup_cooldown > 0.0);
        }
        _ => panic!("Expected dropped flag"),
    }

    // Another unit at the dropped location should NOT pick it up while cooldown > 0
    let u1 = spawn_soldier(&mut sim, 1, home);
    sim.tick_ctf(0.1);
    assert!(matches!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Dropped { .. }
    ));

    // Advance past cooldown (0.5s total)
    sim.tick_ctf(0.4);
    // Now u1 should pick it up
    assert_eq!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Carried { carrier: u1 }
    );

    // Kill u1 and let full 15s timeout elapse
    sim.unit_mut(u1).unwrap().alive = false;
    sim.tick_ctf(0.1); // Flag dropped
    sim.tick_ctf(15.5); // Advance past 15s timeout

    let ctf_state = sim.ctf.as_ref().unwrap();
    assert_eq!(ctf_state.flags[0].status, FlagStatus::AtHome);
    assert_eq!(ctf_state.flags[0].current_pos, home);
    assert!(sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
}

/// OURS (2026-12-11): a flag dropped outside the battlefield boundary goes
/// home on that tick; one dropped inside keeps its timer.
#[test]
fn a_flag_dropped_outside_the_boundary_goes_home_at_once() {
    let mut sim = setup_sim();
    sim.boundary
        .add_shape(&[[-60.0, -60.0], [-60.0, 60.0], [60.0, 60.0], [60.0, -60.0]]);
    let team0_home = Vec3::new(-50.0, 0.0, 0.0);
    let team1_home = Vec3::new(50.0, 0.0, 0.0);
    let ctf = CtfState::new_two_flag(3, team0_home, team1_home, team1_home, team0_home);
    sim.install_ctf(ctf);

    // Dropped inside: it waits.
    let u1 = spawn_soldier(&mut sim, 1, team0_home);
    sim.tick_ctf(0.1);
    assert!(sim.ctf.as_ref().unwrap().flags[0].carrier().is_some());
    sim.unit_mut(u1).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 40.0);
    sim.unit_mut(u1).unwrap().alive = false;
    sim.tick_ctf(0.1);
    sim.tick_ctf(0.1);
    let status = sim.ctf.as_ref().unwrap().flags[0].status;
    assert!(
        matches!(status, FlagStatus::Dropped { .. }),
        "{status:?} {:?}",
        sim.events
    );
    sim.ctf.as_mut().unwrap().flags[0].status = FlagStatus::AtHome;
    sim.ctf.as_mut().unwrap().flags[0].current_pos = team0_home;

    // Carried out past the edge and dropped there: home on the next tick.
    let u2 = spawn_soldier(&mut sim, 1, team0_home);
    sim.tick_ctf(0.1);
    assert_eq!(sim.ctf.as_ref().unwrap().flags[0].carrier(), Some(u2));
    sim.unit_mut(u2).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 75.0);
    sim.unit_mut(u2).unwrap().alive = false;
    sim.events.clear();
    sim.tick_ctf(0.1);
    sim.tick_ctf(0.1);
    let flag = &sim.ctf.as_ref().unwrap().flags[0];
    assert_eq!(flag.status, FlagStatus::AtHome);
    assert_eq!(flag.current_pos, team0_home);
    assert!(sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
}

/// A homed ground flag starts its return timer at the flag class's
/// Lifespan (`com_item_flag`: 15 s), not the 60 s of a flag with no home
/// (FUN_0035d2f8 B2:343280-343287), and is home again once it runs out.
#[test]
fn two_flag_drop_returns_after_the_class_lifespan() {
    let mut sim = setup_sim();
    let team0_home = Vec3::new(-50.0, 0.0, 0.0);
    let team1_home = Vec3::new(50.0, 0.0, 0.0);
    let ctf = CtfState::new_two_flag(3, team0_home, team1_home, team1_home, team0_home);
    assert!(ctf.flags.iter().all(|f| f.drop_timeout == 15.0));
    assert_eq!(
        CtfState::new_ground_one_flag(3, team0_home, team1_home, team0_home).flags[0].drop_timeout,
        GROUND_FLAG_LIFESPAN
    );
    sim.install_ctf(ctf);
    let u1 = spawn_soldier(&mut sim, 1, team0_home);
    sim.tick_ctf(0.1);
    sim.unit_mut(u1).unwrap().soldier.pos = Vec3::ZERO;
    sim.unit_mut(u1).unwrap().alive = false;
    sim.tick_ctf(0.1);
    match sim.ctf.as_ref().unwrap().flags[0].status {
        FlagStatus::Dropped { timer, .. } => assert!(timer > 14.0 && timer <= 15.0),
        s => panic!("expected a dropped flag, got {s:?}"),
    }
    sim.tick_ctf(14.0);
    assert!(matches!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Dropped { .. }
    ));
    sim.tick_ctf(1.1);
    assert_eq!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::AtHome
    );
}

#[test]
fn two_flag_owners_cannot_touch_their_dropped_flag() {
    let mut sim = setup_sim();
    let team0_home = Vec3::new(-50.0, 0.0, 0.0);
    let team1_home = Vec3::new(50.0, 0.0, 0.0);
    let ctf = CtfState::new_two_flag(3, team0_home, team1_home, team1_home, team0_home);
    sim.install_ctf(ctf);

    // Enemy u1 (team 1) picks up Team 0 flag (flag 0)
    let u1 = spawn_soldier(&mut sim, 1, team0_home);
    sim.tick_ctf(0.1);
    assert_eq!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Carried { carrier: u1 }
    );

    // u1 dies at (0, 0, 0)
    sim.unit_mut(u1).unwrap().soldier.pos = Vec3::ZERO;
    sim.unit_mut(u1).unwrap().alive = false;
    sim.tick_ctf(0.1);
    assert!(matches!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Dropped { .. }
    ));

    // Advance cooldown past 0.5s
    sim.tick_ctf(0.5);

    // The owning team cannot touch its own flag (AllowTeamPickup 0):
    // a friendly standing on it leaves it dropped, the countdown runs.
    let _u0 = spawn_soldier(&mut sim, 0, Vec3::ZERO);
    sim.events.clear();
    sim.tick_ctf(0.1);
    assert!(matches!(
        sim.ctf.as_ref().unwrap().flags[0].status,
        FlagStatus::Dropped { .. }
    ));
    assert!(!sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagReturned { .. } | Event::FlagPickedUp { .. })));

    sim.tick_ctf(GROUND_FLAG_LIFESPAN);
    let ctf_state = sim.ctf.as_ref().unwrap();
    assert_eq!(ctf_state.flags[0].status, FlagStatus::AtHome);
    assert_eq!(ctf_state.flags[0].current_pos, team0_home);
    assert!(sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
}

/// A ground 1-flag round with the ground rules on, flag at `home`.
fn ground_one_flag(sim: &mut Sim, home: Vec3, goal0: Vec3, goal1: Vec3) {
    let mut ctf = CtfState::new_ground_one_flag(5, home, goal0, goal1);
    ctf.enable_ground_rules();
    sim.install_ctf(ctf);
}

fn flag0(sim: &Sim) -> &Flag {
    &sim.ctf.as_ref().unwrap().flags[0]
}

fn ground_vehicle(sim: &mut Sim, pos: Vec3) -> crate::vehicle::VehicleHandle {
    sim.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Flyer,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: false,
        spawn_pad: None,
        pos,
        yaw: 0.0,
        max_health: 1000.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Pilot],
    })
}

/// The ground rules extend the flag hash only when they are on: a space
/// flag and a ground flag without them hash as before.
#[test]
fn ground_rules_hash_only_ground_flags() {
    let bytes = |ctf: &CtfState| {
        let mut out = Vec::new();
        ctf.hash_into(&mut |bytes| out.extend_from_slice(bytes));
        out
    };
    let mut space = CtfState::new_space_one_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    let before = bytes(&space);
    space.enable_ground_rules();
    assert!(
        space.flags[0].ground.is_none(),
        "a space flag has no gravity"
    );
    assert_eq!(bytes(&space), before);
    let mut ground = CtfState::new_ground_one_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    let before = bytes(&ground);
    ground.enable_ground_rules();
    assert_eq!(
        ground.flags[0].ground.unwrap().carry_limit,
        Some(ONE_FLAG_CARRY_LIMIT)
    );
    assert_ne!(bytes(&ground), before);
    let mut two = CtfState::new_two_flag(5, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
    two.enable_ground_rules();
    assert!(two
        .flags
        .iter()
        .all(|f| f.ground.unwrap().carry_limit.is_none()));
}

/// The 1-flag carry limit: 180 s from pickup, then home with the
/// carried-too-long event and a reset; not a moment before.
#[test]
fn one_flag_carry_times_out_at_180_seconds() {
    let mut sim = setup_sim();
    let home = Vec3::new(5.0, 0.0, 0.0);
    ground_one_flag(
        &mut sim,
        home,
        Vec3::new(500.0, 0.0, 0.0),
        Vec3::new(-500.0, 0.0, 0.0),
    );
    let u = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 100.0);
    for _ in 0..179 {
        sim.tick_ctf(1.0);
    }
    sim.tick_ctf(0.9);
    assert_eq!(flag0(&sim).carrier(), Some(u), "179.9 s: still carried");
    assert!(!sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagCarryTimeout { .. })));
    sim.tick_ctf(0.2);
    assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
    assert_eq!(flag0(&sim).current_pos, home);
    let timeout = sim
        .events
        .iter()
        .position(|e| matches!(e, Event::FlagCarryTimeout { flag: 0 }))
        .expect("the carry limit fires");
    assert!(matches!(
        sim.events.get(timeout + 1),
        Some(Event::FlagReset { flag: 0 })
    ));
    // A 2-flag carry has no limit.
    let mut sim = setup_sim();
    let mut ctf = CtfState::new_two_flag(
        5,
        Vec3::new(-50.0, 0.0, 0.0),
        Vec3::new(-50.0, 0.0, 0.0),
        Vec3::new(50.0, 0.0, 0.0),
        Vec3::new(50.0, 0.0, 0.0),
    );
    ctf.enable_ground_rules();
    sim.install_ctf(ctf);
    let u = spawn_soldier(&mut sim, 1, Vec3::new(-50.0, 0.0, 0.0));
    sim.tick_ctf(0.1);
    sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(0.0, 0.0, 100.0);
    sim.tick_ctf(400.0);
    assert_eq!(flag0(&sim).carrier(), Some(u));
}

/// A ground flag is picked up on foot only; a space flag still lets a
/// pilot scoop it from 20 m.
#[test]
fn ground_flags_are_picked_up_on_foot_only() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    ground_one_flag(
        &mut sim,
        home,
        Vec3::new(500.0, 0.0, 0.0),
        Vec3::new(-500.0, 0.0, 0.0),
    );
    let v = ground_vehicle(&mut sim, Vec3::new(1.0, 0.0, 0.0));
    let pilot = spawn_soldier(&mut sim, 0, Vec3::new(1.0, 0.0, 0.0));
    assert!(sim.enter_vehicle(pilot, v, 0));
    sim.unit_mut(pilot).unwrap().soldier.pos = home;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "mounted: no pickup");
    sim.exit_vehicle(pilot);
    sim.unit_mut(pilot).unwrap().soldier.pos = home;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(pilot), "on foot: picked up");

    // Space keeps the flyer pickup.
    let mut sim = setup_sim();
    let mut space = CtfState::new_space_one_flag(5, home, home, home);
    space.enable_ground_rules();
    sim.install_ctf(space);
    let v = ground_vehicle(&mut sim, Vec3::new(15.0, 0.0, 0.0));
    let pilot = spawn_soldier(&mut sim, 0, Vec3::new(15.0, 0.0, 0.0));
    assert!(sim.enter_vehicle(pilot, v, 0));
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(pilot));
}

/// A droideka that is rolling up, rolling or unrolling cannot pick up
/// a ground flag; on its legs it can, and then it cannot fold.
#[test]
fn a_rolling_droideka_cannot_pick_up_a_ground_flag() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    ground_one_flag(
        &mut sim,
        home,
        Vec3::new(500.0, 0.0, 0.0),
        Vec3::new(-500.0, 0.0, 0.0),
    );
    let deka = sim
        .spawn(&UnitSpec {
            droideka: Some(std::sync::Arc::new(Default::default())),
            ..UnitSpec::trooper(0, home)
        })
        .unwrap();
    sim.unit_mut(deka).unwrap().soldier.pos = home;
    for state in [
        crate::droideka::IDLE_TO_ROLL,
        crate::droideka::ROLLING,
        crate::droideka::ROLL_TO_IDLE,
    ] {
        sim.unit_mut(deka).unwrap().droideka.as_mut().unwrap().state = state;
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "state {state}");
    }
    sim.unit_mut(deka).unwrap().droideka.as_mut().unwrap().state = crate::droideka::IDLE;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(deka));
    assert!(sim.carries_flag(deka));
}

/// In a LAN ground round a human player inside his spawn
/// invulnerability cannot take a flag (the PS2 PickUp, card GCTF); a
/// bot can, and outside LAN nothing changes.
#[test]
fn a_human_just_spawned_in_a_lan_round_cannot_pick_up_a_ground_flag() {
    for lan in [false, true] {
        let mut sim = setup_sim();
        sim.netplay_rows = lan;
        let home = Vec3::ZERO;
        ground_one_flag(
            &mut sim,
            home,
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-500.0, 0.0, 0.0),
        );
        let man = sim.spawn(&UnitSpec::trooper(0, home)).unwrap();
        sim.unit_mut(man).unwrap().is_player = true;
        sim.unit_mut(man).unwrap().soldier.pos = home;
        sim.tick_ctf(0.1);
        if !lan {
            assert_eq!(flag0(&sim).carrier(), Some(man));
            assert!(sim.ctf.as_ref().unwrap().spawn_guard.is_empty());
            continue;
        }
        assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "inside the guard");
        sim.tick += SPAWN_GUARD_SECS * u64::from(crate::TICK_HZ);
        sim.tick_ctf(0.1);
        assert_eq!(flag0(&sim).carrier(), Some(man), "after the guard");
    }
}

/// A ground flag whose carrier is gone (despawned, a LAN peer left)
/// goes home instead of dropping where it was.
#[test]
fn a_vanished_carrier_sends_the_ground_flag_home() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    ground_one_flag(
        &mut sim,
        home,
        Vec3::new(500.0, 0.0, 0.0),
        Vec3::new(-500.0, 0.0, 0.0),
    );
    let u = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(40.0, 0.0, 0.0);
    sim.tick_ctf(0.1);
    sim.events.clear();
    sim.units[u.index as usize].gen += 1;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
    assert_eq!(flag0(&sim).current_pos, home);
    assert!(sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagReset { flag: 0 })));
    assert!(!sim
        .events
        .iter()
        .any(|e| matches!(e, Event::FlagDropped { .. })));
}

/// Locals (team 2 and up) never pick up a flag.
#[test]
fn locals_never_pick_up_a_flag() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    ground_one_flag(
        &mut sim,
        home,
        Vec3::new(500.0, 0.0, 0.0),
        Vec3::new(-500.0, 0.0, 0.0),
    );
    let jawa = spawn_soldier(&mut sim, 0, home);
    sim.unit_mut(jawa).unwrap().team = 2;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
    let u = spawn_soldier(&mut sim, 1, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
}

/// A capture waits more than 0.3 s after the carrier mounts: an entry
/// sooner than that is spent, and only a new entry scores.
#[test]
fn capture_waits_out_a_mount_change() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    let goal = Vec3::new(200.0, 0.0, 0.0);
    ground_one_flag(&mut sim, home, goal, Vec3::new(-500.0, 0.0, 0.0));
    let u = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    // Board a vehicle outside the region, then drive in 0.2 s later.
    let v = ground_vehicle(&mut sim, Vec3::new(5.0, 0.0, 0.0));
    sim.unit_mut(u).unwrap().soldier.pos = Vec3::new(5.0, 0.0, 0.0);
    assert!(sim.enter_vehicle(u, v, 0));
    sim.tick_ctf(0.1);
    sim.tick_ctf(0.1);
    sim.vehicle_mut(v).unwrap().pos = goal;
    sim.tick_ctf(0.1);
    assert_eq!(
        flag0(&sim).carrier(),
        Some(u),
        "entered 0.2 s after boarding"
    );
    for _ in 0..10 {
        sim.tick_ctf(0.1);
    }
    assert_eq!(
        sim.ctf.as_ref().unwrap().team_points,
        [0, 0],
        "that entry is spent"
    );
    // Out and in again, settled: one capture.
    sim.vehicle_mut(v).unwrap().pos = Vec3::new(5.0, 0.0, 0.0);
    sim.tick_ctf(0.1);
    sim.vehicle_mut(v).unwrap().pos = goal;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).status, FlagStatus::AtHome, "captured");
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
    // On foot from the pickup: no wait.
    let u2 = spawn_soldier(&mut sim, 1, home);
    sim.unit_mut(u).unwrap().alive = false;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u2));
    sim.unit_mut(u2).unwrap().soldier.pos = Vec3::new(-500.0, 0.0, 0.0);
    sim.tick_ctf(0.05);
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 1]);
}

/// A carrier who enters his region too soon after boarding, then gets
/// out and stands there, never scores: a mount change inside is no
/// entry. Walking out and back in scores.
#[test]
fn a_standing_carrier_does_not_score_after_a_dismount() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    let goal = Vec3::new(200.0, 0.0, 0.0);
    ground_one_flag(&mut sim, home, goal, Vec3::new(-500.0, 0.0, 0.0));
    let u = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    // Teleported in with a boarding on the same tick: spent.
    let v = ground_vehicle(&mut sim, goal);
    sim.unit_mut(u).unwrap().soldier.pos = goal;
    assert!(sim.enter_vehicle(u, v, 0));
    sim.tick_ctf(0.1);
    assert!(flag0(&sim).ground.unwrap().inside);
    for _ in 0..10 {
        sim.tick_ctf(0.1);
    }
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [0, 0], "seated");
    // Out of the vehicle, standing in the region.
    sim.exit_vehicle(u);
    sim.unit_mut(u).unwrap().soldier.pos = goal;
    assert!(sim.unit(u).unwrap().mount.is_none());
    for _ in 0..30 {
        sim.tick_ctf(0.1);
    }
    assert_eq!(flag0(&sim).carrier(), Some(u));
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [0, 0], "standing");
    sim.unit_mut(u).unwrap().soldier.pos = goal + Vec3::new(40.0, 0.0, 0.0);
    sim.tick_ctf(0.1);
    assert!(!flag0(&sim).ground.unwrap().inside);
    sim.unit_mut(u).unwrap().soldier.pos = goal;
    sim.tick_ctf(0.1);
    assert_eq!(
        sim.ctf.as_ref().unwrap().team_points,
        [1, 0],
        "walked back in"
    );
}

/// Entering scores once; the carrier state clears with the flag home.
#[test]
fn entering_the_region_scores_once() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    let goal = Vec3::new(200.0, 0.0, 0.0);
    ground_one_flag(&mut sim, home, goal, Vec3::new(-500.0, 0.0, 0.0));
    let u = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    assert!(!flag0(&sim).ground.unwrap().inside);
    sim.unit_mut(u).unwrap().soldier.pos = goal;
    for _ in 0..20 {
        sim.tick_ctf(0.1);
    }
    let captures = sim
        .events
        .iter()
        .filter(|e| matches!(e, Event::FlagCaptured { .. }))
        .count();
    assert_eq!(captures, 1);
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
    assert_eq!(flag0(&sim).status, FlagStatus::AtHome);
    assert!(!flag0(&sim).ground.unwrap().inside, "no carrier, no state");
}

/// 1-flag: a flag picked up inside the picker's own capture region does
/// not score until he walks out and back in.
#[test]
fn a_one_flag_pickup_inside_the_region_needs_a_new_entry() {
    let mut sim = setup_sim();
    let goal = Vec3::new(200.0, 0.0, 0.0);
    ground_one_flag(&mut sim, Vec3::ZERO, goal, Vec3::new(-500.0, 0.0, 0.0));
    // The flag lies dropped in team 0's region.
    {
        let f = &mut sim.ctf.as_mut().unwrap().flags[0];
        f.current_pos = goal;
        f.landed = true;
        f.status = FlagStatus::Dropped {
            timer: 15.0,
            pickup_cooldown: 0.0,
        };
    }
    let u = spawn_soldier(&mut sim, 0, goal);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    assert!(flag0(&sim).ground.unwrap().inside);
    for _ in 0..20 {
        sim.tick_ctf(0.1);
    }
    assert_eq!(
        sim.ctf.as_ref().unwrap().team_points,
        [0, 0],
        "picked up inside"
    );
    sim.unit_mut(u).unwrap().soldier.pos = goal + Vec3::new(40.0, 0.0, 0.0);
    sim.tick_ctf(0.1);
    sim.unit_mut(u).unwrap().soldier.pos = goal;
    sim.tick_ctf(0.1);
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0], "out and in");
}

/// 2-flag: an enemy flag picked up inside the picker's own capture
/// region scores at once (the next tick).
#[test]
fn a_two_flag_pickup_inside_the_region_scores() {
    let mut sim = setup_sim();
    let base0 = Vec3::new(200.0, 0.0, 0.0);
    let base1 = Vec3::new(-200.0, 0.0, 0.0);
    let mut ctf = CtfState::new_two_flag(5, base0, base0, base1, base1);
    ctf.enable_ground_rules();
    sim.install_ctf(ctf);
    // Team 1's flag lies dropped in team 0's base.
    {
        let f = &mut sim.ctf.as_mut().unwrap().flags[1];
        f.current_pos = base0 + Vec3::new(1.0, 0.0, 0.0);
        f.landed = true;
        f.status = FlagStatus::Dropped {
            timer: 15.0,
            pickup_cooldown: 0.0,
        };
    }
    let u = spawn_soldier(&mut sim, 0, base0 + Vec3::new(1.0, 0.0, 0.0));
    sim.tick_ctf(0.1);
    assert_eq!(sim.ctf.as_ref().unwrap().flags[1].carrier(), Some(u));
    sim.tick_ctf(0.1);
    assert_eq!(sim.ctf.as_ref().unwrap().team_points, [1, 0]);
}

/// A dropped ground flag starts 1 m above the carrier and falls to the
/// floor.
#[test]
fn ground_drop_starts_a_metre_up_and_lands() {
    let mut sim = setup_sim();
    sim.heightfield = Some(crate::sim::tests::flat_ground());
    let home = Vec3::ZERO;
    ground_one_flag(
        &mut sim,
        home,
        Vec3::new(500.0, 0.0, 0.0),
        Vec3::new(-500.0, 0.0, 0.0),
    );
    let u = spawn_soldier(&mut sim, 0, home);
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).carrier(), Some(u));
    let at = Vec3::new(10.0, 0.0, 10.0);
    sim.unit_mut(u).unwrap().soldier.pos = at;
    sim.unit_mut(u).unwrap().alive = false;
    sim.tick_ctf(0.1);
    assert_eq!(flag0(&sim).current_pos, at + Vec3::Y);
    assert_eq!(flag0(&sim).vel, Vec3::ZERO);
    assert!(sim.events.iter().any(|e| matches!(
        e,
        Event::FlagDropped { pos, .. } if *pos == at + Vec3::Y
    )));
    for _ in 0..30 {
        sim.tick_ctf(1.0 / 30.0);
    }
    let f = flag0(&sim);
    assert!(f.landed, "on the floor");
    assert_eq!(f.current_pos.y, GROUND_FLAG_CLEARANCE);
    assert!(matches!(f.status, FlagStatus::Dropped { .. }));
}

/// Only a ground-rules carrier is locked.
#[test]
fn carries_flag_names_ground_carriers_only() {
    let mut sim = setup_sim();
    let home = Vec3::ZERO;
    let mut space = CtfState::new_space_one_flag(5, home, home, home);
    let u = spawn_soldier(&mut sim, 0, home);
    space.flags[0].status = FlagStatus::Carried { carrier: u };
    sim.install_ctf(space);
    assert!(!sim.carries_flag(u));
    let mut ground = CtfState::new_ground_one_flag(5, home, home, home);
    ground.enable_ground_rules();
    ground.flags[0].status = FlagStatus::Carried { carrier: u };
    sim.install_ctf(ground);
    assert!(sim.carries_flag(u));
}
