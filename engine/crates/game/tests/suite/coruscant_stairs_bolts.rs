//! Issue #184 on the real bake (data-gated: skipped when the bake is absent):
//! on BF2 Coruscant a rifle bolt fired from the main stairs down the grand
//! hall flies on past the hall's front door instead of stopping in mid-air.
//!
//! The headless trace behind the issue fired rays from every walkable step
//! of `cor1_bldg_grand_hall_mainstair` / `_mainstair_1`. No ordnance body
//! stands in the open across the hall: the few stops away from drawn
//! geometry are against its side walls. Down the hall, the far wall, the
//! front door and the court outside it lie 100 to 200 m from the steps, past
//! the disc rifle's 128 m (160 m/s x 0.8 s). In the playtest build every
//! bolt aimed down the hall's far third therefore ran out of life at the
//! same distance, which reads as a wall. Bolts now fly
//! `core::weapon::BOLT_REACH` (200 m).

use core::collision::HullFilter;
use core::projectile::{Bolt, Hit, Shooter};
use core::sim::{buttons, PadState, Sim};
use core::unit::Controller;
use glam::Vec3;

/// A step of the main stairs by the hall's centre line (the floor under it
/// is 5.76 m up).
const STEP: Vec3 = Vec3::new(4.0, 8.0, -34.7);

struct Hall {
    sim: Sim,
    owner: core::unit::UnitHandle,
    at: Vec3,
}

fn hall() -> Option<Hall> {
    let root = game::assets::baked_root();
    let dir = root.join("bf2_cor1");
    if !dir.join("manifest.ron").is_file() || !root.join("classes/bf2_rep.ron").is_file() {
        eprintln!("SKIP: bf2_cor1 bake absent");
        return None;
    }
    let (scene, _) = game::assets::load_battle_scene(&dir, "con").unwrap();
    let mut sim = Sim::empty(7);
    sim.ground_rules = core::soldier::GroundRules::Bf2;
    sim.heightfield = scene.heightfield();
    scene.install_collision(&mut sim);
    let db = game::roster::load_classdb(&root.join("classes"), "bf2", &["cis", "rep"]).unwrap();
    let roster = game::roster::ClassRoster::build(&db, "rep_inf_ep3_rifleman", 0, None).unwrap();
    let class = roster.register(&mut sim, &mut Vec::new());
    let floor = sim.ground_under(STEP, false);
    assert!(floor > 4.0 && floor < 8.0, "a step of the stairs: {floor}");
    let at = Vec3::new(STEP.x, floor, STEP.z);
    // Yaw 0 faces -z, down the hall.
    let owner = sim
        .spawn(&class.spec(0, at, 0.0, Controller::Player { slot: 0 }, 0, 0))
        .unwrap();
    let wc = sim.unit(owner).unwrap().weapon_class;
    assert_eq!(sim.weapon_classes[wc].name, "rep_weap_inf_rifle");
    Some(Hall { sim, owner, at })
}

/// The rifle's round straight down the hall from eye height on the step:
/// at the disc's 128 m it died in mid-air by the hall's front door, short of
/// the court outside where the fight goes on; now it flies its 200 m.
#[test]
fn the_coruscant_battlefield_is_past_the_disc_rifle_reach() {
    let Some(Hall { sim, owner, at }) = hall() else {
        return;
    };
    let wc = sim.unit(owner).unwrap().weapon_class;
    let rifle = &sim.weapon_classes[wc];
    let natural = rifle
        .ordnance
        .natural_reach
        .expect("a lengthened rifle bolt");
    assert_eq!(natural, 128.0);
    let o = rifle.shot_ordnance();
    let eye = at + Vec3::Y * 1.6;
    let dir = Vec3::new(0.0, -0.005, -1.0).normalize();
    let shooter = Shooter {
        owner,
        team: 0,
        weapon_class: wc,
        is_player: true,
    };
    let fire = |life: f32| {
        Bolt::fire(
            eye,
            dir,
            o.velocity,
            life,
            shooter,
            sim.heightfield.as_ref(),
            None,
            &sim.collision,
            HullFilter::All,
        )
    };
    let before = fire(natural / o.velocity);
    println!("disc reach: {:?} at {}", before.hit, before.end);
    assert_eq!(before.hit, Hit::None, "the disc reach dies in mid-air");
    assert!(
        before.end.z < -155.0,
        "past the hall's front door: {}",
        before.end
    );
    let now = fire(o.life_span);
    let reach = (now.end - eye).length();
    println!("now: {:?} at {:.1} m ({})", now.hit, reach, now.end);
    assert!(reach > core::weapon::BOLT_REACH - 0.5, "{reach}");
}

/// The player's own shot down the hall, through `Sim::step`: it flies past
/// the disc's 128 m and on to its end, met by nothing on the way.
#[test]
fn a_rifle_bolt_from_the_coruscant_stairs_flies_past_the_old_reach() {
    let Some(Hall { mut sim, owner, at }) = hall() else {
        return;
    };
    sim.unit_mut(owner).unwrap().soldier.pitch = -0.02;
    let mut fired = None;
    for _ in 0..30 {
        sim.step(&[PadState {
            buttons: buttons::FIRE,
            ..Default::default()
        }]);
        fired = sim.bolts.iter().find(|b| b.owner == owner).cloned();
        if fired.is_some() {
            break;
        }
    }
    let bolt = fired.expect("the rifle fired");
    let flight = bolt.end - at;
    println!(
        "bolt ends at {} ({:.1} m), {:?}",
        bolt.end,
        flight.length(),
        bolt.hit
    );
    assert!(flight.z < -100.0, "down the hall: {flight}");
    assert!(flight.length() > 150.0, "{} m", flight.length());
    let speed = bolt.vel.length();
    let mut last = bolt.pos;
    for _ in 0..60 {
        sim.step(&[PadState::default()]);
        match sim.bolts.iter().find(|b| b.owner == owner) {
            Some(b) => last = b.pos,
            None => break,
        }
    }
    assert!(sim.bolts.iter().all(|b| b.owner != owner), "the bolt ended");
    assert!(
        last.distance(bolt.end) <= speed * core::TICK_DT + 0.5,
        "it stopped at {last}, short of {}",
        bolt.end
    );
}
