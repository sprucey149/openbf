use super::*;

fn missions_dir() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"))
}

/// A public checkout has no missions until `cargo xtask pack` generates
/// them from the player's discs: the tests that read them skip.
fn no_missions() -> bool {
    let none = !std::fs::read_dir(missions_dir()).is_ok_and(|mut d| {
        d.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "ron")))
    });
    if none {
        eprintln!("SKIP: no engine/missions/*.ron (cargo xtask pack generates them)");
    }
    none
}

// Pending maintainer decision (2026-11-20): a numeric session Hunt score keeps
// each map's split around that average, rather than applying it to both sides.
#[test]
fn a_hunt_plays_its_per_side_targets_and_a_session_score_keeps_the_split() {
    let base = r#"(map: "x", mode: "hunt", source_game: "bf2", teams: [
        (faction: "rep", units: 8, tickets: 999999),
        (faction: "geo", units: 25, tickets: 999999)],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25)"#;
    let even: MissionDef = ron::from_str(base).unwrap();
    assert_eq!(even.hunt_targets(2, 0), [HUNT_SCORE_LIMIT; 2]);
    assert_eq!(even.hunt_targets(2, 70), [70, 70]);
    let split: MissionDef = ron::from_str(&base.replacen(
        "teams:",
        "hunt_points_to_win: Some(((30, 30), (36, 24), (60, 40), (25, 25))), teams:",
        1,
    ))
    .unwrap();
    assert_eq!(split.hunt_targets(0, 0), [30, 30]);
    assert_eq!(split.hunt_targets(2, 0), [60, 40]);
    assert_eq!(split.hunt_targets(2, 100), [120, 80]);
    assert_eq!(split.hunt_targets(1, 10), [12, 8]);
    assert_eq!(split.hunt_targets(3, 70), [70, 70]);
    // A stale mission's removed balance fields are ignored, not applied.
    let stale: MissionDef = ron::from_str(&base.replacen(
        "teams:",
        "hunt_health_percent: Some(((50, 400), (50, 400), (50, 400), (50, 400))), teams:",
        1,
    ))
    .unwrap();
    assert_eq!(stale.hunt_targets(2, 0), [HUNT_SCORE_LIMIT; 2]);
}

#[test]
fn a_hunt_sets_each_sides_alive_count_and_pool_above_the_disc() {
    let base = r#"(map: "x", mode: "hunt", source_game: "bf2", teams: [
        (faction: "rep", units: 8, tickets: 999999),
        (faction: "geo", units: 25, tickets: 999999)],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25)"#;
    let plain: MissionDef = ron::from_str(base).unwrap();
    assert_eq!(
        plain.hunt_alive(2),
        [8, 16],
        "no rows: the alive-AI cap, within each side's units"
    );
    assert_eq!(plain.hunt_units_at(2), [8, 25], "the disc's units");
    assert_eq!(plain.hunt_skill_at(2), [100, 100]);
    let big: MissionDef = ron::from_str(&base.replacen(
        "teams:",
        "hunt_alive_caps: Some(((24, 24), (24, 26), (40, 32), (0, 48))), \
         hunt_units: Some((30, 30)), \
         hunt_skill_pct: Some(((100, 100), (100, 80), (60, 100), (0, 300))), teams:",
        1,
    ))
    .unwrap();
    assert_eq!(big.hunt_alive(0), [24, 24], "above the disc's 8");
    assert_eq!(big.hunt_alive(1), [24, 26], "one side two more");
    assert_eq!(big.hunt_alive(3), [1, 48], "at least one");
    assert_eq!(big.hunt_alive(9), [1, 48]);
    assert_eq!(big.hunt_units_at(0), [30, 30]);
    assert_eq!(
        big.hunt_units_at(2),
        [40, 32],
        "never below the alive count"
    );
    assert_eq!(big.hunt_units_at(3), [30, 48]);
    assert_eq!(big.hunt_skill_at(1), [100, 80]);
    assert_eq!(big.hunt_skill_at(3), [30, 100], "clamped to 30..=100");
    let round = big.hunt_round(2, 0).unwrap();
    assert_eq!(
        (round.alive, round.units, round.skill_pct),
        ([40, 32], [40, 32], [60, 100])
    );
    assert_eq!(round.targets, [HUNT_SCORE_LIMIT; 2]);
}

#[test]
fn a_conquest_mission_ignores_every_hunt_field() {
    let con: MissionDef = ron::from_str(
        r#"(map: "x", mode: "con", source_game: "bf2",
        hunt_points_to_win: Some(((10, 10), (10, 10), (10, 10), (10, 10))),
        hunt_alive_caps: Some(((40, 40), (40, 40), (40, 40), (40, 40))),
        hunt_units: Some((60, 60)),
        hunt_skill_pct: Some(((10, 10), (10, 10), (10, 10), (10, 10))),
        teams: [
        (faction: "rep", units: 20, tickets: 150),
        (faction: "cis", units: 20, tickets: 150)],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25)"#,
    )
    .unwrap();
    for tier in 0..4 {
        assert_eq!(con.hunt_round(tier, 0), None);
    }
    assert!(con.scene_kills().is_empty());
}

