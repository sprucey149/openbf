use super::*;
use crate::battle::{Battle, BF2_BLEED_TICKETS_PER_SEC};
use crate::cp::{bf2_bleed_rate, tick_domination};
use crate::sim::stations::{Station, StationClass};
use crate::sim::tests::{flat_ground, sphere_cp};
use crate::sim::PadState;
use crate::unit::UnitSpec;
use glam::Vec3;

/// Two capture posts (team 1's and team 0's) and team 0's destroyable post
/// on a station with 100 health; team 0 holds two of three.
fn world() -> (Sim, usize, u16) {
    let mut s = Sim::empty(7);
    s.heightfield = Some(flat_ground());
    s.battle = Battle::new([100, 100]);
    s.add_cp(
        sphere_cp("a", Vec3::new(0.0, 0.0, -200.0), 8.0, false),
        Some(0),
    );
    s.add_cp(
        sphere_cp("b", Vec3::new(200.0, 0.0, -200.0), 8.0, false),
        Some(1),
    );
    let at = Vec3::new(100.0, 0.0, 100.0);
    let mut def = sphere_cp("shield", at, 8.0, false);
    def.value_bleed = 30;
    let ci = s.add_cp(def, Some(0));
    s.cps[ci].destroyable = true;
    s.cps[ci].capturable = false;
    s.cps[ci].kill_region = Some(crate::region::Region::sphere(at, 12.0));
    let mut class = StationClass::soldier("gen", 0.0, 0.0, 0);
    class.max_health = 100.0;
    let c = s.add_station_class(class);
    let mut st = Station::new(c, at, 0.0);
    st.health = crate::weapon::Health::new(100.0, crate::weapon::HealthType::Building);
    st.team = Some(0);
    s.stations.push(st);
    assert!(s.link_destroyable_post(ci, 0));
    (s, ci, 0)
}

fn destroyed(s: &Sim) -> Vec<(u32, Option<u8>, Option<UnitHandle>)> {
    s.events
        .iter()
        .filter_map(|e| match *e {
            Event::PostDestroyed { cp, owner, killer } => Some((cp, owner, killer)),
            _ => None,
        })
        .collect()
}

#[test]
fn killing_the_building_kills_the_post_once_and_drops_it_from_bleed() {
    let (mut s, ci, st) = world();
    // Team 0 holds 10 + 30 of 50: team 1 bleeds.
    assert_eq!(bf2_bleed_rate(&s.cps, 1), BF2_BLEED_TICKETS_PER_SEC);
    assert!(s.cps[ci].spawnable_by(0));
    let killer = s
        .spawn(&UnitSpec::trooper(1, Vec3::new(300.0, 0.0, 300.0)))
        .unwrap();
    s.kill_station(st, Some(killer));
    assert!(s.cps[ci].killed);
    assert_eq!(destroyed(&s), vec![(ci as u32, Some(0), Some(killer))]);
    // The post keeps its team, spawns nobody and is out of the bleed: 10 of
    // 20 is no strict majority for either side.
    assert_eq!(s.cps[ci].owner, Some(0));
    assert!(!s.cps[ci].spawnable_by(0));
    assert_eq!(bf2_bleed_rate(&s.cps, 1), 0.0);
    assert_eq!(bf2_bleed_rate(&s.cps, 0), 0.0);
    // A second kill (already a wreck) raises nothing.
    s.events.clear();
    s.kill_station(st, Some(killer));
    s.post_station_died(st, Some(killer));
    assert!(destroyed(&s).is_empty());
}

#[test]
fn a_standing_destroyable_post_counts_for_domination_and_a_dead_one_does_not() {
    let (mut s, ci, st) = world();
    s.cps[1].owner = Some(1);
    s.cps[0].owner = Some(1);
    let mut state = None;
    // Team 1 holds both capture posts; the standing shield is team 0's.
    assert_eq!(tick_domination(&s.cps, &mut state, 1.0, 2), None);
    assert_eq!(state, None);
    s.kill_station(st, None);
    assert!(s.cps[ci].killed);
    tick_domination(&s.cps, &mut state, 1.0, 2);
    assert_eq!(state.map(|(t, _)| t), Some(1));
    // Rebuilt, it blocks domination again, except once its owner is at its
    // last reinforcements (the endgame).
    s.cps[ci].killed = false;
    tick_domination(&s.cps, &mut state, 1.0, 2);
    assert_eq!(state, None);
    crate::cp::tick_domination_endgame(&s.cps, &mut state, 1.0, 2, [false, true]);
    assert_eq!(state, None, "the other army's endgame changes nothing");
    crate::cp::tick_domination_endgame(&s.cps, &mut state, 1.0, 2, [true, false]);
    assert_eq!(state.map(|(t, _)| t), Some(1));
    // Every post dead: nobody dominates.
    for c in &mut s.cps {
        c.killed = true;
    }
    tick_domination(&s.cps, &mut state, 1.0, 2);
    assert_eq!(state, None);
}

