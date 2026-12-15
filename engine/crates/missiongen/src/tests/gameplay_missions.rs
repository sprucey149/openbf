//! Port of scripts/tests/test_gameplay_missions.py (both MissionCorrectionTests
//! and GroundCtfMissionTests).

use super::{
    corrections_dir, data_root, ps2_bf1_dir, ps2_bf2_dir, ps2_only_ctx, strip_ron_top_fields,
    unique_temp_dir,
};
use crate::build::{BuildCtx, Mission};
use crate::campaign_facts::{build_campaign, campaign_libs, load_bf2_campaign_programs};
use crate::campaign_ir::{ron_lib, ron_script, Expr, FnIr, ScriptIr, Stmt};
use crate::campaign_programs::{apply_program, canon, digest, load_table};
use crate::census::{load_gameplay_references, sha256_hex};
use crate::facts::{overlay_facts, MissionFacts};
use crate::ron_fmt::render_ron;
use crate::tables::{
    is_optional_script, is_space_script, mission_mode, mode_name, CAMPAIGN_MISSIONS, CTF_ARC_FIXES,
    CTF_GOAL_WEIGHTS, CTF_SIDE_TARGETS, MAPS,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[test]
fn turret_stop_cue_present_in_bf1_pc_correction_table() {
    let table_path = corrections_dir().join("bf1-pc.json");
    let raw = std::fs::read(&table_path).expect("read bf1-pc.json");
    let table: Value = serde_json::from_slice(&raw).expect("parse bf1-pc.json");
    let row = table["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.get("classes").and_then(Value::as_array))
        .flatten()
        .find(|c| c.get("name").and_then(Value::as_str) == Some("com_weap_gunturret"))
        .expect("com_weap_gunturret row in bf1-pc.json");
    let props = row["properties"].as_array().unwrap();
    let expected = json!([0xc130_68b6u64, ["turret_whir_end", "defer"]]);
    assert!(
        props.contains(&expected),
        "expected turret_whir_end defer property in com_weap_gunturret"
    );
}

#[test]
fn donor_only_matches_all_required_console_gameplay_records() {
    let (Some(bf1_dir), Some(bf2_dir)) = (ps2_bf1_dir(), ps2_bf2_dir()) else {
        eprintln!("SKIP: requires owned console mission control");
        return;
    };
    let root = data_root();
    let platforms: Vec<(&str, BTreeMap<String, PathBuf>)> = [
        (
            "pc",
            BTreeMap::from([
                ("bf1".to_owned(), root.join("PC_swbf1_exe")),
                ("bf2".to_owned(), root.join("PC_swbf2_exe")),
            ]),
        ),
        (
            "xbox",
            BTreeMap::from([
                ("bf1".to_owned(), root.join("extracted/xbox_bf1")),
                ("bf2".to_owned(), root.join("extracted/xbox_bf2")),
            ]),
        ),
    ]
    .into_iter()
    .filter(|(plat, sources)| {
        sources
            .values()
            .all(|p| p.join("mission.lvl").is_file() || (*plat == "pc" && p.is_dir()))
    })
    .collect();
    if platforms.is_empty() {
        eprintln!("SKIP: requires owned PC or Xbox data");
        return;
    }

    let mut entries = Vec::new();
    for entry in MAPS {
        for &(era, _stem, script) in entry.eras {
            if !is_optional_script(script) {
                entries.push((entry.key, entry.game, era, script));
            }
        }
    }
    assert_eq!(entries.len(), 107);

    let ps2_ctx = ps2_only_ctx(bf1_dir.clone(), bf2_dir.clone());
    let drop = ["source", "voice", "music", "camera_shots"];
    let expected: Vec<String> = entries
        .iter()
        .map(|&(key, game, era, script)| {
            let m = ps2_ctx
                .build_mission(key, game, era, script, false)
                .unwrap();
            strip_ron_top_fields(&render_ron(&m, None).unwrap(), &drop)
        })
        .collect();

    let table_dir = corrections_dir();
    for (platform, sources) in platforms {
        let ref_paths = vec![
            table_dir.join(format!("bf1-{platform}.json")),
            table_dir.join(format!("bf2-{platform}.json")),
        ];
        let refs = load_gameplay_references(&ref_paths, &sources, true).unwrap();
        let donor_ctx = BuildCtx {
            ps2_bf1: bf1_dir.clone(),
            ps2_bf2: bf2_dir.clone(),
            ps2_only: true,
            table_only_games: BTreeSet::from(["bf1".to_owned(), "bf2".to_owned()]),
            references: refs,
        };
        for (&(key, game, era, script), before) in entries.iter().zip(&expected) {
            let m = donor_ctx
                .build_mission(key, game, era, script, false)
                .unwrap();
            let after = strip_ron_top_fields(&render_ron(&m, None).unwrap(), &drop);
            assert_eq!(after, *before, "{platform}/{key}/{script}");
        }
    }
}

#[test]
fn campaign_from_pc_or_xbox_copy_is_the_console_campaign() {
    let Some(bf2_dir) = ps2_bf2_dir() else {
        eprintln!("SKIP: requires owned console mission control");
        return;
    };
    let root = data_root();
    let platforms: Vec<(&str, PathBuf)> = [
        ("pc", root.join("PC_swbf2_exe")),
        ("xbox", root.join("extracted/xbox_bf2")),
    ]
    .into_iter()
    .filter(|(plat, p)| p.join("mission.lvl").is_file() || (*plat == "pc" && p.is_dir()))
    .collect();
    if platforms.is_empty() {
        eprintln!("SKIP: requires owned PC or Xbox BF2 data");
        return;
    }
    assert_eq!(CAMPAIGN_MISSIONS.len(), 18);

    let ps2_ctx = ps2_only_ctx(PathBuf::from("/missing-bf1"), bf2_dir);
    let mut expected_missions = Vec::new();
    let mut expected_scripts = Vec::new();
    for &(key, game, _planet, era, script) in CAMPAIGN_MISSIONS {
        let (m, sc) = build_campaign(&ps2_ctx, None, key, game, era, script).unwrap();
        let sc_ron = ron_script(&sc, 8).unwrap();
        expected_missions.push(render_ron(&m, Some(&sc_ron)).unwrap());
        expected_scripts.push(sc);
    }
    let expected_libs: BTreeMap<String, String> = campaign_libs(&ps2_ctx, None, &expected_scripts)
        .unwrap()
        .into_iter()
        .map(|(n, s)| (n, ron_lib(&s).unwrap()))
        .collect();

    let table_dir = corrections_dir();
    for (platform, source) in platforms {
        let refs = load_gameplay_references(
            &[table_dir.join(format!("bf2-{platform}.json"))],
            &BTreeMap::from([("bf2".to_owned(), source)]),
            true,
        )
        .unwrap();
        let donor_ctx = BuildCtx {
            ps2_bf1: PathBuf::from("/missing-bf1"),
            ps2_bf2: PathBuf::from("/missing-console-scripts"),
            ps2_only: true,
            table_only_games: BTreeSet::from(["bf2".to_owned()]),
            references: refs,
        };
        let prog = load_bf2_campaign_programs(&donor_ctx)
            .unwrap()
            .expect("campaign program table");
        let mut scripts = Vec::new();
        for (&(key, game, _planet, era, script), before) in
            CAMPAIGN_MISSIONS.iter().zip(&expected_missions)
        {
            assert!(
                donor_ctx
                    .load_campaign_script("bf2", script)
                    .unwrap()
                    .is_some(),
                "{platform}/{script}"
            );
            let (m, sc) = build_campaign(&donor_ctx, Some(&prog), key, game, era, script).unwrap();
            let sc_ron = ron_script(&sc, 8).unwrap();
            let after = render_ron(&m, Some(&sc_ron)).unwrap();
            assert_eq!(after, *before, "{platform}/{script}");
            scripts.push(sc);
        }
        let libs: BTreeMap<String, String> = campaign_libs(&donor_ctx, Some(&prog), &scripts)
            .unwrap()
            .into_iter()
            .map(|(n, s)| (n, ron_lib(&s).unwrap()))
            .collect();
        assert_eq!(
            libs.keys().collect::<Vec<_>>(),
            expected_libs.keys().collect::<Vec<_>>(),
            "{platform}"
        );
        for (name, expected_lib) in &expected_libs {
            assert_eq!(&libs[name], expected_lib, "{platform}/lib/{name}");
        }
    }
}

#[test]
fn campaign_program_rebuilds_only_its_own_result_from_its_own_copy() {
    let call = |f: &str, a: &str| {
        Stmt::Do(Expr::Call(
            Box::new(Expr::Global(f.to_owned())),
            vec![Expr::Str(a.to_owned())],
        ))
    };
    let donor = ScriptIr {
        main: 0,
        fns: vec![
            FnIr {
                name: "main".to_owned(),
                params: 0,
                vararg: false,
                locals: 2,
                body: vec![call("CreateTimer", "t"), call("KillObject", "cp1")],
            },
            FnIr {
                name: "handler".to_owned(),
                params: 0,
                vararg: false,
                locals: 2,
                body: vec![call("ShowMessageText", "done")],
            },
        ],
    };
    let want = ScriptIr {
        main: 0,
        fns: vec![
            FnIr {
                name: "main".to_owned(),
                params: 0,
                vararg: false,
                locals: 2,
                body: vec![call("KillObject", "cp1"), call("KillObject", "cp2")],
            },
            FnIr {
                name: "handler".to_owned(),
                params: 0,
                vararg: false,
                locals: 2,
                body: vec![call("ShowMessageText", "done")],
            },
        ],
    };

    // Build a minimal program referencing donor fn 0 stmt 1 and fn 1 whole,
    // inserting KillObject("cp2") as a literal node.
    // canon layout: ["S", main, ["L", ["F", name, params, vararg, locals, ["L", stmts...]], ...]]
    let want_tree = canon(&want);
    let kill_cp2_node = want_tree[2][1][5][2].clone();
    let program = json!({
        "S": [
            {"d": [1]},
            {"L": [
                {"F": [
                    {"d": [2, 1, 1]},
                    {"d": [2, 1, 2]},
                    {"d": [2, 1, 3]},
                    {"d": [2, 1, 4]},
                    {"L": [
                        {"d": [2, 1, 5, 2]},
                        {"a": kill_cp2_node}
                    ]}
                ]},
                {"d": [2, 2]}
            ]}
        ]
    });

    let donor_sha = digest(&donor);
    let want_sha = digest(&want);
    let out = apply_program(&program, &donor, &donor_sha, &want_sha, "test").unwrap();
    assert_eq!(out, want);
    assert!(!program.to_string().contains("CreateTimer"));

    let wrong_donor = apply_program(&program, &want, &donor_sha, &want_sha, "test")
        .unwrap_err()
        .to_string();
    assert!(wrong_donor.contains("not the one"), "{wrong_donor}");

    let wrong_result = apply_program(&program, &donor, &donor_sha, &donor_sha, "test")
        .unwrap_err()
        .to_string();
    assert!(
        wrong_result.contains("does not reproduce"),
        "{wrong_result}"
    );
}

#[test]
fn campaign_program_tables_are_for_the_fingerprinted_copies() {
    let table_dir = corrections_dir();
    for platform in ["pc", "xbox"] {
        let ref_bytes = std::fs::read(table_dir.join(format!("bf2-{platform}.json"))).unwrap();
        let reference: Value = serde_json::from_slice(&ref_bytes).unwrap();
        let lvl_sha = reference["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r.get("file").and_then(Value::as_str) == Some("mission.lvl"))
            .and_then(|r| r.get("sha256").and_then(Value::as_str))
            .expect("mission.lvl sha256");

        let table = load_table(
            &table_dir.join(format!("bf2-{platform}.json")),
            lvl_sha,
            "bf2",
        )
        .expect("campaign program table loads and matches mission_lvl sha");
        assert_eq!(table.mission_lvl, lvl_sha);
        for &(_, _, _, _, script) in CAMPAIGN_MISSIONS {
            assert!(
                table.scripts.contains_key(script),
                "missing {script} in bf2-{platform}-campaign.json"
            );
        }
    }
}

#[test]
fn absolute_target_replaces_missing_and_donor_only_team_values() {
    let mut base = MissionFacts::default();
    base.units.insert(1, 500);
    base.units.insert(2, 300);
    base.units.insert(3, 30);
    base.classes.insert(1, vec![("wrong".to_owned(), 99, None)]);
    base.sound.push(("donor".to_owned(), String::new()));

    let target = json!({
        "units": {"1": 16, "2": 20},
        "classes": {"1": [["soldier", 4, null]]}
    });
    let out = overlay_facts(&base, &target, false, "test", false).unwrap();
    assert_eq!(out.units, BTreeMap::from([(1, 16), (2, 20)]));
    assert_eq!(
        out.classes,
        BTreeMap::from([(1, vec![("soldier".to_owned(), 4, None)])])
    );
    assert_eq!(out.sound, vec![("donor".to_owned(), String::new())]);
    // Base is not mutated.
    assert_eq!(base.units.get(&1), Some(&500));
}

#[test]
fn unknown_required_field_fails_instead_of_inventing_default() {
    let base = MissionFacts::default();
    let err = overlay_facts(&base, &json!({"units": "NM"}), true, "test", false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("unmeasured"), "{err}");

    let mut base_with_units = MissionFacts::default();
    base_with_units.units.insert(1, 3);
    let out = overlay_facts(
        &base_with_units,
        &json!({"units": "NM"}),
        false,
        "test",
        false,
    )
    .unwrap();
    assert_eq!(out.units, BTreeMap::from([(1, 3)]));
}

#[test]
fn missing_or_unknown_source_fingerprint_is_refused() {
    let dir = unique_temp_dir("fingerprint");
    let mut raw = Vec::new();
    raw.extend_from_slice(b"ucfb");
    raw.extend_from_slice(&0u32.to_le_bytes());
    let source = dir.join("mission.lvl");
    std::fs::write(&source, &raw).unwrap();

    let table = dir.join("correction.json");
    let doc = json!({
        "schema": 2,
        "reference": "ps2-v1",
        "game": "bf1",
        "files": [{
            "file": "mission.lvl",
            "sha256": sha256_hex(&raw),
            "missions": []
        }]
    });
    std::fs::write(&table, serde_json::to_vec(&doc).unwrap()).unwrap();

    let ok = load_gameplay_references(
        std::slice::from_ref(&table),
        &BTreeMap::from([("bf1".to_owned(), source.clone())]),
        true,
    )
    .unwrap();
    assert!(ok.contains_key("bf1"));
    assert!(ok["bf1"].missions.is_empty());

    let missing_err =
        load_gameplay_references(std::slice::from_ref(&table), &BTreeMap::new(), true)
            .unwrap_err()
            .to_string();
    assert!(
        missing_err.contains("require --gameplay-source"),
        "{missing_err}"
    );

    let mut mutated = raw;
    mutated.extend_from_slice(b"other revision");
    std::fs::write(&source, &mutated).unwrap();
    let bad_err = load_gameplay_references(
        std::slice::from_ref(&table),
        &BTreeMap::from([("bf1".to_owned(), source)]),
        true,
    )
    .unwrap_err()
    .to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        bad_err.contains("unknown MISSION.LVL fingerprint"),
        "{bad_err}"
    );
}

#[test]
fn duplicate_name_is_allowed_only_for_identical_scoped_facts() {
    let dir = unique_temp_dir("dup-name");
    let path = dir.join("table.json");
    let mut doc = json!({
        "schema": 2,
        "reference": "ps2-v1",
        "game": "bf1",
        "files": [{
            "file": "mission.lvl",
            "missions": [
                {"name": "map1", "facts": {"units": {"1": 16}}},
                {"name": "map1", "facts": {"units": {"1": 16}}}
            ]
        }]
    });
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    let refs =
        load_gameplay_references(std::slice::from_ref(&path), &BTreeMap::new(), false).unwrap();
    assert_eq!(refs["bf1"].missions.len(), 1);

    doc["files"][0]["missions"][1]["facts"]["units"]["1"] = json!(32);
    std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
    let err = load_gameplay_references(std::slice::from_ref(&path), &BTreeMap::new(), false)
        .unwrap_err()
        .to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(err.contains("ambiguous"), "{err}");
}

#[test]
fn real_bf1_without_ps2_scripts_keeps_all_gameplay_mission_fields() {
    let Some(bf1_dir) = ps2_bf1_dir() else {
        eprintln!("SKIP: requires owned BF1 PS2 source data");
        return;
    };
    let source = data_root().join("PC_swbf1_exe");
    if !source.is_dir() {
        eprintln!("SKIP: requires owned BF1 PC source data");
        return;
    }

    let ps2_ctx = ps2_only_ctx(bf1_dir, PathBuf::from("/missing-bf2"));
    let drop = ["camera_shots"];
    let mut before = BTreeMap::new();
    for entry in MAPS {
        if entry.game != "bf1" {
            continue;
        }
        for &(era, _stem, script) in entry.eras {
            let m = ps2_ctx
                .build_mission(entry.key, "bf1", era, script, false)
                .unwrap();
            before.insert(
                (entry.key, era),
                strip_ron_top_fields(&render_ron(&m, None).unwrap(), &drop),
            );
        }
    }

    let refs = load_gameplay_references(
        &[corrections_dir().join("bf1-pc.json")],
        &BTreeMap::from([("bf1".to_owned(), source)]),
        true,
    )
    .unwrap();
    let donor_ctx = BuildCtx {
        ps2_bf1: PathBuf::from("/missing-ps2-scripts"),
        ps2_bf2: PathBuf::from("/missing-bf2"),
        ps2_only: true,
        table_only_games: BTreeSet::new(),
        references: refs,
    };

    let mut checked = 0usize;
    for entry in MAPS {
        if entry.game != "bf1" {
            continue;
        }
        for &(era, _stem, script) in entry.eras {
            let m = donor_ctx
                .build_mission(entry.key, "bf1", era, script, false)
                .unwrap();
            let after = strip_ron_top_fields(&render_ron(&m, None).unwrap(), &drop);
            assert_eq!(after, before[&(entry.key, era)], "{}/{era}", entry.key);
            checked += 1;
        }
    }
    assert_eq!(checked, 28);
}

// --- GroundCtfMissionTests (card GCTF) ---

#[test]
fn modes_and_space_gating() {
    assert_eq!(mission_mode("kas2c_ctf"), "ctf");
    assert_eq!(mission_mode("fel1c_1flag"), "1flag");
    assert_eq!(mode_name("ctf"), "CTF");
    assert!(is_space_script("spa1g_1flag"));
    assert!(is_space_script("spa6c_ass"));
    assert!(!is_space_script("fel1c_1flag"));
    assert!(!is_space_script("kas2g_ctf"));

    let mut ground = Vec::new();
    let mut space = Vec::new();
    for entry in MAPS {
        for &(_, _stem, script) in entry.eras {
            if matches!(mission_mode(script), "ctf" | "1flag") && !is_space_script(script) {
                ground.push(script);
            }
            if is_space_script(script) {
                space.push(script);
            }
        }
    }
    assert_eq!(ground.len(), 33);
    space.sort();
    let mut want_space = vec![
        "spa1g_ass",
        "spa3c_ass",
        "spa6c_ass",
        "spa7c_ass",
        "spa8g_ass",
        "spa9g_ass",
        "spa1g_1flag",
        "spa3c_1flag",
        "spa6c_1flag",
        "spa7c_1flag",
        "spa8g_1flag",
        "spa9g_1flag",
    ];
    want_space.sort();
    assert_eq!(space, want_space);
}

#[test]
fn per_side_targets_name_ground_ctf_scripts_inside_the_cap() {
    let ground: BTreeSet<&str> = MAPS
        .iter()
        .flat_map(|e| e.eras.iter().map(|&(_, _, s)| s))
        .filter(|s| matches!(mission_mode(s), "ctf" | "1flag") && !is_space_script(s))
        .collect();
    assert!(!CTF_SIDE_TARGETS.is_empty());
    for &(script, (a, b)) in CTF_SIDE_TARGETS {
        assert!(ground.contains(script), "{script} not a ground CTF script");
        assert!(a.min(b) >= 1, "{script}");
        assert!((a.max(b) as f64) / ((a + b) as f64) <= 0.6, "{script}");
    }
}

#[test]
fn goal_weights_name_ground_ctf_scripts_within_a_hundred() {
    let ground: BTreeSet<&str> = MAPS
        .iter()
        .flat_map(|e| e.eras.iter().map(|&(_, _, s)| s))
        .filter(|s| matches!(mission_mode(s), "ctf" | "1flag") && !is_space_script(s))
        .collect();
    assert!(!CTF_GOAL_WEIGHTS.is_empty());
    for &(script, (a, b)) in CTF_GOAL_WEIGHTS {
        assert!(ground.contains(script), "{script} not a ground CTF script");
        assert!((0..=100).contains(&a) && (0..=100).contains(&b), "{script}");
    }
}

fn build_bf2(key: &str, era: &str, script: &str) -> Option<(Mission, String)> {
    let bf2_dir = ps2_bf2_dir()?;
    let ctx = ps2_only_ctx(PathBuf::from("/missing-bf1"), bf2_dir);
    let m = ctx.build_mission(key, "bf2", era, script, false).unwrap();
    let text = render_ron(&m, None).unwrap();
    Some((m, text))
}

#[test]
fn kas2g_two_flags_match_the_census() {
    let Some((m, ron)) = build_bf2("bf2_kas2", "gcw", "kas2g_ctf") else {
        eprintln!("SKIP: requires owned console mission bytecode");
        return;
    };
    assert!(ron.contains("mode: \"ctf\","));
    let ctf = m.ctf.as_ref().expect("ctf facts");
    assert!(ctf.two_flag && ctf.hide_cps);
    assert_eq!(ctf.score_limit, 5);
    let summary: Vec<(&str, &str, &str)> = ctf
        .flags
        .iter()
        .map(|f| {
            (
                f.name.as_str(),
                f.home_region.as_str(),
                f.capture_region.as_str(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("flag1", "flag1_home", "flag2_home"),
            ("flag2", "flag2_home", "flag1_home"),
        ]
    );
    assert_eq!(
        ctf.flags[0].geometry.as_deref(),
        Some("com_icon_imperial_flag")
    );
    assert_eq!(
        ctf.flags[1].carried_geometry.as_deref(),
        Some("com_icon_alliance_flag_carried")
    );
    assert_eq!(m.layers, vec!["kas2_tdm".to_owned()]);
}

#[test]
fn fel1c_one_flag_regions_match_the_census() {
    let Some((m, ron)) = build_bf2("bf2_fel1", "cw", "fel1c_1flag") else {
        eprintln!("SKIP: requires owned console mission bytecode");
        return;
    };
    assert!(ron.contains("mode: \"1flag\","));
    let ctf = m.ctf.as_ref().expect("ctf facts");
    assert!(!ctf.two_flag);
    assert_eq!(ctf.flag, "flag");
    assert_eq!(ctf.home_region, "flag_home");
    let caps = BTreeSet::from([
        ctf.capture_region_att.as_str(),
        ctf.capture_region_def.as_str(),
    ]);
    assert_eq!(caps, BTreeSet::from(["flag_capture1", "flag_capture2"]));
    assert_eq!(m.layers, vec!["fel1_1ctf".to_owned()]);
}

#[test]
fn locals_come_out_as_in_conquest() {
    for (key, era, script, native) in [
        ("tat2", "gcw", "tat2g_ctf", "tat_inf_jawa"),
        ("bf2_end1", "gcw", "end1g_1flag", "ewk_inf_trooper"),
        ("bf2_tat3", "cw", "tat3c_1flag", "gam_inf_gamorreanguard"),
    ] {
        let Some((m, _)) = build_bf2(key, era, script) else {
            eprintln!("SKIP: requires owned console mission bytecode");
            return;
        };
        let names: Vec<String> = m
            .local_teams
            .iter()
            .flat_map(|(_, _, classes)| classes.iter().map(|(n, _, _)| n.to_ascii_lowercase()))
            .collect();
        assert!(names.contains(&native.to_owned()), "{script}: {names:?}");
    }
}

#[test]
fn hide_cps_follows_the_script() {
    // mus1, tan1 and yav1 omit hideCPs so their command posts stay live.
    for (key, era, script, hidden) in [
        ("bf2_kas2", "gcw", "kas2g_ctf", true),
        ("bf2_mus1", "gcw", "mus1g_ctf", false),
        ("bf2_tan1", "gcw", "tan1g_1flag", false),
        ("bf2_yav1", "cw", "yav1c_1flag", false),
    ] {
        let Some((m, _)) = build_bf2(key, era, script) else {
            eprintln!("SKIP: requires owned console mission bytecode");
            return;
        };
        assert_eq!(m.ctf.as_ref().unwrap().hide_cps, hidden, "{script}");
    }
}

#[test]
fn dea1_compactor_timer_is_emitted() {
    for (era, script) in [("gcw", "dea1g_1flag"), ("cw", "dea1c_1flag")] {
        let Some((m, ron)) = build_bf2("bf2_dea1", era, script) else {
            eprintln!("SKIP: requires owned console mission bytecode");
            return;
        };
        assert_eq!(
            m.ctf.as_ref().unwrap().timed_death_regions,
            vec![("deathregion".to_owned(), 7, 5, 15)],
            "{script}"
        );
        assert!(
            ron.contains("timed_death_regions: [(\"deathregion\", 7, 5, 15)],"),
            "{script}"
        );
        assert!(
            !m.death_regions
                .iter()
                .any(|d| d.eq_ignore_ascii_case("deathregion")),
            "{script}"
        );
    }
}

#[test]
fn dea1_route_fixes_replay_after_the_script() {
    for (era, script, opened) in [
        ("gcw", "dea1g_1flag", &["compactor"][..]),
        ("cw", "dea1c_1flag", &["compactor", "Connection41"][..]),
    ] {
        let Some((m, _)) = build_bf2("bf2_dea1", era, script) else {
            eprintln!("SKIP: requires owned console mission bytecode");
            return;
        };
        let mut last: BTreeMap<&str, bool> = BTreeMap::new();
        for (name, blocked) in &m.arc_blocks {
            last.insert(name.as_str(), *blocked);
        }
        let mut actual_opened: Vec<&str> = last
            .iter()
            .filter(|&(&n, &b)| !b && opened.contains(&n))
            .map(|(&n, _)| n)
            .collect();
        actual_opened.sort();
        let mut want_opened = opened.to_vec();
        want_opened.sort();
        assert_eq!(actual_opened, want_opened, "{script}");
        assert_eq!(last.get("Connection115"), Some(&true), "{script}");
        let tail: Vec<(&str, bool)> = m.arc_blocks[m.arc_blocks.len() - opened.len()..]
            .iter()
            .map(|(n, b)| (n.as_str(), *b))
            .collect();
        let want_tail: Vec<(&str, bool)> = opened.iter().map(|&n| (n, false)).collect();
        assert_eq!(tail, want_tail, "{script}");
    }
    let fix_scripts: BTreeSet<&str> = CTF_ARC_FIXES.iter().map(|&(k, _)| k).collect();
    assert_eq!(fix_scripts, BTreeSet::from(["dea1g_1flag", "dea1c_1flag"]));
}

#[test]
fn ground_ctf_missions_carry_the_scripted_destroyables() {
    for (key, era, script, obj) in [
        ("bf2_kas2", "cw", "kas2c_ctf", "woodl"),
        ("bf2_mus1", "gcw", "mus1g_ctf", "DingDong"),
        ("bf2_dea1", "gcw", "dea1g_1flag", "Panel-Chasm"),
        ("bf2_tan1", "gcw", "tan1g_1flag", "turbineconsole"),
    ] {
        let Some((m, _)) = build_bf2(key, era, script) else {
            eprintln!("SKIP: requires owned console mission bytecode");
            return;
        };
        let (start, destroyed, _) = m.world_events.as_ref().expect("world events");
        assert!(
            destroyed.iter().any(|(n, _)| n.eq_ignore_ascii_case(obj)),
            "{script}: missing {obj}"
        );
        assert!(
            !start.iter().any(|a| a.contains("\"Conquest\"")),
            "{script}: unexpected Conquest goal"
        );
    }
    let (m, _) = build_bf2("bf2_kas2", "cw", "kas2c_ctf").unwrap();
    let (start, _, _) = m.world_events.as_ref().unwrap();
    assert!(start.contains(&"AiGoal(2, \"Destroy\", 30.0, \"gatepanel\")".to_owned()));
}

#[test]
fn space_one_flag_keeps_the_space_path() {
    let Some((m, ron)) = build_bf2("bf2_spa1", "gcw", "spa1g_1flag") else {
        eprintln!("SKIP: requires owned console mission bytecode");
        return;
    };
    assert!(m.layers.is_empty());
    assert!(!m.ctf.as_ref().unwrap().two_flag);
    assert!(!ron.contains("    layers:"));
}
