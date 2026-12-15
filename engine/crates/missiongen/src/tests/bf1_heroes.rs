//! Port of scripts/tests/test_bf1_heroes.py.
//! BF1 hero assignments become BF2 playable kits without changing other rosters.

use super::{ps2_bf1_dir, ps2_only_ctx};
use crate::build::{mission_heroes, Script};
use crate::facts::{facts_from_calls, MissionFacts};
use crate::lua40::calls40;
use crate::tables::{bf1_hunt_spec, MAPS};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[test]
fn identity_mapping_preserves_team_order_and_snow_variant() {
    let mut f1 = MissionFacts::default();
    f1.heroes.insert(2, "all_inf_lukeskywalkersnow".to_owned());
    f1.heroes.insert(1, "imp_inf_darthvader".to_owned());
    assert_eq!(
        mission_heroes("bf1", "con", &f1).unwrap(),
        vec![
            (1, "imp_hero_darthvader".to_owned()),
            (2, "all_hero_luke_pilot".to_owned()),
        ]
    );

    let mut f2 = MissionFacts::default();
    f2.heroes.insert(2, "rep_inf_macewindu".to_owned());
    f2.heroes.insert(1, "cis_inf_countdooku".to_owned());
    assert_eq!(
        mission_heroes("bf1", "con", &f2).unwrap(),
        vec![
            (1, "cis_hero_countdooku".to_owned()),
            (2, "rep_hero_macewindu".to_owned()),
        ]
    );

    let mut f3 = MissionFacts::default();
    f3.heroes.insert(1, "all_inf_lukeskywalker".to_owned());
    assert_eq!(
        mission_heroes("bf1", "con", &f3).unwrap(),
        vec![(1, "all_hero_luke_jedi".to_owned())]
    );

    let mut bad = MissionFacts::default();
    bad.heroes.insert(1, "unknown".to_owned());
    let err = mission_heroes("bf1", "con", &bad).unwrap_err().to_string();
    assert!(
        err.contains("unmapped BF1 hero"),
        "expected unmapped BF1 hero error, got: {err}"
    );
}

#[test]
fn hunt_has_no_heroes_and_bf2_keeps_authored_spellings() {
    let mut facts = MissionFacts::default();
    facts.heroes.insert(2, "rep_HERO_aalya".to_owned());
    facts.heroes.insert(1, "other".to_owned());
    assert_eq!(
        mission_heroes("bf2", "con", &facts).unwrap(),
        vec![(1, "other".to_owned()), (2, "rep_HERO_aalya".to_owned())]
    );
    assert_eq!(mission_heroes("bf1", "hunt", &facts).unwrap(), vec![]);
}

#[test]
fn owned_bf1_scripts_supply_all_56_assignments() {
    let Some(bf1_dir) = ps2_bf1_dir() else {
        eprintln!("SKIP: requires owned BF1 PS2 mission bytecode");
        return;
    };
    let ctx = ps2_only_ctx(bf1_dir, PathBuf::from("/missing-bf2"));

    let mut approved: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    approved.insert(
        "bes2a",
        BTreeMap::from([
            ("all", "all_hero_hansolo_tat"),
            ("imp", "imp_hero_bobafett"),
        ]),
    );
    approved.insert(
        "kam1c",
        BTreeMap::from([("rep", "rep_hero_obiwan"), ("cis", "cis_hero_jangofett")]),
    );
    approved.insert("kas1c", BTreeMap::from([("rep", "rep_hero_yoda")]));
    approved.insert("kas2i", BTreeMap::from([("all", "all_hero_chewbacca")]));
    approved.insert(
        "nab2c",
        BTreeMap::from([("rep", "rep_hero_obiwan"), ("cis", "cis_hero_darthmaul")]),
    );

    let mut count = 0usize;
    let mut snow = Vec::new();
    let mut changed = BTreeSet::new();

    for entry in MAPS {
        if entry.game != "bf1" {
            continue;
        }
        for &(era, _stem, script) in entry.eras {
            let Script::Lua40(proto) = ctx.load_ps2("bf1", script).unwrap().unwrap() else {
                panic!("expected Lua 4.0 script for {script}");
            };
            let calls = calls40(&proto).unwrap();
            let original = facts_from_calls(&calls).unwrap();
            let built = ctx
                .build_mission(entry.key, "bf1", era, script, false)
                .unwrap();
            let stock = mission_heroes("bf1", "con", &original).unwrap();
            let expected: Vec<(i64, String)> = stock
                .iter()
                .map(|(team, hero)| {
                    let team_name = original.names.get(team).map(String::as_str).unwrap_or("");
                    let mapped = approved
                        .get(script)
                        .and_then(|m| m.get(team_name))
                        .copied()
                        .unwrap_or(hero.as_str());
                    (*team, mapped.to_owned())
                })
                .collect();
            assert_eq!(built.heroes, expected, "{script}");
            if built.heroes != stock {
                changed.insert(script);
            }
            assert_eq!(built.heroes.len(), 2, "{script}");
            assert_eq!(
                built.classes,
                vec![
                    original.classes.get(&1).cloned().unwrap_or_default(),
                    original.classes.get(&2).cloned().unwrap_or_default(),
                ]
            );
            assert!(built.class_load_order.is_empty());
            for (team, hero) in &built.heroes {
                let prefix = hero.split('_').next().unwrap_or("");
                assert_eq!(prefix, built.teams[(*team - 1) as usize].0, "{script}");
                if hero == "all_hero_luke_pilot" {
                    snow.push(script);
                }
            }
            count += built.heroes.len();
        }
    }

    assert_eq!(count, 56);
    let expected_changed: BTreeSet<&str> = approved.keys().copied().collect();
    assert_eq!(changed, expected_changed);
    snow.sort();
    assert_eq!(snow, vec!["hot1i", "rhn1i"]);
}

#[test]
fn owned_bf1_hunt_adaptations_keep_heroes_out() {
    let Some(bf1_dir) = ps2_bf1_dir() else {
        eprintln!("SKIP: requires owned BF1 PS2 mission bytecode");
        return;
    };
    let ctx = ps2_only_ctx(bf1_dir, PathBuf::from("/missing-bf2"));
    let mut checked = 0usize;
    for entry in MAPS {
        if entry.game == "bf1" && bf1_hunt_spec(entry.key).is_some() {
            let era = if matches!(entry.key, "bf1_end1" | "tat1" | "bf1_tat2") {
                "gcw"
            } else {
                "cw"
            };
            let m = ctx.build_bf1_hunt(entry.key, era).unwrap();
            assert!(m.heroes.is_empty(), "{}", entry.key);
            checked += 1;
        }
    }
    assert_eq!(checked, 8, "every BF1 Hunt adaptation");
}