#[test]
fn the_kill_region_kills_everyone_inside_with_no_killer_a_ticket_each() {
    let (mut s, ci, st) = world();
    let at = s.cps[ci].def.pos;
    let inside: Vec<_> = (0..3)
        .map(|k| {
            let team = (k % 2) as u8;
            s.spawn(&UnitSpec::trooper(team, at + Vec3::new(k as f32, 0.0, 0.0)))
                .unwrap()
        })
        .collect();
    let outside = s
        .spawn(&UnitSpec::trooper(0, at + Vec3::new(40.0, 0.0, 0.0)))
        .unwrap();
    let tickets = [s.battle.teams[0].tickets(), s.battle.teams[1].tickets()];
    let killer = s
        .spawn(&UnitSpec::trooper(1, Vec3::new(300.0, 0.0, 300.0)))
        .unwrap();
    s.kill_station(st, Some(killer));
    for h in &inside {
        assert!(!s.units[h.index as usize].alive);
    }
    assert!(s.units[outside.index as usize].alive);
    // Units 0 and 2 are team 0's, unit 1 team 1's: one ticket per death.
    assert_eq!(s.battle.teams[0].tickets(), tickets[0] - 2);
    assert_eq!(s.battle.teams[1].tickets(), tickets[1] - 1);
    // No killer credit: the region deaths are environment deaths.
    assert_eq!(s.units[killer.index as usize].kills, 0);
    let env = s
        .events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::EnvDeath {
                    cause: DeathCause::DeathRegion,
                    ..
                }
            )
        })
        .count();
    assert_eq!(env, 3);
    let kills = s
        .events
        .iter()
        .filter(|e| matches!(e, Event::Kill { .. }))
        .count();
    assert_eq!(kills, 0);
}

#[test]
fn a_rebuild_to_full_revives_the_post() {
    let (mut s, ci, st) = world();
    s.kill_station(st, None);
    assert!(s.cps[ci].killed);
    let fixer = s
        .spawn(&UnitSpec::trooper(0, Vec3::new(300.0, 0.0, 300.0)))
        .unwrap();
    s.events.clear();
    s.repair_station_by(st, 60.0, Some(fixer));
    assert!(s.cps[ci].killed, "half rebuilt: still down");
    s.repair_station_by(st, 60.0, Some(fixer));
    assert!(!s.cps[ci].killed);
    assert!(s.cps[ci].spawnable_by(0));
    let rebuilt: Vec<_> = s
        .events
        .iter()
        .filter_map(|e| match *e {
            Event::PostRebuilt { cp, by } => Some((cp, by)),
            _ => None,
        })
        .collect();
    assert_eq!(rebuilt, vec![(ci as u32, Some(fixer))]);
    // A scripted respawn revives it too.
    s.kill_station(st, None);
    s.respawn_station(st);
    assert!(!s.cps[ci].killed);
}

#[test]
fn a_post_with_no_link_or_a_plain_station_is_untouched() {
    let (mut s, ci, st) = world();
    s.cps[ci].station = None;
    s.kill_station(st, None);
    assert!(!s.cps[ci].killed);
    assert!(destroyed(&s).is_empty());
}

/// The hash eats nothing new while the post stands: the setup-only fields
/// are not hashed, and `killed` only once it is set.
#[test]
fn the_hash_is_unchanged_until_the_post_is_killed() {
    let (mut a, ci, st) = world();
    let (mut b, _, _) = world();
    b.cps[ci].destroyable = false;
    b.cps[ci].station = None;
    b.cps[ci].kill_region = None;
    for _ in 0..30 {
        a.step(&[PadState::default()]);
        b.step(&[PadState::default()]);
    }
    assert_eq!(a.hash(), b.hash());
    a.kill_station(st, None);
    b.stations[usize::from(st)].health.cur = 0.0;
    b.kill_station(st, None);
    assert_ne!(a.hash(), b.hash(), "a killed post hashes its flag");
}