#[test]
fn a_ground_ctf_mission_removes_its_start_kills_and_conquest_does_not() {
    let text = |mode: &str| {
        format!(
            r#"(map: "bf2_tan1", mode: "{mode}", source_game: "bf2",
        killed: ["blastdoor"],
        teams: [
        (faction: "reb", units: 16, tickets: 150),
        (faction: "imp", units: 16, tickets: 150)],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25)"#
        )
    };
    for mode in ["1flag", "ctf"] {
        let m: MissionDef = ron::from_str(&text(mode)).unwrap();
        assert_eq!(m.scene_kills(), ["blastdoor"], "{mode}");
    }
    let con: MissionDef = ron::from_str(&text("con")).unwrap();
    assert!(con.scene_kills().is_empty());

    // The loader's lookup finds the CTF mission file by mode and era.
    let dir = std::env::temp_dir().join(format!("openbf-ctf-kills-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bf2_tan1_1flag.ron"), text("1flag")).unwrap();
    assert_eq!(
        scene_kills(&dir, "bf2_tan1", "1flag", Some(["reb", "imp"]), None),
        ["blastdoor"]
    );
    assert!(scene_kills(&dir, "bf2_tan1", "con", None, None).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn class_load_order_preserves_names_repeats_and_legacy_default() {
    let legacy = r#"(map: "x", mode: "con", source_game: "bf2", teams: [
        (faction: "rep", units: 20, tickets: 150),
        (faction: "cis", units: 20, tickets: 150)],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25)"#;
    let old: MissionDef = ron::from_str(legacy).unwrap();
    assert!(old.class_load_order.is_empty());
    let ordered = legacy.replacen(
        "teams:",
        r#"class_load_order: [(side: "REP", request: "rep_HERO_aalya"),
            (side: "ewk", request: "bank_alias"),
            (side: "REP", request: "rep_HERO_aalya")], teams:"#,
        1,
    );
    let loaded: MissionDef = ron::from_str(&ordered).unwrap();
    assert_eq!(
        loaded
            .class_load_order
            .iter()
            .map(|load| (load.side.as_str(), load.request.as_str()))
            .collect::<Vec<_>>(),
        [
            ("REP", "rep_HERO_aalya"),
            ("ewk", "bank_alias"),
            ("REP", "rep_HERO_aalya")
        ]
    );
    assert!(
        loaded.heroes.is_empty(),
        "loading a class does not field a hero"
    );
}

#[test]
fn every_bf2_mission_keeps_all_loaded_classes_before_roster_filtering() {
    if no_missions() {
        return;
    }
    let mut missions = Vec::new();
    let campaign = missions_dir().join("campaign");
    let paths = std::fs::read_dir(missions_dir())
        .unwrap()
        .chain(std::fs::read_dir(&campaign).into_iter().flatten());
    for path in paths {
        let path = path.unwrap().path();
        if path.extension().is_none_or(|x| x != "ron") {
            continue;
        }
        let m = MissionDef::load(&path).unwrap();
        if m.source_game == "bf2" && m.mode != "ass" && !m.map.contains("spa") {
            missions.push((path, m));
        }
    }
    // 73 Instant Action ground missions (33 Conquest, 17 two-flag CTF,
    // 16 one-flag CTF, 6 Hunt, 1 Hero Assault) plus the 14 ground Rise of
    // the Empire missions in campaign/ (the space ones are excluded above).
    assert_eq!(missions.len(), 87);
    if missions.iter().all(|(_, m)| m.class_load_order.is_empty()) {
        eprintln!("SKIP: all BF2 missions predate SIDE load-order metadata; regenerate missions");
        return;
    }
    let mut heroes = 0;
    for (path, m) in &missions {
        assert!(
            m.class_load_order.len() > m.heroes.len(),
            "{}: incomplete SIDE load-order metadata",
            path.display()
        );
        for (_, hero) in &m.heroes {
            heroes += 1;
            assert!(
                m.class_load_order
                    .iter()
                    .any(|load| load.request.eq_ignore_ascii_case(hero)),
                "{}: missing loaded hero {hero}",
                path.display()
            );
        }
    }
    // Two per Conquest and CTF mission, 132, and the campaign's own 8.
    assert_eq!(heroes, 140);
    let cw = MissionDef::load(&missions_dir().join("tat2_con_cw.ron")).unwrap();
    let at = |name: &str| {
        cw.class_load_order
            .iter()
            .position(|load| load.request == name)
            .unwrap()
    };
    assert!(at("rep_inf_ep3_rocketeer") < at("rep_inf_ep3_rifleman"));
    assert!(at("rep_hero_obiwan") < at("cis_hero_darthmaul"));
    assert_eq!(cw.class_load_order[at("rep_hero_obiwan")].side, "rep");
    assert_eq!(cw.class_load_order[at("cis_hero_darthmaul")].side, "cis");
}

#[test]
fn local_teams_keep_the_script_team_and_full_roster() {
    let base = r#"(map: "x", mode: "con", source_game: "bf2", teams: [],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25,"#;
    let current: MissionDef = ron::from_str(&format!(
        r#"{base} local_teams: [(team: 4, units: 3, classes: [
            ("first", 2, None), ("second", 1, Some(2)),
        ])], local_team_relations: [(4, 1, true), (2, 4, false)])"#
    ))
    .unwrap();
    assert_eq!(
        current.local_teams,
        [LocalTeamDef {
            team: 4,
            units: 3,
            classes: vec![("first".into(), 2, None), ("second".into(), 1, Some(2))],
        }]
    );

    assert_eq!(current.local_team_relations, [(4, 1, true), (2, 4, false)]);
}

