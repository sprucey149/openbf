// Mode-specific commander lines through the constructor CLI and shell
// battles use (VO audit 2026-12-09): the space one-flag mainframe links
// and Kashyyyk Docks' gate panel. Each line name is resolved against the
// map's real baked bank.
use super::*;
use core::sim::PadState;

fn crate_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The battle of `map`'s `mission` file, or None (with a SKIP line) when the
/// bake or the generated mission is absent.
fn walk_for(map: &str, mission: &str, mode: &str) -> Option<WalkSim> {
    let root = crate_dir().join("../../assets_baked");
    let path = crate_dir().join(format!("../../missions/{mission}.ron"));
    if !root.join(map).join("manifest.ron").exists() || !path.exists() {
        eprintln!("SKIP {map}: no bake or no {}", path.display());
        return None;
    }
    let mission = game::mission::MissionDef::load(&path).unwrap();
    let (scene, _) = game::assets::load_battle_scene(&root.join(map), mode).unwrap();
    let setup = BattleSetup {
        seed: 42,
        difficulty: Default::default(),
        spawn: (0.0, 0.0),
        spawn_set: false,
        targets: false,
        ai: Some(0),
        ai_cap: None,
        team_size_pct: None,
        xl: false,
        tickets: 250,
        tickets_set: false,
        ticket_pct: 100,
        time_limit: 0,
        score_limit: 180,
        gc: None,
        space_score_limit: core::sim::DEFAULT_SCORE_LIMIT,
        cheats: Default::default(),
        teams: Some(mission.factions()),
        classes_dir: root.join("classes"),
        mission: Some(mission),
        vehicle: None,
        mission_file: None,
        player_team: 0,
        heroes: Some(core::sim::heroes::HeroRules::default()),
        dlc_heroes: false,
        netplay_rows: false,
        opening_humans: [0; 2],
    };
    Some(make_walk(&scene, &setup).unwrap())
}

/// The station standing for the manifest instance `name`.
fn station(walk: &WalkSim, scene_map: &str, name: &str) -> u16 {
    let root = crate_dir().join("../../assets_baked");
    let manifest = game::assets::load_scene(&root.join(scene_map))
        .unwrap()
        .manifest;
    let instance = manifest
        .instances
        .iter()
        .position(|i| i.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("{name} is no instance")) as u32;
    walk.sim
        .stations
        .iter()
        .position(|s| s.instance == Some(instance))
        .unwrap_or_else(|| panic!("{name} is no station")) as u16
}

/// `name` plays a take of the map's own baked bank.
fn resolves(map: &str, name: &str) -> bool {
    let root = crate_dir().join("../../assets_baked");
    game::sounds::SoundLib::load(&root.join(map))
        .and_then(|mut sl| sl.voice_take(name))
        .is_some()
}

/// Finding 17: a space one-flag round links each side's turrets to its
/// mainframe as its script does, with no Space Assault scoring; destroying
/// the mainframe neutralises the turrets and asks the scripted
/// `xOSMP_obj_20`/`_21` line, which the map's bank plays.
#[test]
fn a_one_flag_mainframe_down_neutralises_its_turrets_and_says_its_line() {
    let Some(mut walk) = walk_for("bf2_spa8", "bf2_spa8_1flag", "1flag") else {
        return;
    };
    assert!(walk.sim.space_assault.is_none(), "no Space Assault scoring");
    assert!(walk.sim.ctf.is_some());
    assert_eq!(walk.sim.space_links.len(), 2, "both sides' links");
    let round = walk.space_round.clone().expect("the scripted lines");
    assert!(round.links_only);
    // The imperial player (team 0) hears his own mainframe go down.
    let imp = station(&walk, "bf2_spa8", "imp_cap1_autodefense");
    walk.sim.kill_station(imp, None);
    walk.step_tick(&[PadState::default()]);
    assert!(walk.sim.space_links[1].disabled);
    assert!(walk.sim.events.iter().any(|e| matches!(
        e,
        core::sim::Event::SpaceLinkChanged {
            kind: 1,
            index: 1,
            up: false
        }
    )));
    let voice = walk.voice.as_ref().unwrap();
    assert!(voice.queue.waiting("IOSMP_obj_21"), "the defender's line");
    for name in [
        "IOSMP_obj_20",
        "IOSMP_obj_21",
        "IOSMP_obj_22",
        "IOSMP_obj_23",
    ] {
        assert!(resolves("bf2_spa8", name), "{name} in the bf2_spa8 bank");
    }
}

/// Finding 23: on Kashyyyk Docks (Conquest), destroying the gate panel runs
/// its script's kill handler: the gate opens and KAS_obj_13 is asked of
/// every player's commander, 2-D; rebuilding it closes the gate again.
#[test]
fn the_kashyyyk_gate_panel_opens_the_gate_and_says_kas_obj_13() {
    let Some(mut walk) = walk_for("bf2_kas2", "bf2_kas2_con", "con") else {
        return;
    };
    assert!(walk.world_events.is_some(), "the gate panel's handlers");
    walk.step_tick(&[PadState::default()]);
    let panel = station(&walk, "bf2_kas2", "gatepanel");
    // ScriptPostLoad's health for the panel.
    assert_eq!(walk.sim.stations[usize::from(panel)].health.max, 1000.0);
    walk.sim.kill_station(panel, None);
    walk.step_tick(&[PadState::default()]);
    let voice = walk.voice.as_ref().unwrap();
    assert_eq!(voice.script_sounds, ["KAS_obj_13"]);
    assert!(resolves("bf2_kas2", "KAS_obj_13"));
    // The handler's SetProperty: a rebuild takes the full 2,200.
    assert_eq!(walk.sim.stations[usize::from(panel)].health.max, 2200.0);
    walk.sim.repair_station(panel, 2200.0);
    walk.step_tick(&[PadState::default()]);
    assert!(!walk.sim.stations[usize::from(panel)].destroyed);
    assert_eq!(walk.sim.stations[usize::from(panel)].health.max, 1000.0);
}
