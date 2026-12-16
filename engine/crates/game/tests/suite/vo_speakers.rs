//! Who speaks the unit voice, against the real baked class dbs and map banks
//! (the 2026-12-09 voice audit, findings 4 and 25): a native soldier speaks
//! with its own class (not team 1's), the armies name it by its own
//! `VOUnitType`, and an allied speaker of another team is never thinned as
//! an enemy is. Data-gated: skips without the bakes.

use core::sim::{Call, Event, Sim};
use core::unit::{Controller, UnitHandle};
use game::{
    announce::Commander,
    classdb::ClassDb,
    roster::{ClassRoster, FactionRoster},
    sounds::SoundLib,
    walk::{ClassVisual, TeamTemplate, WalkSim},
};
use glam::Vec3;
use std::path::Path;

/// One class's template, registered in `sim`; its registered class.
fn template(db: &ClassDb, sim: &mut Sim, class: &str) -> (TeamTemplate, core::unit::UnitClass) {
    let roster = FactionRoster {
        faction: class.split('_').next().unwrap().into(),
        classes: vec![ClassRoster::build(db, class, 0, Some(1)).unwrap()],
    };
    let registered = roster.classes[0].register(sim, &mut Vec::new());
    let t = TeamTemplate::from_roster(
        &roster,
        &registered,
        vec![ClassVisual::from_roster(&roster.classes[0])],
    );
    (t, registered)
}

/// A battle of `armies` (team 0, team 1) and the native `native` (sim team
/// 2), the player a team-0 soldier at the origin facing -Z.
fn battle(
    db: &ClassDb,
    bf2: bool,
    armies: [&str; 2],
    native: &str,
) -> (WalkSim, core::unit::UnitClass) {
    let mut sim = Sim::empty(52);
    if bf2 {
        sim.ground_rules = core::soldier::GroundRules::Bf2;
    }
    let (a, ra) = template(db, &mut sim, armies[0]);
    let (b, rb) = template(db, &mut sim, armies[1]);
    let (n, rn) = template(db, &mut sim, native);
    sim.classes = [vec![ra], vec![rb]];
    let floor = core::heightfield::Heightfield {
        size: 2,
        unit: 4000.0,
        offset_x: 2000.0,
        offset_z: 2000.0,
        heights: vec![0.0; 4],
    };
    let mut walk = WalkSim::with_teams(sim, Some(floor), Vec3::ZERO, [a, b], None);
    walk.native_teams.insert(2, n);
    let p = walk.player.index as usize;
    walk.sim.units[p].soldier.pos = Vec3::ZERO;
    walk.sim.units[p].soldier.yaw = 0.0;
    (walk, rn)
}

/// A soldier of `class` on `team`: a native is placed as an army's soldier
/// and moved to its team (no spawn post admits it here).
fn spawn(walk: &mut WalkSim, class: &core::unit::UnitClass, team: u8, pos: Vec3) -> UnitHandle {
    let spec = class.spec(team.min(1), pos, 0.0, Controller::Ai, 0, 2);
    let h = walk.sim.spawn(&spec).expect("spawn");
    let u = &mut walk.sim.units[h.index as usize];
    u.team = team;
    u.spec.team = team;
    h
}

fn army(walk: &mut WalkSim, team: u8, pos: Vec3) -> UnitHandle {
    let class = walk.sim.classes[usize::from(team)][0].clone();
    spawn(walk, &class, team, pos)
}

fn commander(bf2: bool) -> Commander {
    let mut c = Commander::new(
        core::announcer::BattleLines::default(),
        ["cis", "rep"],
        0,
        Vec::new(),
        Vec::new(),
    );
    c.vo = Some(game::vo::Vo::new(11));
    c.bf2_map = bf2;
    c
}

/// `unit` acquires its target `n` times: the names asked.
fn acquired(c: &mut Commander, walk: &WalkSim, unit: UnitHandle, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut sim = walk.sim.clone();
    for _ in 0..n {
        sim.events = vec![Event::Call {
            unit,
            call: Call::Acquired,
        }];
        c.calls(
            &sim,
            walk.rosters(),
            &[(walk.local_slot, walk.player)],
            &walk.vehicle_sounds,
        );
        out.extend(
            std::mem::take(&mut c.calls_asked)
                .into_iter()
                .filter(|a| a.unit == unit.index && a.call != Call::LowHealth)
                .filter_map(|a| a.name),
        );
    }
    out
}

fn bf2() -> Option<(std::path::PathBuf, ClassDb)> {
    let root = game::assets::baked_root();
    if !root.join("bf2_kas2/sounds/sounds.ron").is_file()
        || !root.join("classes/bf2_wok.ron").is_file()
    {
        eprintln!("SKIP: the BF2 Kashyyyk bake is required");
        return None;
    }
    let mut db = game::roster::load_classdb(&root.join("classes"), "bf2", &["cis", "rep"]).unwrap();
    db.load(&root.join("classes/bf2_wok.ron"))
        .expect("bf2_wok.ron");
    Some((root, db))
}

fn has_take(lib: &SoundLib, name: &str) -> bool {
    lib.take_path(name, 0).is_some_and(|p| p.exists())
}