fn cp(name: &str) -> core::cp::CpDef {
    core::cp::CpDef {
        name: name.into(),
        pos: glam::Vec3::ZERO,
        capture: core::region::Region::sphere(glam::Vec3::ZERO, 6.0),
        control: None,
        value_bleed: 10,
        value_atk: [10; 2],
        value_def: [10; 2],
        spawn_nodes: Vec::new(),
        capture_time: 10.0,
        neutralize_time: 12.0,
    }
}

/// Card MAIS: the script's AI settings reach the sim - the view
/// multiplier clamped as BF2 clamps it, Lua team `t` as port team
/// `t - 1`, a capture ban on its post by name (any case) and team; a
/// mission that sets none leaves every engine default.
#[test]
fn the_missions_ai_settings_reach_the_sim() {
    let ron = r#"(map: "x", mode: "con", source_game: "bf2", teams: [
        (faction: "all", units: 20, tickets: 150), (faction: "imp", units: 20, tickets: 150)],
        ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25,
        ai: (view_mult: Some(0.35), aggressiveness: [(1, 1.0), (2, 0.7)],
             snipe_suitability: Some(30.0), no_capture: [("CP2", 2), ("cp9", 1)]))"#;
    let m: MissionDef = ron::from_str(ron).expect("parses");
    let mut sim = core::sim::Sim::empty(1);
    sim.add_cp(cp("cp1"), None);
    sim.add_cp(cp("cp2"), None);
    assert_eq!(m.apply_ai(&mut sim), 1, "cp9 is no post here");
    let ai = sim.mission_ai;
    assert_eq!(ai.view_mult, 0.35);
    assert_eq!(ai.aggressiveness, [1.0, 0.7]);
    assert_eq!(ai.snipe_suitability, 30.0);
    assert_eq!(sim.cps[0].ai_capture_ban, 0);
    assert!(sim.cps[1].ai_no_capture(1) && !sim.cps[1].ai_no_capture(0));
    // BF2's clamps.
    let mut far = m.clone();
    far.ai.view_mult = Some(3.0);
    far.ai.snipe_suitability = Some(500.0);
    far.apply_ai(&mut sim);
    assert_eq!(sim.mission_ai.view_mult, 1.0);
    assert_eq!(sim.mission_ai.snipe_suitability, 100.0);
    // None set: the defaults, whatever was there.
    let mut none = m.clone();
    none.ai = AiSettings::default();
    none.apply_ai(&mut sim);
    assert_eq!(sim.mission_ai, core::sim::MissionAi::default());
    // The three retained retail Kamino script dumps set the flag to
    // zero. Loading another mission must also restore the default.
    for (map, allow) in [
        ("bf1_kam1", false),
        ("bf2_kam1", false),
        ("bf2_geo1", true),
        ("tat1", true),
    ] {
        none.map = map.into();
        none.apply_ai(&mut sim);
        assert_eq!(sim.mission_ai.allow_blind_jet_jumps, allow, "{map}");
    }
}

/// Card MAIS: the shipped missions carry the PS2 scripts' AI settings
/// (`scripts/gen_missions.py`, from the bytecode): fog on Dagobah and
/// Felucia, Endor's slower Imperials in both games, the indoor maps'
/// snipe distance, BF2 Naboo's locals barred from every post.
#[test]
fn shipped_missions_carry_their_ai_settings() {
    if no_missions() {
        return;
    }
    let load = |n: &str| MissionDef::load(&missions_dir().join(n)).expect(n);
    for (n, v) in [
        ("bf2_dag1_con.ron", 0.35),
        ("bf2_dag1_con_cw.ron", 0.35),
        ("bf2_fel1_con.ron", 0.65),
        ("bf2_fel1_con_cw.ron", 0.65),
    ] {
        assert_eq!(load(n).ai.view_mult, Some(v), "{n}");
    }
    assert_eq!(
        load("bf2_end1_con.ron").ai.aggressiveness,
        [(1, 1.0), (2, 0.7)]
    );
    assert_eq!(
        load("bf1_end1_con.ron").ai.aggressiveness,
        [(1, 1.0), (2, 0.7)]
    );
    for n in [
        "bf2_cor1_con.ron",
        "bf2_tan1_con_cw.ron",
        "bf2_tat3_con.ron",
    ] {
        assert_eq!(load(n).ai.snipe_suitability, Some(30.0), "{n}");
    }
    let nab = load("bf2_nab2_con.ron").ai.no_capture;
    assert_eq!(nab.len(), 6);
    assert!(nab.iter().all(|(_, t)| *t == 3));
    assert_eq!(load("bf2_kas2_con.ron").ai, AiSettings::default());
}