/// Packet 2 (D7): [`world`] with the station's sphere set and every post but the
/// destroyable one team 1's, so team 1's only enemy post to draw is the shield.
fn fight_world() -> (Sim, usize, u16) {
    let (mut s, ci, st) = world();
    s.cps[0].owner = Some(1);
    s.ground_rules = crate::soldier::GroundRules::Bf2;
    let at = s.cps[ci].def.pos;
    let station = &mut s.stations[usize::from(st)];
    station.sphere_centre = at + Vec3::Y * 2.0;
    station.sphere_radius = 4.0;
    station.instance = Some(77);
    // The building's body, which the bolts strike.
    let mut body = crate::collision::Body::new(
        glam::Mat4::from_translation(at + Vec3::Y * 2.0),
        crate::collision::Shape::Box {
            half: Vec3::new(3.0, 2.0, 3.0),
        },
    );
    body.instance = Some(77);
    s.collision.push_body(body);
    s.collision.bind_station(77, st);
    s.collision.rebuild_broadphase();
    s.weapon_classes[0].ordnance.max_damage = 20.0;
    s.weapon_classes[0].ordnance.scales[crate::weapon::HealthType::Building as usize] = 1.0;
    (s, ci, st)
}

fn hits_by(s: &Sim, st: u16, who: UnitHandle) -> bool {
    s.events.iter().any(|e| {
        matches!(e, Event::StationDamaged { station, attacker: Some(a) } if *station == st && *a == who)
    })
}

#[test]
fn an_attacker_drawn_to_a_destroyable_post_shoots_its_building_down() {
    let (mut s, ci, st) = fight_world();
    let at = s.cps[ci].def.pos;
    let bot = s
        .spawn(&crate::sim::tests::ai(
            1,
            at + Vec3::new(0.0, 0.0, 25.0),
            0.0,
        ))
        .unwrap();
    let mut hit = false;
    for _ in 0..30 * crate::TICK_HZ {
        s.step(&[]);
        hit |= hits_by(&s, st, bot);
        if s.cps[ci].killed {
            break;
        }
    }
    assert_eq!(
        s.commander[1].of(bot.index),
        Some(crate::commander::Objective::Attack(ci as u32)),
        "the draw sends it at the post"
    );
    assert!(hit, "it shot the building");
    assert!(s.cps[ci].killed, "and brought it down");
}

#[test]
fn a_seated_ground_unit_targets_the_building_and_a_flyer_and_a_bystander_do_not() {
    use crate::vehicle::{SeatKind, VehicleKind, VehicleSpec};
    let (mut s, ci, st) = fight_world();
    let at = s.cps[ci].def.pos;
    let spawn = |s: &mut Sim, kind| {
        s.spawn_vehicle(&VehicleSpec {
            kind,
            class: 0,
            home_team: Some(1),
            neutral_when_empty: false,
            spawn_pad: None,
            pos: at + Vec3::new(0.0, 0.0, 40.0),
            yaw: 0.0,
            max_health: 1000.0,
            health_type: crate::weapon::HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        })
    };
    let walker = spawn(&mut s, VehicleKind::Walker);
    let flyer = spawn(&mut s, VehicleKind::Flyer);
    let pilot = s
        .spawn(&crate::sim::tests::ai(
            1,
            at + Vec3::new(0.0, 0.0, 40.0),
            0.0,
        ))
        .unwrap();
    let flier = s
        .spawn(&crate::sim::tests::ai(
            1,
            at + Vec3::new(5.0, 0.0, 40.0),
            0.0,
        ))
        .unwrap();
    let walker_pilot = s.seat_unit(pilot, walker, 0);
    let flyer_pilot = s.seat_unit(flier, flyer, 0);
    assert!(walker_pilot && flyer_pilot);
    let u = s.unit(pilot).unwrap();
    assert_eq!(
        crate::perception::objective_stations(&s, pilot, u),
        vec![st]
    );
    let u = s.unit(flier).unwrap();
    assert!(crate::perception::objective_stations(&s, flier, u).is_empty());
    // On foot with no draw yet: nothing.
    let walker_on_foot = s
        .spawn(&crate::sim::tests::ai(
            1,
            at + Vec3::new(0.0, 0.0, 30.0),
            0.0,
        ))
        .unwrap();
    let u = s.unit(walker_on_foot).unwrap();
    assert!(crate::perception::objective_stations(&s, walker_on_foot, u).is_empty());
    // A friendly or a fallen post is no target.
    let defender = s
        .spawn(&crate::sim::tests::ai(
            0,
            at + Vec3::new(0.0, 0.0, 30.0),
            0.0,
        ))
        .unwrap();
    let u = s.unit(defender).unwrap();
    assert!(crate::perception::objective_stations(&s, defender, u).is_empty());
    s.kill_station(st, None);
    let u = s.unit(pilot).unwrap();
    assert!(crate::perception::objective_stations(&s, pilot, u).is_empty());
}