#[test]
fn a_kashyyyk_wookiee_says_its_own_line_and_the_droids_name_it_a_wookiee() {
    let Some((root, db)) = bf2() else { return };
    let lib = SoundLib::load(&root.join("bf2_kas2")).expect("kas2 bank");
    // The CIS rifleman authors no VOSound line on the disc: the rocketeer does.
    let (mut walk, wok) = battle(
        &db,
        true,
        ["cis_inf_rocketeer", "rep_inf_ep3_rifleman"],
        "wok_inf_warrior",
    );
    // The Wookiee 40 m straight ahead of the player, a droid at his side
    // that has it as its target.
    let wookiee = spawn(&mut walk, &wok, 2, Vec3::new(0.0, 0.0, -40.0));
    let droid = army(&mut walk, 0, Vec3::new(5.0, 0.0, 0.0));
    walk.sim.units[droid.index as usize].ai.target = Some(wookiee.into());
    let mut c = commander(true);
    let said = acquired(&mut c, &walk, droid, 40);
    assert!(!said.is_empty());
    for n in &said {
        assert!(
            n.starts_with("cis") && n.ends_with("_AcquiredTarget_VOUnitNum2"),
            "{n}"
        );
        assert!(has_take(&lib, n), "{n}");
    }
    println!("vo_speakers droid_names_wookiee {:?}", said[0]);
    // The Wookiee's own line, not a droid's: 10 m from the player.
    walk.sim.units[wookiee.index as usize].soldier.pos = Vec3::new(10.0, 0.0, 0.0);
    walk.sim.units[wookiee.index as usize].ai.target = Some(droid.into());
    let said = acquired(&mut c, &walk, wookiee, 40);
    assert!(!said.is_empty());
    for n in &said {
        assert_eq!(n, "wok1_inf_chatter_AcquiredTarget");
        assert!(has_take(&lib, n), "{n}");
    }
    println!("vo_speakers wookiee_own_line {:?}", said[0]);
}

#[test]
fn an_allied_native_speaks_unthinned_and_a_hostile_one_31_in_101() {
    let Some((_, db)) = bf2() else { return };
    let (mut walk, wok) = battle(
        &db,
        true,
        ["rep_inf_ep3_rifleman", "cis_inf_rifleman"],
        "wok_inf_warrior",
    );
    let wookiee = spawn(&mut walk, &wok, 2, Vec3::new(10.0, 0.0, 0.0));
    let droid = army(&mut walk, 1, Vec3::new(0.0, 0.0, -60.0));
    walk.sim.units[wookiee.index as usize].ai.target = Some(droid.into());
    let n = 600;
    // Kashyyyk's relations: the Wookiees and the clones are friends.
    walk.sim.set_team_relation(2, 0, true);
    walk.sim.set_team_relation(0, 2, true);
    let friend = acquired(&mut commander(true), &walk, wookiee, n).len() as f64 / n as f64;
    walk.sim.set_team_relation(2, 0, false);
    walk.sim.set_team_relation(0, 2, false);
    let foe = acquired(&mut commander(true), &walk, wookiee, n).len() as f64 / n as f64;
    println!("vo_speakers allied {friend:.3} hostile {foe:.3}");
    // Kept 71 in 101; a hostile speaker then 31 in 101 of those.
    assert!((friend - 71.0 / 101.0).abs() < 0.07, "{friend}");
    assert!((foe - 71.0 * 31.0 / 101.0 / 101.0).abs() < 0.07, "{foe}");
}

#[test]
fn a_naboo_gungan_calls_and_cries_as_a_gungan() {
    let root = game::assets::baked_root();
    if !root.join("bf1_nab1/sounds/sounds.ron").is_file()
        || !root.join("classes/bf1_gun.ron").is_file()
    {
        eprintln!("SKIP: the BF1 Naboo bake is required");
        return;
    }
    let mut db = game::roster::load_classdb(&root.join("classes"), "bf1", &["cis", "rep"]).unwrap();
    db.load(&root.join("classes/bf1_gun.ron"))
        .expect("bf1_gun.ron");
    let m = game::mission::MissionDef::load(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../missions/bf1_nab1_con_cw.ron"
    )))
    .expect("mission");
    let lib = SoundLib::load_for(&root.join(&m.map), &m).expect("NAB1 bank");
    let (mut walk, gun) = battle(
        &db,
        false,
        ["cis_inf_battledroid", "rep_inf_clone_trooper"],
        "gun_inf_soldier",
    );
    let gungan = spawn(&mut walk, &gun, 2, Vec3::new(10.0, 0.0, 0.0));
    let droid = army(&mut walk, 0, Vec3::new(0.0, 0.0, -30.0));
    walk.sim.units[gungan.index as usize].ai.target = Some(droid.into());
    let mut c = commander(false);
    let said = acquired(&mut c, &walk, gungan, 1);
    assert_eq!(said, ["gungan_chatter_acquired"]);
    // Its low-health voice (it says it while it lives, threshold 1.1), on
    // its own sound handle (`event_sounds::hero_sample_asks`).
    let cry: Vec<String> = game::event_sounds::hero_sample_asks(&walk)
        .iter()
        .filter(|(h, _, _)| h.index == gungan.index)
        .map(|(_, n, _)| n.to_string())
        .filter(|n| n.contains("heartbeat"))
        .collect();
    assert_eq!(cry, ["gungan_chatter_heartbeat"]);
    for n in ["gungan_chatter_acquired", "gungan_chatter_heartbeat"] {
        assert!(lib.take_path(n, 0).is_some_and(|p| p.exists()), "{n}");
    }
    println!("vo_speakers gungan {said:?} {cry:?}");
}