/// The two original v0 missions still carry the RE'd numbers after the
/// generator took them over. Both files changed identity slightly:
/// `tat1_con.ron` is now BF1 `tat1i` (the GCW era of Dune Sea; the CW
/// era is `tat1_con_cw.ron`) and its teams are in MISSION-team order, so
/// team 1 is the attacking Empire, not the Alliance. `tat2_con.ron` is
/// likewise BF2 `tat2g_con`, with `tat2_con_cw.ron` holding the
/// `tat2c_con` numbers re-tickets-spawn.md §1.5–1.6 quotes.
#[test]
fn shipped_missions_parse() {
    if no_missions() {
        return;
    }
    let dir = missions_dir();
    let t1 = MissionDef::load(&dir.join("tat1_con.ron")).expect("tat1_con");
    assert_eq!((t1.map.as_str(), t1.source_game.as_str()), ("tat1", "bf1"));
    assert_eq!(t1.era.as_deref(), Some("gcw"));
    assert_eq!(t1.factions(), ["imp".to_string(), "all".to_string()]);
    assert_eq!(t1.tickets(), [250, 250]);
    assert_eq!(t1.ai_alive_cap, 25, "BF1 has no cap below the member pool");
    assert_eq!(t1.initial_ai(0, true), 24);
    assert_eq!(t1.initial_ai(1, false), 25);
    assert_eq!(t1.death_regions, ["Sarlac01"]);
    assert_eq!(t1.attacking_team, Some(1));

    let cw = MissionDef::load(&dir.join("tat1_con_cw.ron")).expect("tat1_con_cw");
    assert_eq!(cw.factions(), ["rep".to_string(), "cis".to_string()]);
    assert_eq!(cw.tickets(), [250, 250]);

    let t2 = MissionDef::load(&dir.join("tat2_con.ron")).expect("tat2_con");
    assert_eq!(t2.tickets(), [150, 150]);
    assert_eq!(t2.ai_alive_cap, 16);
    assert_eq!(t2.initial_ai(0, true), 16, "capped by NumBots");
    assert_eq!(t2.spawn_delay, 10.0);
    let t2cw = MissionDef::load(&dir.join("tat2_con_cw.ron")).expect("tat2_con_cw");
    assert_eq!(t2cw.factions(), ["rep".to_string(), "cis".to_string()]);
    assert_eq!(
        (t2cw.teams[0].units, t2cw.tickets()[0], t2cw.ai_alive_cap),
        (20, 150, 16),
        "tat2c_con, the mission re-tickets-spawn.md §1.6 works its \
         reference vectors from"
    );
}

/// The per-team class MIX reaches the RON in the script's own order, with
/// the counts the bytecode carries (D1): BF1 `AddUnitClass` (count, no
/// max), BF2 `SetupTeams` slots (min and max).
#[test]
fn team_class_mixes_come_through_in_mission_order() {
    if no_missions() {
        return;
    }
    let dir = missions_dir();
    let t1 = MissionDef::load(&dir.join("tat1_con.ron")).expect("tat1_con");
    // tat1i: team 2 is the Alliance, five AddUnitClass calls in order.
    assert_eq!(t1.factions()[1], "all");
    assert_eq!(
        t1.teams[1].classes,
        vec![
            ("all_inf_soldierdesert".to_string(), 11, None),
            ("all_inf_vanguard".to_string(), 3, None),
            ("all_inf_pilot".to_string(), 4, None),
            ("all_inf_marksman".to_string(), 4, None),
            ("all_inf_smuggler".to_string(), 1, None),
        ]
    );
    // The counts are MINIMUMS: 23 of a member pool of 25.
    assert_eq!(t1.teams[1].classes.iter().map(|c| c.1).sum::<u32>(), 23);
    assert_eq!(t1.teams[1].units, 25);
    assert_eq!(t1.teams[0].classes.len(), 5, "the Empire's five");

    // kam1c_con: SetupTeams slot order with min AND max.
    let k = MissionDef::load(&dir.join("bf2_kam1_con_cw.ron")).expect("kam1_con_cw");
    assert_eq!(k.factions()[1], "rep");
    assert_eq!(
        k.teams[1].classes,
        vec![
            ("rep_inf_ep3_rifleman".to_string(), 9, Some(25)),
            ("rep_inf_ep3_rocketeer".to_string(), 1, Some(4)),
            ("rep_inf_ep3_engineer".to_string(), 1, Some(4)),
            ("rep_inf_ep3_sniper".to_string(), 1, Some(4)),
            ("rep_inf_ep3_officer".to_string(), 1, Some(4)),
            ("rep_inf_ep3_jettrooper".to_string(), 1, Some(4)),
        ]
    );
    assert_eq!(k.teams[1].classes.iter().map(|c| c.1).sum::<u32>(), 14);
    assert_eq!(k.teams[1].units, 20);
    // The bytecode spells the CIS classes "CIS_inf_rifleman"; the
    // generator lowercases on the way out.
    assert_eq!(k.teams[0].classes[0].0, "cis_inf_rifleman");
    assert_eq!(k.teams[0].classes[5].0, "cis_inf_droideka");
}