#[test]
fn an_engineer_near_a_destroyed_friendly_post_rebuilds_it() {
    let (mut s, ci, st) = world();
    let mut cutter = crate::weapon::WeaponClass {
        name: "fusioncutter".into(),
        repair: Some(crate::weapon::Repair { health: [200.0; 8] }),
        target_team: 6,
        lock_on_range: 4.0,
        lock_on_angle: 90.0 * crate::weapon::DEG,
        shot_delay: [0.5; 2],
        heat_per_shot: 0.06,
        ..crate::weapon::WeaponClass::default()
    };
    cutter.name = "fusioncutter".into();
    s.weapon_classes.push(cutter);
    let class = s.weapon_classes.len() - 1;
    let at = s.cps[ci].def.pos;
    {
        let station = &mut s.stations[usize::from(st)];
        station.sphere_centre = at + Vec3::Y;
        station.sphere_radius = 2.0;
    }
    s.kill_station(st, None);
    assert!(s.cps[ci].killed);
    let eng = s
        .spawn(&UnitSpec {
            weapon_class: class,
            ..crate::sim::tests::ai(0, at + Vec3::new(0.0, 0.0, 30.0), 0.0)
        })
        .unwrap();
    let mut rebuilt = false;
    for _ in 0..60 * crate::TICK_HZ {
        s.step(&[]);
        rebuilt |= s.events.iter().any(
            |e| matches!(e, Event::PostRebuilt { cp, by } if *cp == ci as u32 && *by == Some(eng)),
        );
        if rebuilt {
            break;
        }
    }
    assert!(rebuilt, "the engineer rebuilt it");
    assert!(!s.cps[ci].killed);
}

/// Packet 3: the endgame (a side at its last reinforcements) leaves a
/// standing enemy destroyable post out of the draw, so attackers hunt the
/// last defenders instead of shooting a building that never changes hands.
#[test]
fn in_the_endgame_attackers_hunt_instead_of_shooting_the_post() {
    let (mut s, ci, _) = fight_world();
    let at = s.cps[ci].def.pos;
    let bot = s
        .spawn(&crate::sim::tests::ai(
            1,
            at + Vec3::new(0.0, 0.0, 25.0),
            0.0,
        ))
        .unwrap();
    for _ in 0..3 * crate::TICK_HZ {
        s.step(&[]);
    }
    assert_eq!(
        s.commander[1].of(bot.index),
        Some(crate::commander::Objective::Attack(ci as u32))
    );
    s.battle.teams[0].reinforcements = crate::ai::HOLD_ENDGAME as f32;
    for _ in 0..3 * crate::TICK_HZ {
        s.step(&[]);
    }
    assert_eq!(
        s.commander[1].of(bot.index),
        Some(crate::commander::Objective::Hunt),
        "the kept attack is drawn again and hunts"
    );
}

/// Packet 3 (D2): a cutter carrier of the owner's team, well out of the fix
/// reach, is sent back to the fallen post and rebuilds it; one without a
/// cutter is not.
#[test]
fn the_commander_sends_an_engineer_back_to_rebuild_a_fallen_post() {
    let (mut s, ci, st) = world();
    s.weapon_classes.push(crate::weapon::WeaponClass {
        name: "fusioncutter".into(),
        repair: Some(crate::weapon::Repair { health: [200.0; 8] }),
        target_team: 6,
        lock_on_range: 4.0,
        lock_on_angle: 90.0 * crate::weapon::DEG,
        shot_delay: [0.5; 2],
        heat_per_shot: 0.06,
        ..crate::weapon::WeaponClass::default()
    });
    let class = s.weapon_classes.len() - 1;
    let at = s.cps[ci].def.pos;
    {
        let station = &mut s.stations[usize::from(st)];
        station.sphere_centre = at + Vec3::Y;
        station.sphere_radius = 2.0;
    }
    s.kill_station(st, None);
    let far = at + Vec3::new(0.0, 0.0, crate::ai::fix::FIX_REACH + 60.0);
    let eng = s
        .spawn(&UnitSpec {
            weapon_class: class,
            ..crate::sim::tests::ai(0, far, 0.0)
        })
        .unwrap();
    let rifle = s
        .spawn(&crate::sim::tests::ai(0, far + Vec3::X * 3.0, 0.0))
        .unwrap();
    s.step(&[]);
    assert_eq!(
        s.commander[0].of(eng.index),
        Some(crate::commander::Objective::Defend(ci as u32))
    );
    assert_ne!(
        s.commander[0].of(rifle.index),
        Some(crate::commander::Objective::Defend(ci as u32))
    );
    let mut rebuilt = false;
    for _ in 0..120 * crate::TICK_HZ {
        s.step(&[]);
        rebuilt |= s.events.iter().any(
            |e| matches!(e, Event::PostRebuilt { cp, by } if *cp == ci as u32 && *by == Some(eng)),
        );
        if rebuilt {
            break;
        }
    }
    assert!(rebuilt, "the engineer walked back and rebuilt it");
}
