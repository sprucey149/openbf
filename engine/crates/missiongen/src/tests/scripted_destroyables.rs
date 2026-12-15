//! Port of scripts/tests/test_scripted_destroyables.py.
//! Issue #202 packet 3: BF2 scripted destroyables carried by missiongen.

use super::{ps2_bf2_dir, ps2_only_ctx};
use crate::build::Script;
use crate::lua50_calls::ProtoTree;
use crate::modes::{world_events50, WorldEvents};
use std::path::PathBuf;

fn load_events(script: &str, mode: &str) -> Option<Option<WorldEvents>> {
    let bf2_dir = ps2_bf2_dir()?;
    let ctx = ps2_only_ctx(PathBuf::from("/missing-bf1"), bf2_dir);
    let loaded = ctx.load_ps2("bf2", script).unwrap()?;
    let Script::Lua50(proto) = loaded else {
        panic!("expected Lua 5.0 script for {script}");
    };
    let tree = ProtoTree::build(&proto, 0);
    Some(world_events50(&tree, mode))
}

fn named<'a>(rows: &'a [(String, Vec<String>)], name: &str) -> &'a [String] {
    rows.iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, actions)| actions.as_slice())
        .unwrap_or_else(|| panic!("missing handler for {name}"))
}

#[test]
fn kashyyyk_walls_open_their_paths_and_rebuild_at_15000() {
    for (script, mode) in [
        ("kas2g_con", "con"),
        ("kas2c_con", "con"),
        ("kas2c_hunt", "hunt"),
    ] {
        let Some(opt) = load_events(script, mode) else {
            eprintln!("SKIP: requires owned PS2 BF2 mission scripts");
            return;
        };
        let (start, destroyed, respawned) = opt.expect("world events present");
        for wall in ["woodl", "woodc", "woodr"] {
            assert_eq!(
                named(&destroyed, wall),
                &[
                    format!("Arc(\"{wall}\", false)"),
                    format!("Barrier(\"{wall}\", false)"),
                    format!("SetProperty(\"{wall}\", \"MaxHealth\", \"1800.0\")"),
                ],
                "{script}/{wall}"
            );
            assert!(
                named(&respawned, wall).contains(&format!("Arc(\"{wall}\", true)")),
                "{script}/{wall}"
            );
            assert!(
                start.contains(&format!(
                    "SetProperty(\"{wall}\", \"MaxHealth\", \"15000.0\")"
                )),
                "{script}/{wall}"
            );
        }
        assert!(
            named(&destroyed, "gatepanel").contains(&"Sound(\"KAS_obj_13\")".to_owned()),
            "{script}"
        );
    }
}

#[test]
fn only_kashyyyk_clone_wars_conquest_gives_destroy_and_defend_goals() {
    let Some(opt) = load_events("kas2c_con", "con") else {
        eprintln!("SKIP: requires owned PS2 BF2 mission scripts");
        return;
    };
    let (start, _, _) = opt.expect("kas2c_con world events");
    let goals: Vec<&str> = start
        .iter()
        .map(String::as_str)
        .filter(|a| a.starts_with("AiGoal"))
        .collect();
    assert_eq!(
        &goals[..2],
        &[
            "AiGoal(1, \"Conquest\", 100.0, \"\")",
            "AiGoal(2, \"Conquest\", 100.0, \"\")",
        ]
    );
    assert!(goals.contains(&"AiGoal(2, \"Destroy\", 30.0, \"gatepanel\")"));
    assert!(goals.contains(&"AiGoal(1, \"Defend\", 10.0, \"woodr\")"));
    assert!(goals.contains(&"AiGoal(3, \"Deathmatch\", 100.0, \"\")"));

    let (ctf, _, _) = load_events("kas2c_ctf", "ctf")
        .unwrap()
        .expect("kas2c_ctf world events");
    assert!(!ctf
        .iter()
        .any(|a| a == "AiGoal(1, \"Conquest\", 100.0, \"\")"));

    for (script, mode) in [
        ("kas2g_con", "con"),
        ("kas2c_hunt", "hunt"),
        ("dea1g_con", "con"),
    ] {
        let (start, _, _) = load_events(script, mode).unwrap().unwrap();
        assert!(
            !start.iter().any(|a| a.starts_with("AiGoal")),
            "unexpected AiGoal in {script}"
        );
    }
}

#[test]
fn death_star_mustafar_and_tantive_handlers() {
    let Some(opt) = load_events("dea1g_con", "con") else {
        eprintln!("SKIP: requires owned PS2 BF2 mission scripts");
        return;
    };
    let (start, destroyed, respawned) = opt.expect("dea1g_con world events");
    assert_eq!(
        named(&destroyed, "grate01"),
        &["Arc(\"compactor\", false)".to_owned()]
    );
    assert!(named(&destroyed, "Panel-Chasm").contains(&"Arc(\"Connection122\", true)".to_owned()));
    assert!(named(&respawned, "Panel-Tak").contains(&"Barrier(\"Barrier222\", false)".to_owned()));
    assert!(start.contains(&"PlayAnimation(\"bridgeopen\")".to_owned()));

    let (_, destroyed, respawned) = load_events("mus1c_con", "con").unwrap().unwrap();
    assert!(named(&destroyed, "DingDong").contains(&"Barrier(\"Bridge\", true)".to_owned()));
    assert!(
        named(&respawned, "DingDong").contains(&"PlayAnimation(\"lava_bridge_raise\")".to_owned())
    );

    let (_, destroyed, respawned) = load_events("tan1g_con", "con").unwrap().unwrap();
    assert!(named(&destroyed, "turbineconsole")
        .contains(&"DeathRegion(\"turbinedeath\", false)".to_owned()));
    assert!(named(&respawned, "turbineconsole")
        .contains(&"DeathRegion(\"turbinedeath\", true)".to_owned()));
}

#[test]
fn mygeeto_shield_handlers_name_objects_at_run_time_and_are_left_out() {
    let Some(opt) = load_events("myg1g_ctf", "ctf") else {
        eprintln!("SKIP: requires owned PS2 BF2 mission scripts");
        return;
    };
    assert!(opt.is_none());
}