/// Card ERAM, acceptance 1: over every map and every ordered pair of the
/// four armies, a pair that is one of the map's missions' own (either
/// order) loads that mission with the first army on its own team there;
/// any other pair loads the map's default mission with the player on
/// team 0, as before the card.
#[test]
fn the_mission_whose_pair_was_picked_is_loaded() {
    if no_missions() {
        return;
    }
    const ARMIES: [&str; 4] = ["all", "imp", "rep", "cis"];
    let mut maps: Vec<String> = std::fs::read_dir(missions_dir())
        .unwrap()
        .filter_map(|e| {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            n.strip_suffix("_con.ron").map(str::to_owned)
        })
        .collect();
    maps.sort();
    let mut mission_count = maps.len();
    let (mut cw, mut gcw, mut cross, mut seat1) = (0, 0, 0, 0);
    for map in &maps {
        let default = MissionDef::load(&missions_dir().join(format!("{map}_con.ron"))).unwrap();
        let other = MissionDef::load(&missions_dir().join(format!("{map}_con_cw.ron"))).ok();
        mission_count += usize::from(other.is_some());
        for a in ARMIES {
            for b in ARMIES {
                let p = pick(missions_dir(), map, "con", [a, b]).unwrap();
                let name = p.path.file_name().unwrap().to_string_lossy().into_owned();
                let own = [Some(&default), other.as_ref()]
                    .into_iter()
                    .flatten()
                    .find(|m| {
                        let f = m.factions();
                        a != b && [a, b].iter().all(|x| f.iter().any(|y| y == x))
                    });
                match own {
                    Some(m) => {
                        assert!(p.own, "{map} {a} v {b}");
                        assert_eq!(p.mission.factions(), m.factions(), "{map} {a} v {b}");
                        assert_eq!(p.mission.era, m.era, "{map} {a} v {b}");
                        // The player's army is on its own team.
                        assert_eq!(
                            p.mission.teams[usize::from(p.player_team)].faction,
                            a,
                            "{map} {a} v {b}"
                        );
                        seat1 += usize::from(p.player_team == 1);
                        if name.ends_with("_con_cw.ron") {
                            cw += 1;
                        } else {
                            gcw += 1;
                        }
                    }
                    None => {
                        assert!(!p.own, "{map} {a} v {b}");
                        assert_eq!(name, format!("{map}_con.ron"));
                        assert_eq!(p.player_team, 0);
                        cross += 1;
                    }
                }
            }
        }
    }
    println!(
        "ERAM pick: {} maps x 16 pairs: {cw} load _con_cw.ron, {gcw} the default as its own \
         pair, {cross} the default as a cross-era pair; player on team 1 in {seat1}",
        maps.len()
    );
    assert_eq!(cw, (mission_count - maps.len()) * 2);
    assert_eq!(gcw, maps.len() * 2);
    assert_eq!(cw + gcw + cross, maps.len() * 16);
    assert_eq!(seat1, mission_count);
    assert!(pick(missions_dir(), "bf1_nomap", "con", ["all", "imp"]).is_none());
}

/// Every mission RON in the directory parses, names a plausible map/era,
/// and passes `load`'s validation. This is the referee for the generator:
/// a malformed emit fails here rather than at map-load time.
#[test]
fn every_mission_ron_parses() {
    if no_missions() {
        return;
    }
    let dir = missions_dir();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("missions dir")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|e| e == "ron"))
        .collect();
    files.sort();
    assert!(files.len() >= 32, "expected a mission per baked map");
    for p in &files {
        let m = MissionDef::load(p).unwrap_or_else(|e| panic!("{e:#}"));
        let stem = p.file_stem().unwrap().to_str().unwrap();
        if m.mode != "con" {
            // A mode's clone-wars twin is `<map>_<mode>_cw` (the CTF and
            // one-flag missions of both eras), beside its default file.
            let base = format!("{}_{}", m.map, m.mode);
            if stem == format!("{base}_cw") {
                assert_eq!(m.era.as_deref(), Some("cw"), "{stem}: not the clone wars");
                assert!(
                    dir.join(format!("{base}.ron")).exists(),
                    "{stem}: a `_cw` file with no default twin"
                );
            } else {
                assert_eq!(stem, base);
            }
            continue;
        }
        // `_con_cw` always means the clone wars; the reverse does not
        // hold, because a map that ships ONLY a clone-wars mission (BF1
        // Geonosis and Kamino, BF2 Geonosis) is its map's `_con.ron`.
        if stem.ends_with("_con_cw") {
            assert_eq!(
                m.era.as_deref(),
                Some("cw"),
                "{stem}: `_con_cw` file is not the clone-wars era"
            );
            assert!(
                dir.join(format!("{}_con.ron", m.map)).exists(),
                "{stem}: a `_con_cw` file with no GCW twin"
            );
        }
        assert!(
            matches!(m.era.as_deref(), Some("cw") | Some("gcw")),
            "{stem}: era must be cw or gcw"
        );
        let mode = &m.mode;
        assert!(
            stem.starts_with(&m.map) && stem[m.map.len()..].starts_with(&format!("_{mode}")),
            "{stem}: file name does not match map {:?}/mode {:?}",
            m.map,
            m.mode
        );
        for t in &m.teams {
            assert!(
                ["all", "imp", "rep", "cis"].contains(&t.faction.as_str()),
                "{stem}: unknown faction {:?}",
                t.faction
            );
            assert!(t.units > 0, "{stem}: empty member pool");
            // Every conquest mission names a class mix; the counts are
            // minimums, so they never EXCEED the member pool, and a max
            // is never below its own min.
            assert!(
                !t.classes.is_empty(),
                "{stem}: {} has no classes",
                t.faction
            );
            for (c, min, max) in &t.classes {
                assert!(!c.is_empty() && c == &c.to_lowercase(), "{stem}: {c:?}");
                if let Some(m) = max {
                    assert!(m >= min, "{stem}: {c} max {m} < min {min}");
                }
            }
            assert!(
                t.classes.iter().map(|c| c.1).sum::<u32>() <= t.units,
                "{stem}: {} class minimums exceed the member pool",
                t.faction
            );
        }
        assert!(m.ai_alive_cap > 0 && m.spawn_interval > 0.0);
        for (cp, team) in &m.cps {
            assert!(!cp.is_empty() && *team <= 2, "{stem}: bad cp {cp:?}");
        }
        // BF2 conquest is an ObjectiveConquest fed an explicit roster, so
        // every BF2 mission names its posts; BF1 inlines the mode and
        // names none. (That the names are real is covered by the
        // generator's check that every string it emits appears in the
        // script's own PS2 constant table.)
        if m.is_hero_assault() {
            assert!(
                m.posts.is_empty(),
                "{stem}: an objective with no post roster"
            );
        } else if m.source_game == "bf2" {
            assert!(!m.posts.is_empty(), "{stem}: no command-post roster");
            for cp in &m.posts {
                assert!(!cp.is_empty(), "{stem}: empty post name");
            }
        } else {
            assert!(
                m.posts.is_empty(),
                "{stem}: BF1 hands no roster to an objective"
            );
        }
        // A `--ps2-only` mission (the launcher's setup) has no PC referee.
        assert!(m.source.contains("PS2 "), "{stem}: no provenance");
    }
    println!("{} mission RONs parsed", files.len());
}

/// The two eras of a map never collapse onto the same file, and a map
/// with both eras really does field different sides in each.
#[test]
fn eras_are_distinct() {
    if no_missions() {
        return;
    }
    let dir = missions_dir();
    for key in ["tat1", "tat2", "bf1_kas2", "bf2_kam1"] {
        let g = MissionDef::load(&dir.join(format!("{key}_con.ron"))).expect(key);
        let c = MissionDef::load(&dir.join(format!("{key}_con_cw.ron"))).expect(key);
        let gcw: Vec<_> = g.factions().to_vec();
        assert!(
            gcw.iter().all(|f| f == "all" || f == "imp"),
            "{key}: `_con.ron` should be the GCW era, got {gcw:?}"
        );
        let cw: Vec<_> = c.factions().to_vec();
        assert!(
            cw.iter().all(|f| f == "rep" || f == "cis"),
            "{key}: `_con_cw.ron` should be the clone wars, got {cw:?}"
        );
    }
}

/// PLAN Log "Cleanse" CORRECTION 2: BF2 Hoth ends in 20 s because every
/// `hoth_cps` control zone authors one team in the world and only the
/// mission Lua splits them. The mission data has to be able to say so.
#[test]
fn bf2_hoth_reassigns_command_posts() {
    if no_missions() {
        return;
    }
    let m = MissionDef::load(&missions_dir().join("bf2_hot1_con.ron")).expect("hot1");
    assert_eq!(
        m.cps,
        vec![("CP3".to_string(), 1), ("CP6".to_string(), 1)],
        "hot1g_con does SetObjectTeam(\"CP3\", 1) / SetObjectTeam(\"CP6\", 1)"
    );
    // The round is four posts, not five: CP7 is killed outright and the
    // objective is built from CP3..CP6 only, so 2-2 at tick 1.
    assert_eq!(m.posts, ["CP3", "CP4", "CP5", "CP6"]);
    assert_eq!(m.killed, ["CP7"]);
    assert_eq!(m.factions(), ["imp".to_string(), "all".to_string()]);
}

/// Every death costs exactly one ticket on BF2 Death Star conquest, both
/// eras, for both teams. The disc script charges team 0 a second ticket
/// per death; openbf drops that on purpose (analysis/plan/FEATURE_SET.md
/// "Every death costs one ticket"). A RON generated before the change
/// still carries `death_drains`; it must load and be ignored.
#[test]
fn a_death_star_death_costs_exactly_one_ticket() {
    if no_missions() {
        return;
    }
    for name in ["bf2_dea1_con.ron", "bf2_dea1_con_cw.ron"] {
        let m = MissionDef::load(&missions_dir().join(name)).expect("dea1 parses");
        let start = m.tickets();
        for dying in 0..2 {
            let mut b = core::battle::Battle::new(start);
            for t in &mut b.teams {
                t.alive_ai = 4;
                t.alive_players = 1;
            }
            b.on_death(dying, false);
            b.on_death(dying, true);
            let mut want = start;
            want[dying] -= 2;
            assert_eq!(
                [b.teams[0].tickets(), b.teams[1].tickets()],
                want,
                "{name}: two team-{dying} deaths cost team {dying} two tickets"
            );
        }
    }
}

/// Card SSELB acceptance 1: the mission RON carries the script's
/// `AddCameraShot` list - hot1g_con's three, the first as the script
/// writes it - and every mission on both discs has 3 to 16.
#[test]
fn missions_carry_their_camera_shots() {
    if no_missions() {
        return;
    }
    let m = MissionDef::load(&missions_dir().join("bf2_hot1_con.ron")).expect("hot1");
    assert_eq!(m.camera_shot_calls.len(), 3);
    assert_eq!(
        m.camera_shot_calls[0],
        [0.94421, 0.065541, 0.321983, -0.02235, -500.48984, 0.797472, -68.77385]
    );
    let mut n = 0;
    for e in std::fs::read_dir(missions_dir()).expect("missions dir") {
        let p = e.expect("entry").path();
        if p.extension().is_none_or(|x| x != "ron") {
            continue;
        }
        let m = MissionDef::load(&p).expect("parse");
        let k = m.camera_shot_calls.len();
        let least = if m.mode == "ass" || m.map.contains("spa") {
            1
        } else {
            3
        };
        assert!((least..=16).contains(&k), "{}: {k} shots", p.display());
        n += 1;
    }
    assert!(n >= 57, "{n} missions read");
}

/// Card SSELB acceptance 2: the port's view at the side select on Hoth
/// is shot 0 and stands where the PS2's camera stood
/// (`engine/artifacts/lead_tmp/ssel/t1_hot1/s0_team1.p2s`, read by
/// `lead_tmp/sselb/pose.py`: eye (-500.4898, 0.7975, -68.7738), back row
/// (0.6051, -0.1382, 0.7841), tan_v 0.34131), within 0.05 m and 0.1 deg.
#[test]
fn hoth_side_select_stands_at_the_ps2_eye() {
    if no_missions() {
        return;
    }
    let m = MissionDef::load(&missions_dir().join("bf2_hot1_con.ron")).expect("hot1");
    let mut b = crate::spawn_backdrop::Backdrop::new(m.camera_shots(), 1).expect("shots");
    b.follow(core::sim::SpawnStage::Side);
    let c = b.camera();
    let eye = glam::Vec3::new(-500.4898, 0.7975, -68.7738);
    assert!(c.position.distance(eye) < 0.05, "{:?}", c.position);
    let ps2_fwd = -glam::Vec3::new(0.6051, -0.1382, 0.7841).normalize();
    let deg = c
        .forward()
        .dot(ps2_fwd)
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    assert!(deg < 0.1, "view {deg} deg off the PS2's");
    assert!(((c.fov_y * 0.5).tan() - 0.34131).abs() < 1e-5);
}

#[test]
fn every_campaign_mission_ron_parses() {
    let campaign_dir = missions_dir().join("campaign");
    if !campaign_dir.is_dir() {
        eprintln!(
            "SKIP: no engine/missions/campaign/*.ron (scripts/gen_missions.py generates them)"
        );
        return;
    }
    let stems = [
        "geo1c_c", "myg1c_c", "spa2c_c", "fel1c_c", "spa3c_c", "kas2c_c", "uta1c_c", "cor1c_c",
        "nab2g_c", "spa4g_c", "mus1c_c", "kam1c_c", "dea1g_c", "pol1g_c", "tan1g_c", "spa1g_c",
        "yav1g_c", "hot1g_c",
    ];
    for stem in stems {
        let m = MissionDef::load_campaign(missions_dir(), stem)
            .unwrap_or_else(|e| panic!("{stem}: {e:#}"));
        assert!(m.is_campaign(), "{stem}");
        let c = m.campaign.as_ref().expect("campaign payload");
        assert!(c.script.is_some(), "{stem} has no translated script");
        assert!(
            c.libs.iter().any(|(n, _)| n == "objective"),
            "{stem} loaded no objective framework"
        );
        assert!(
            !m.camera_shot_calls.is_empty(),
            "{stem} has no camera shots"
        );
        // BF2's alive-AI cap is the default NumBots (16), not the larger
        // SetUnitCount member pool.  kas2c_c's 33-unit CIS pool used to
        // leak into ai_alive_cap and field 33 bots at once; the menu's
        // NumBots ceiling is 16 (re-bf2-menus.md, analysis/re-tickets-spawn.md).
        assert!(
            m.ai_alive_cap <= 16,
            "{stem}: BF2 campaign alive cap {} exceeds NumBots 16",
            m.ai_alive_cap
        );
    }
}

#[test]
fn legacy_and_two_flag_ctf_missions_parse() {
    let one_flag: MissionDef = ron::from_str(
        r#"(
            map: "bf2_spa1",
            mode: "1flag",
            source_game: "bf2",
            teams: [
                (faction: "all", units: 16, tickets: 150),
                (faction: "imp", units: 16, tickets: 150),
            ],
            ai_alive_cap: 16,
            spawn_delay: 10.0,
            spawn_interval: 0.25,
            ctf: Some((
                flag: "flag",
                home_region: "flag_home",
                capture_region_att: "att_cap",
                capture_region_def: "def_cap",
            )),
        )"#,
    )
    .unwrap();
    let c1 = one_flag.ctf.as_ref().unwrap();
    assert!(!c1.two_flag);
    assert!(c1.flags.is_empty());
    assert!(one_flag.is_ctf());

    let two_flag: MissionDef = ron::from_str(
        r#"(
            map: "mod_abr__abr",
            mode: "ctf",
            source_game: "bf2",
            teams: [
                (faction: "all", units: 16, tickets: 150),
                (faction: "imp", units: 16, tickets: 150),
            ],
            ai_alive_cap: 16,
            spawn_delay: 10.0,
            spawn_interval: 0.25,
            ctf: Some((
                flag: "com_item_flag",
                home_region: "flag1_home",
                capture_region_att: "flag1_cap",
                capture_region_def: "flag2_cap",
                hide_cps: true,
                score_limit: Some(5),
                score_limit_sides: None,
                goal_weights: None,
                timed_death_regions: [],
                two_flag: true,
                flags: [
                    (
                        name: "com_item_flag",
                        home_region: "flag1_home",
                        capture_region: "flag1_cap",
                        geometry: Some("imp_icon_flag"),
                        carried_geometry: Some("imp_icon_flag_carried"),
                    ),
                    (
                        name: "com_item_flag",
                        home_region: "flag2_home",
                        capture_region: "flag2_cap",
                        geometry: Some("all_icon_flag"),
                        carried_geometry: Some("all_icon_flag_carried"),
                    ),
                ],
            )),
        )"#,
    )
    .unwrap();
    let c2 = two_flag.ctf.as_ref().unwrap();
    assert!(c2.two_flag);
    assert_eq!(c2.flags.len(), 2);
    assert_eq!(c2.flags[0].geometry.as_deref(), Some("imp_icon_flag"));
    assert!(two_flag.is_ctf());
}

#[test]
fn load_factions_fast_reads_pretty_and_compact_missions_without_libs() {
    let dir = std::env::temp_dir().join(format!("openbf_mission_fast_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let pretty = dir.join("m1_con.ron");
    std::fs::write(
        &pretty,
        "(\n    map: \"m1\",\n    mode: \"con\",\n    source_game: \"bf2\",\n    teams: [\n        (\n            faction: \"all\",\n            units: 32,\n            tickets: 150,\n        ),\n        (\n            faction: \"imp\",\n            units: 32,\n            tickets: 150,\n        ),\n    ],\n    script: Some((functions: [])),\n)\n",
    )
    .unwrap();
    assert_eq!(load_factions_fast(&pretty).unwrap(), ["all", "imp"]);

    let compact = dir.join("m2_con.ron");
    std::fs::write(
        &compact,
        "(map:\"m2\",mode:\"con\",source_game:\"bf2\",teams:[(faction:\"rep\",units:32,tickets:0),(faction:\"cis\",units:32,tickets:0)],script:Some((functions:[])))",
    )
    .unwrap();
    assert_eq!(load_factions_fast(&compact).unwrap(), ["rep", "cis"]);

    let zero_no_script = dir.join("m3_con.ron");
    std::fs::write(
        &zero_no_script,
        "(map:\"m3\",mode:\"con\",source_game:\"bf2\",teams:[(faction:\"rep\",units:32,tickets:0),(faction:\"cis\",units:32,tickets:150)])",
    )
    .unwrap();
    assert!(load_factions_fast(&zero_no_script).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pick_for_era_distinguishes_custom_era_from_gcw_with_same_factions() {
    let dir =
        std::env::temp_dir().join(format!("openbf_mission_custom_era_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ron = |era: &str, custom_names: &str| {
        format!(
            r#"(
map: "mod_tst__tst",
mode: "con",
source_game: "bf2",
teams: [
    (faction: "all", units: 16, tickets: 150, classes: []),
    (faction: "imp", units: 16, tickets: 150, classes: []),
],
{custom_names}
ai_alive_cap: 16,
spawn_delay: 10.0,
spawn_interval: 0.25,
era: Some("{era}"),
)"#
        )
    };
    std::fs::write(dir.join("mod_tst__tst_con.ron"), ron("gcw", "")).unwrap();
    std::fs::write(
        dir.join("mod_tst__tst_con_era_y.ron"),
        ron(
            "y",
            r#"custom_team_names: Some(("New Republic", "Yuuzhan Vong")),"#,
        ),
    )
    .unwrap();

    let gcw = pick_for_era(&dir, "mod_tst__tst", "con", ["all", "imp"], Some("gcw")).unwrap();
    assert_eq!(gcw.mission.era.as_deref(), Some("gcw"));
    assert_eq!(gcw.mission.custom_team_names, None);

    let vong = pick_for_era(&dir, "mod_tst__tst", "con", ["all", "imp"], Some("y")).unwrap();
    assert_eq!(vong.mission.era.as_deref(), Some("y"));
    assert_eq!(
        vong.mission.custom_team_names,
        Some(["New Republic".to_owned(), "Yuuzhan Vong".to_owned()])
    );

    let existing: std::collections::HashSet<String> = [
        "mod_tst__tst_con.ron".into(),
        "mod_tst__tst_con_era_y.ron".into(),
    ]
    .into();
    assert_eq!(
        pairs_for_era_with_index(&dir, &existing, "mod_tst__tst", "con", "y"),
        vec![["all".to_owned(), "imp".to_owned()]]
    );
    assert!(pairs_for_era_with_index(&dir, &existing, "mod_tst__tst", "con", "k").is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
