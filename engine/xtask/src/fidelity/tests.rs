//! Unit tests ported from test_bot_census.py, test_calibrate_match_length.py,
//! test_human_profile.py, test_session_stats.py, and test_sweep_deaths.py.

use super::{
    bot_census as bc, bot_quality_report as bq, calibrate_match_length as cal, human_profile as hp,
    human_profile_cli as hpc, loop_spells as ls, session_stats as ss, sweep_seeds as sweep,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use tempfile::tempdir;

// ---------- test_bot_census.py ----------

const BC_TXT: &str = concat!(
    "tat1       team 1 wins at tick 10800 (360 s)  tickets 1/56  alive 1/24  y 11..48  cps 6  stuck_max 360  ",
    "hash 4871b3fe30099849\n",
    "bf1_yav2   no outcome after 60000 ticks  tickets 3/3\n"
);

const BC_ERR: &str = "\
recycle tat1: seed 42 tick 1 unit 2 gen 0 team 0 class 1 pos (0.0,0.0,0.0) leg x locus H1 floor_dy 0.0 steer idle objective none
relocate tat1: seed 42 tick 5 unit 3 team 1 from (0.0,0.0,0.0) to (1.0,0.0,0.0) locus H1 2.0 m
shares tat1: unit-s 100 | walk-in-place 0 (0.0 %) | stand20 60 in 6000 foot-s (1.00 %) [travel 60] | seated 0 (0.0 %) foot 6000 | top
behave tat1: foot-s 6000 | travel 3000 fight 1200 evade 0 capture 0 guard 0 board 0 follow 0 recover 120 pickup 0 none 0 overwatch 0 | B12 cover 60 at-position 600 of fight 1200 (5.0 %) modes none 0
hyst tat1: flips 40 kept 10 | wakes hit 1 near 2 seen 3 | wake changes []
deaths tat1: team0 kill 30 region 0 fall 0 vehicle 0 blast 0 | team1 kill 30 region 0 fall 0 vehicle 0 blast 0
d1 tat1 normal: thinks 1000 | human 0 far 0 (0.0 %) takes 0 far 0 | bot 400 far 8 (2.0 %) takes 40 far 1
levers tat1 normal: foot-min 100.0 thinks 1000 | reaction-wait 50 scope 5 | events flinch 20
think tat1: calls 9000 p50 1.5 p99 40.0 max 900.0 us | thinks 1000 p50 7.0 p99 160.0 | proxy calls 0 p50 0.0 p99 0.0
";

const BC_DC: &str = "\
d1 tat1 hard vs-human: thinks 100 | human 20 far 2 (10.0 %) takes 4 far 1 | bot 50 far 1 (2.0 %) takes 5 far 0
d1 tat1 normal: thinks 90 | human 0 far 0 (0.0 %) takes 0 far 0 | bot 40 far 4 (10.0 %) takes 4 far 0
d1 tat1 proxy normal: thinks 9 | human 0 far 0 (0.0 %) takes 0 far 0 | bot 9 far 9 (100.0 %) takes 1 far 1
levers tat1 hard vs-human: foot-min 10.0 thinks 100 | pick 5 | events flinch 3
think tat1: calls 10 p50 2.0 p99 30.0 max 50.0 us | thinks 5 p50 9.0 p99 99.0 | proxy calls 1 p50 3.0 p99 3.0
round tat1 s1 hard winner 0 margin -5 tickets 5/0  proxy 0 good kills 9 deaths 3 shots 1 hits 1 acc 1.000 life_s 9.0
round tat1 s2 hard winner 0 margin -5 tickets 5/0  proxy 1 good kills 9 deaths 3 shots 1 hits 1 acc 1.000 life_s 9.0
";

fn assert_close(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() < eps, "expected {a} ~= {b} (eps {eps})");
}

#[test]
fn bot_census_metrics() {
    let d = tempdir().unwrap();
    fs::write(d.path().join("sweep_s42.txt"), BC_TXT).unwrap();
    fs::write(d.path().join("sweep_s42.err"), BC_ERR).unwrap();
    let loaded = bc::load_dir(d.path(), 60000).unwrap();
    let merged = bc::merge(loaded.values());
    let m: HashMap<&str, bc::MetricVal> = bc::metrics(&merged).into_iter().collect();
    assert_eq!(
        (
            m["recycles"].as_f64() as i64,
            m["relocations"].as_f64() as i64,
            m["stand20 foot-s"].as_f64() as i64
        ),
        (1, 1, 60)
    );
    assert_close(m["recover % of foot"].as_f64(), 2.0, 1e-7);
    assert_close(m["B12 cover % of fight"].as_f64(), 5.0, 1e-7);
    assert_close(m["kills/min"].as_f64(), 60.0 / (70800.0 / 1800.0), 1e-7);
    assert_close(m["kills/foot-min"].as_f64(), 0.6, 1e-7);
    assert_close(m["flips/fight-min"].as_f64(), 2.0, 1e-7);
    assert_close(m["d1 bot far %"].as_f64(), 2.0, 1e-7);
    assert_eq!(m["think p99 us/think"].as_f64(), 160.0);
}

#[test]
fn bot_census_wilson() {
    let (lo, hi) = bc::wilson(50, 192);
    assert_close(lo, 20.3, 0.05);
    assert_close(hi, 32.7, 0.05);
}

#[test]
fn bot_census_wilson_is_rounded_once() {
    assert_eq!(bc::interval(46, 48), "86.0-98.8");
    assert_eq!(bc::interval(15, 48), "19.9-45.3");
}

#[test]
fn bot_census_band_is_two_block_difference() {
    let vals = [
        -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0,
    ];
    let sd = bc::stdev(&vals);
    assert_close(
        bc::band(&vals, 6, 6),
        2.0 * sd * (1.0f64 / 3.0).sqrt(),
        1e-9,
    );
    assert_close(
        bc::band(&vals, 6, 6),
        2.0 * (2.0 * sd / 12.0f64.sqrt()),
        1e-9,
    );
    assert_close(
        bc::band(&vals, 12, 12),
        2.0 * sd * (1.0f64 / 6.0).sqrt(),
        1e-9,
    );
}

#[test]
fn bot_census_selftest_holds_about_95_percent() {
    let (report, ok) = bc::selftest(2000, 7);
    assert!(ok, "{report}");
}

#[test]
fn bot_census_compare_uses_candidate_block_size() {
    let write_block = |d: &Path, items: &[(i64, usize)]| {
        for &(seed, n) in items {
            fs::write(d.join(format!("sweep_s{seed}.txt")), BC_TXT).unwrap();
            fs::write(
                d.join(format!("sweep_s{seed}.err")),
                "recycle tat1: seed 1\n".repeat(n),
            )
            .unwrap();
        }
    };
    let base = tempdir().unwrap();
    let other = tempdir().unwrap();
    let near = tempdir().unwrap();
    let far = tempdir().unwrap();
    write_block(
        base.path(),
        &[(42, 0), (43, 2), (44, 0), (45, 2), (46, 0), (47, 2)],
    );
    write_block(
        other.path(),
        &[(48, 1), (49, 1), (50, 0), (51, 2), (52, 2), (53, 0)],
    );
    write_block(
        near.path(),
        &[(42, 2), (43, 2), (44, 1), (45, 2), (46, 2), (47, 2)],
    );
    write_block(
        far.path(),
        &[(42, 3), (43, 2), (44, 2), (45, 2), (46, 2), (47, 3)],
    );
    let (text, _) = bc::compare(base.path(), near.path(), Some(other.path()), 60000).unwrap();
    assert!(
        text.contains("| recycles | 1 | 1.83 | +0.833 | 1.10 | inside |"),
        "{text}"
    );
    let (text, _) = bc::compare(base.path(), far.path(), Some(other.path()), 60000).unwrap();
    assert!(
        text.contains("| recycles | 1 | 2.33 | +1.333 | 1.10 | OUTSIDE |"),
        "{text}"
    );
}

#[test]
fn bot_census_timing_needs_band_clear_of_budget() {
    let d = tempdir().unwrap();
    let p = d.path().join("t.txt");
    fs::write(
        &p,
        "main 1 wall 30 s user 100.0 s\nbranch 1 wall 30 s user 101.0 s\n\
         main 2 wall 30 s user 104.0 s\nbranch 2 wall 30 s user 102.0 s\n",
    )
    .unwrap();
    let (text, verdict) = bc::timing(&p, "main", "branch", 5.0).unwrap();
    assert!(verdict.starts_with("unresolved"), "{text}");

    let mut content = fs::read_to_string(&p).unwrap();
    for n in 3..9 {
        content.push_str(&format!(
            "main {n} wall 30 s user 102.0 s\nbranch {n} wall 30 s user 101.5 s\n"
        ));
    }
    fs::write(&p, content).unwrap();
    let (text, verdict) = bc::timing(&p, "main", "branch", 5.0).unwrap();
    assert_eq!(verdict, "within budget", "{text}");
}

#[test]
fn bot_census_dc_keeps_census_with_round_and_splits_by_side() {
    let d = tempdir().unwrap();
    let p = d.path().join("dc.err");
    fs::write(&p, BC_DC).unwrap();
    let rs = bc::load_dc(&p).unwrap();
    let pairs: Vec<(i64, bool)> = rs.iter().map(|r| (r.side, r.won)).collect();
    assert_eq!(pairs, vec![(0, true), (1, false)]);
    assert_eq!(rs[0].lines.len(), 5);
    assert!(rs[1].lines.is_empty());
    let out = bc::dc(&p, None, None).unwrap();
    assert!(out.contains("| hard | 1/2 |"), "{out}");
    assert!(
        out.contains("| hard | 20 | 10.00 | 25.00 | 50 | 2.00 | 0.000 |"),
        "{out}"
    );
}

// ---------- test_calibrate_match_length.py ----------

fn sample_entry() -> cal::TableEntry {
    cal::TableEntry {
        map: "map".into(),
        cw: false,
        combatants: [16, 16],
        tickets: [150, 150],
    }
}

#[test]
fn cal_direct_round_inherits_scope_and_checks_setup() {
    let out = tempdir().unwrap();
    fs::create_dir_all(out.path().join("raw")).unwrap();
    let mut seen_cmd = Vec::new();
    let mut seen_env = HashMap::new();
    let row = cal::play_once_with(
        None,
        Path::new("/owned/round"),
        out.path(),
        false,
        &sample_entry(),
        0,
        100,
        100,
        cal::DEFAULT_TICKS,
        |cmd, env| {
            seen_cmd = cmd.to_vec();
            seen_env = env.clone();
            Ok(cal::ExecOutput {
                returncode: 0,
                stdout: "setup map combatants 16/16 tickets 150/150\nteam 0 wins at tick 12600\n"
                    .into(),
                stderr: "round map s1 normal proxy 0 good\n".into(),
            })
        },
    )
    .unwrap();
    assert_eq!(seen_cmd, vec!["/owned/round", "180000", "1", "map"]);
    assert_eq!(seen_env.get("SWEEP_THREADS").map(String::as_str), Some("1"));
    assert_eq!((row.finished, row.minutes.as_str()), (1, "7.0000"));
}

#[test]
fn cal_direct_round_refuses_different_defaults() {
    let out = tempdir().unwrap();
    fs::create_dir_all(out.path().join("raw")).unwrap();
    let err = cal::play_once_with(
        None,
        Path::new("/owned/round"),
        out.path(),
        false,
        &sample_entry(),
        0,
        100,
        100,
        cal::DEFAULT_TICKS,
        |_cmd, _env| {
            Ok(cal::ExecOutput {
                returncode: 0,
                stdout: "setup map combatants 16/16 tickets 200/200\n".into(),
                stderr: "round map s1 normal proxy 0 good\n".into(),
            })
        },
    )
    .unwrap_err();
    assert!(format!("{err}").contains("want"), "{err}");
}

#[test]
fn cal_raising_limit_retries_cached_censored_round() {
    let out = tempdir().unwrap();
    let raw = out.path().join("raw");
    fs::create_dir_all(&raw).unwrap();
    fs::write(
        raw.join("map_gcw_t100_r100.out"),
        "setup map combatants 16/16 tickets 150/150\nNO OUTCOME in 90000 ticks\n",
    )
    .unwrap();
    fs::write(
        raw.join("map_gcw_t100_r100.err"),
        "round map s1 normal proxy 0 good\n",
    )
    .unwrap();
    let mut ran_limit = String::new();
    let row = cal::play_once_with(
        None,
        Path::new("/owned/round"),
        out.path(),
        true,
        &sample_entry(),
        0,
        100,
        100,
        180_000,
        |cmd, _env| {
            ran_limit = cmd[1].clone();
            Ok(cal::ExecOutput {
                returncode: 0,
                stdout: "setup map combatants 16/16 tickets 150/150\nteam 0 wins at tick 100000\n"
                    .into(),
                stderr: "round map s1 normal proxy 0 good\n".into(),
            })
        },
    )
    .unwrap();
    assert_eq!(ran_limit, "180000");
    assert_eq!(row.finished, 1);
}

#[test]
fn cal_censored_cells_cannot_rewrite_model() {
    let out = tempdir().unwrap();
    let model = out.path().join("model.rs");
    fs::write(&model, "retained model").unwrap();
    let mut csv = String::from("team_pct,ticket_pct,combatants,tickets,finished,minutes\n");
    for (t, r) in cal::cells() {
        let fin = if t != 10 { 1 } else { 0 };
        let mins = if t != 10 { "7" } else { "" };
        csv.push_str(&format!("{t},{r},16/16,150/150,{fin},{mins}\n"));
    }
    fs::write(out.path().join("rounds.csv"), csv).unwrap();
    let err = cal::fit_to(out.path(), &model).unwrap_err();
    assert!(format!("{err}").contains("--ticks"), "{err}");
    assert_eq!(fs::read_to_string(&model).unwrap(), "retained model");
}

#[test]
fn cal_supplied_binary_copies_and_hashes_in_scope() {
    let tmp = tempdir().unwrap();
    let binary = tmp.path().join("round");
    fs::write(&binary, b"owned prebuilt binary").unwrap();
    let out = tmp.path().join("measurement");
    let (heavy, copied) =
        cal::prepare_binary(tmp.path(), &out, false, Some(&binary), true).unwrap();
    assert!(heavy.is_none());
    assert_eq!(fs::read(&copied).unwrap(), b"owned prebuilt binary");
    assert_eq!(
        fs::read_to_string(out.join("binary_sha256.txt"))
            .unwrap()
            .trim(),
        cal::sha256_file(&binary).unwrap()
    );
}

// ---------- test_human_profile.py ----------

fn hp_rows(class_change: bool) -> Vec<Value> {
    let mut r = vec![
        json!(["spawn", 10, 0, 0]),
        json!(["shot", 12, 1]),
        json!(["hit", 13, 0, 5, 1, 1, 60.0]),
        json!(["kill", 14, 0, 5, 1]),
    ];
    if class_change {
        r.push(json!(["spawn", 20, 3, 0]));
    }
    r.push(json!(["death", 30, 0]));
    r.push(json!(["spawn", 40, 0, 0]));
    r.push(json!(["shot", 45, 1]));
    r
}

#[test]
fn human_profile_class_change_is_not_new_life() {
    let head = json!({"kind": "header", "unit": 0, "team": 0});
    let end = json!({"kind": "end", "tick": 50});
    let t = hp::tally(&head, &hp_rows(true), &end, false);
    assert_eq!(t.lives.len(), 2);
    assert_eq!(t.alive_ticks, 30);
    assert_eq!((t.shots, t.kills, t.deaths, t.hits), (2, 1, 1, 1));
}

#[test]
fn human_profile_respawns_only() {
    let head = json!({"kind": "header", "unit": 0, "team": 0});
    let end = json!({"kind": "end", "tick": 50});
    let t = hp::tally(&head, &hp_rows(false), &end, false);
    assert_eq!(t.lives.len(), 2);
    assert_eq!(t.alive_ticks, 30);
    assert_eq!((t.shots, t.kills, t.deaths, t.hits), (2, 1, 1, 1));
}

#[test]
fn human_profile_rounds_play_16_per_side_on_mission_tickets() {
    let head = json!({"team": 0, "map": "bf1_nab2"});
    let base_env: HashMap<String, String> = HashMap::new();
    let mut seen = HashMap::new();
    hpc::run_round_with(
        Path::new("bin"),
        &head,
        "good",
        &Vec::new(),
        1,
        Path::new("/nonexistent"),
        None,
        60000,
        &base_env,
        |_cmd, env| {
            seen = env.clone();
        },
    );
    assert_eq!(seen.get("SWEEP_COMBATANTS").map(String::as_str), Some("16"));
    assert_eq!(
        seen.get("SWEEP_MISSION_TICKETS").map(String::as_str),
        Some("1")
    );
    assert!(!seen.contains_key("SWEEP_NOFILL"));
}

// ---------- test_session_stats.py ----------

fn ss_round() -> Value {
    serde_json::from_str(
        r#"{
        "schema": 3, "reason": "outcome", "role": "single", "map": "tat2", "mode": "con", "era": "gcw",
        "tier": "normal", "winner_team": 0, "humans_won": true, "humans_team": 0, "humans": [{"unit": 0}],
        "final_score": [10, 0], "duration_s": 300, "tick_hz": 30,
        "round_award_winners": {"bantha_fodder": {"unit": 1, "count": 2}},
        "players": [
            {
                "unit": 0, "human": true, "team": 0, "side": "all",
                "kills": 5, "deaths": 1, "score": 12, "hero_kills": 3, "hero_deaths": 0, "hero_score": 7,
                "time_s": 60.0, "hero_time_s": 30.0,
                "weapons": {"all_weap_inf_rifle": {"shots": 10, "throws": 0, "hits": 4, "kills": 2,
                    "team_kills": 0, "damage_dealt": 200.0, "vehicle_damage_dealt": 0.0}},
                "hero_weapons": {"all_weap_lightsaber": {"shots": 0, "throws": 0, "hits": 6, "kills": 3,
                    "team_kills": 0, "damage_dealt": 900.0, "vehicle_damage_dealt": 0.0}},
                "by_class": {
                    "all_inf_rifleman": {"hero": false, "lives": 2, "kills": 2, "deaths": 1, "alive_s": 30.0},
                    "all_hero_luke": {"hero": true, "lives": 1, "kills": 3, "deaths": 0, "alive_s": 30.0}
                },
                "vehicles": {"all_hover_combatspeeder": {"time_s": 20.0, "kills": 1, "deaths": 0}},
                "vehicles_destroyed": {"imp_hover_fightertank": 1},
                "deaths_by": {"enemy": 1}, "kills_of_humans": 0, "kills_of_bots": 5,
                "deaths_to_humans": 0, "deaths_to_bots": 1,
                "medals_earned": {"frenzy": 1}, "awards_activated": [{"tick": 90, "award": "frenzy"}],
                "who": "local"
            },
            {
                "unit": 1, "human": false, "team": 1, "side": "imp",
                "kills": 1, "deaths": 2, "score": 2, "hero_kills": 0, "hero_deaths": 0, "hero_score": 0,
                "time_s": 60.0, "hero_time_s": 0.0,
                "weapons": {"imp_weap_inf_rifle": {"shots": 30, "throws": 0, "hits": 6, "kills": 1,
                    "team_kills": 0, "damage_dealt": 120.0, "vehicle_damage_dealt": 0.0}},
                "hero_weapons": {},
                "by_class": {"imp_inf_rifleman": {"hero": false, "lives": 3, "kills": 1, "deaths": 2, "alive_s": 60.0}},
                "vehicles": {}, "vehicles_destroyed": {},
                "deaths_by": {"enemy": 1, "enemy_hero": 1}, "kills_of_humans": 1, "kills_of_bots": 0,
                "deaths_to_humans": 2, "deaths_to_bots": 0,
                "medals_earned": null, "awards_activated": [], "who": "bot"
            }
        ]
    }"#,
    )
    .unwrap()
}

#[test]
fn session_stats_tables_split_heroes_and_who() {
    let t = ss::tuning(&[ss_round()], false);
    assert_eq!(t.get("rounds").unwrap().as_i64(), Some(1));
    let rifle = t
        .get("weapons")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w.get("weapon").unwrap().as_str() == Some("all_weap_inf_rifle"))
        .unwrap();
    assert_eq!(rifle.get("who").unwrap().as_str(), Some("human"));
    assert_eq!(rifle.get("kills").unwrap().as_i64(), Some(2));
    assert_close(rifle.get("accuracy").unwrap().as_f64().unwrap(), 0.4, 1e-9);
    assert_eq!(
        t.get("hero_weapons").unwrap().as_array().unwrap()[0]
            .get("weapon")
            .unwrap()
            .as_str(),
        Some("all_weap_lightsaber")
    );
    assert!(t
        .get("classes")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c.get("hero").unwrap().as_bool() == Some(true)));
    let all_h = t
        .get("factions")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f.get("side").unwrap().as_str() == Some("all"))
        .unwrap();
    assert_eq!(
        (
            all_h.get("kills").unwrap().as_i64(),
            all_h.get("won").unwrap().as_i64(),
            all_h.get("rounds").unwrap().as_i64()
        ),
        (Some(5), Some(1), Some(1))
    );
    let speeder = t
        .get("vehicles")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v.get("vehicle").unwrap().as_str() == Some("all_hover_combatspeeder"))
        .unwrap();
    assert_eq!(speeder.get("kills").unwrap().as_i64(), Some(1));
    let tank = t
        .get("vehicles")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v.get("vehicle").unwrap().as_str() == Some("imp_hover_fightertank"))
        .unwrap();
    assert_eq!(tank.get("destroyed").unwrap().as_i64(), Some(1));
    assert_eq!(t.get("medals_earned").unwrap().as_array().unwrap().len(), 1);
    let ra = &t.get("round_awards").unwrap().as_array().unwrap()[0];
    assert_eq!(ra.get("award").unwrap().as_str(), Some("bantha_fodder"));
    assert_eq!(ra.get("who").unwrap().as_str(), Some("bot"));
    assert_eq!(ra.get("won").unwrap().as_i64(), Some(1));
}

#[test]
fn session_stats_multi_hit_weapons_have_no_accuracy() {
    let mut r = ss_round();
    let w = r["players"][1]["weapons"].as_object_mut().unwrap();
    w.insert(
        "tur_weap_beam".into(),
        json!({"shots": 2, "hits": 24, "kills": 1, "estimated_hits": 3, "estimated_kills": 1}),
    );
    w.insert(
        "imp_weap_emitter".into(),
        json!({"shots": 10, "hits": 4, "multi_hit": true}),
    );
    w.get_mut("imp_weap_inf_rifle")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert("estimated_hits".into(), json!(2));
    let t = ss::tuning(&[r.clone(), r], false);
    let by_w: HashMap<&str, &ss::JVal> = t
        .get("weapons")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x.get("weapon").unwrap().as_str().unwrap(), x))
        .collect();
    assert!(by_w["tur_weap_beam"].get("accuracy").unwrap().is_null());
    assert!(by_w["imp_weap_emitter"].get("accuracy").unwrap().is_null());
    assert_close(
        by_w["imp_weap_inf_rifle"]
            .get("accuracy")
            .unwrap()
            .as_f64()
            .unwrap(),
        0.2,
        1e-9,
    );
    assert_eq!(
        (
            by_w["tur_weap_beam"].get("est_hits").unwrap().as_i64(),
            by_w["tur_weap_beam"].get("est_kills").unwrap().as_i64()
        ),
        (Some(6), Some(2))
    );
    assert_eq!(
        by_w["imp_weap_inf_rifle"].get("est_hits").unwrap().as_i64(),
        Some(4)
    );
}

#[test]
fn session_stats_no_heroes_drops_hero_turns() {
    let t = ss::tuning(&[ss_round()], true);
    assert!(t
        .get("hero_weapons")
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
    assert!(!t
        .get("classes")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c.get("hero").unwrap().as_bool() == Some(true)));
    let all_h = t
        .get("factions")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f.get("side").unwrap().as_str() == Some("all"))
        .unwrap();
    assert_eq!(
        (
            all_h.get("kills").unwrap().as_i64(),
            all_h.get("score").unwrap().as_i64()
        ),
        (Some(2), Some(5))
    );
    assert!(!t
        .get("deaths_by")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d.get("cause").unwrap().as_str() == Some("enemy_hero")));
}

#[test]
fn session_stats_cli_groups_by_mode_and_skips_headless() {
    let d = tempdir().unwrap();
    let r = ss_round();
    fs::write(d.path().join("a.json"), serde_json::to_string(&r).unwrap()).unwrap();
    let mut r2 = r;
    r2["role"] = json!("headless");
    r2["seed"] = json!(9);
    fs::write(d.path().join("b.json"), serde_json::to_string(&r2).unwrap()).unwrap();
    let res = ss::run_summary(d.path(), true, false, false, false, false, 0);
    let v: Value = serde_json::from_str(&res.stdout).unwrap();
    let groups = v["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["map"], "tat2");
    assert_eq!(groups[0]["mode"], "con");
    assert_eq!(groups[0]["rounds"], 1);
    assert_eq!(v["tuning"]["rounds"], 1);

    let text = ss::run_summary(d.path(), false, false, false, false, false, 3).stdout;
    assert!(text.contains("weapons (most kills first)"), "{text}");
}

// ---------- test_sweep_deaths.py ----------

const LEGACY_DEATHS: &str = concat!(
    "deaths fixture: team0 kill 1 region 2 fall 3 vehicle 4 blast 5 ",
    "floor 6 under 7 lost 8 stalled 9 | team1 kill 10 region 20 fall 30 ",
    "vehicle 40 blast 50 floor 60 under 70 lost 80 stalled 90"
);

const CURRENT_DEATHS: &str = concat!(
    "deaths fixture: team0 kill 1 region 2 fall 3 vehicle 4 blast 5 ",
    "floor 6 under 7 lost 8 stalled 9 suicide 10 hero_exhausted 11 | ",
    "team1 kill 101 region 102 fall 103 vehicle 104 blast 105 floor 106 ",
    "under 107 lost 108 stalled 109 suicide 110 hero_exhausted 111"
);

fn parse_err_line(line: &str) -> HashMap<String, sweep::StderrData> {
    let d = tempdir().unwrap();
    let p = d.path().join("seed.err");
    fs::write(&p, format!("{line}\n")).unwrap();
    sweep::parse_stderr(&p).unwrap()
}

#[test]
fn sweep_deaths_historical_five_eight_nine_cause_rows() {
    for width in [5usize, 8, 9] {
        let mut line = LEGACY_DEATHS.to_string();
        if width == 5 {
            line = line.replace(" floor 6 under 7 lost 8", "");
            line = line.replace(" floor 60 under 70 lost 80", "");
        }
        if width < 9 {
            line = line.replace(" stalled 90", "").replace(" stalled 9", "");
        }
        let parsed = parse_err_line(&line);
        let deaths = parsed["fixture"].deaths.unwrap();
        let expected = [11, 22, 33, 44, 55, 66, 77, 88, 99];
        assert_eq!(&deaths[..width], &expected[..width]);
        assert!(deaths[width..].iter().all(|&v| v == 0));
    }
}

#[test]
fn sweep_deaths_eleven_cause_rows_keep_new_counters() {
    let parsed = parse_err_line(CURRENT_DEATHS);
    assert_eq!(
        parsed["fixture"].deaths.unwrap(),
        [102, 104, 106, 108, 110, 112, 114, 116, 118, 120, 122]
    );
}

#[test]
fn sweep_deaths_stalled_index_and_mixed_aggregation() {
    assert_eq!(sweep::STALLED, 8);
    let stdout = vec![(
        "fixture".to_string(),
        sweep::StdoutRow {
            finished: true,
            winner: Some(0),
            tick: Some(90),
            stuck_max: Some(0),
            line: String::new(),
        },
    )];
    let old = parse_err_line(LEGACY_DEATHS);
    let new = parse_err_line(CURRENT_DEATHS);
    let mut run = BTreeMap::new();
    run.insert(1, (stdout.clone(), old));
    run.insert(2, (stdout, new));
    let stats = sweep::per_map(&run);
    let (_, st) = stats.iter().find(|(k, _)| k == "fixture").unwrap();
    let d = st.deaths.unwrap();
    assert_eq!(d, [113, 126, 139, 152, 165, 178, 191, 204, 217, 120, 122]);
    assert_eq!(d[sweep::STALLED], 217);
}

#[test]
fn sweep_deaths_fmt_includes_suicide_and_exhaustion() {
    let d = [100, 0, 0, 0, 0, 0, 0, 0, 17, 23, 31];
    assert_eq!(
        sweep::fmt_deaths(Some(&d)),
        (
            "100".to_string(),
            "71 (17 stalled, 23 suicide, 31 hero_exhausted)".to_string(),
            "42 %".to_string()
        )
    );
}

#[test]
fn sweep_deaths_report_only_preserves_new_causes() {
    let d = tempdir().unwrap();
    fs::write(
        d.path().join("sweep_s1.txt"),
        "fixture team 0 wins at tick 90 stuck_max 0\n",
    )
    .unwrap();
    fs::write(d.path().join("sweep_s1.err"), format!("{CURRENT_DEATHS}\n")).unwrap();
    let rc = sweep::run(vec![
        "--out".into(),
        d.path().to_string_lossy().into_owned(),
        "--report-only".into(),
        "--seeds".into(),
        "1".into(),
    ])
    .unwrap();
    assert_eq!(rc, 0);
    let report = fs::read_to_string(d.path().join("seeds.md")).unwrap();
    assert!(report.contains("120 suicide"), "{report}");
    assert!(report.contains("122 hero_exhausted"), "{report}");
    assert!(report.contains("suicide = confirmed Respawn"), "{report}");
    assert!(
        report.contains("hero_exhausted = hero time drain with no credited attacker"),
        "{report}"
    );
}

fn ctf_row(winner: Option<i64>, points: (i64, i64)) -> sweep::CtfRow {
    sweep::CtfRow {
        points,
        limits: (5, 5),
        winner,
        by_points: false,
        pickups: (0, 0),
        timeouts: 0,
        stalls: (0, 0),
    }
}

#[test]
fn ctf_band_draws_with_no_captures_are_no_play() {
    let rows = vec![ctf_row(None, (0, 0)); 8];
    assert_eq!(sweep::ctf_band(&rows), "no play");
}

#[test]
fn ctf_band_under_one_capture_a_round_is_no_play() {
    let mut rows = vec![ctf_row(Some(0), (1, 0))];
    rows.extend(vec![ctf_row(None, (0, 0)); 7]);
    assert_eq!(sweep::ctf_band(&rows), "no play");
}

#[test]
fn ctf_band_scored_draws_and_wins() {
    assert_eq!(sweep::ctf_band(&vec![ctf_row(None, (2, 2)); 8]), "in");
    let mut even = vec![ctf_row(Some(0), (5, 1)); 4];
    even.extend(vec![ctf_row(Some(1), (1, 5)); 4]);
    assert_eq!(sweep::ctf_band(&even), "in");
    let mut lopsided = vec![ctf_row(Some(1), (0, 5)); 6];
    lopsided.extend(vec![ctf_row(None, (0, 0)); 2]);
    assert_eq!(sweep::ctf_band(&lopsided), "OUT");
}

#[test]
fn ctf_parse_reads_timeouts_and_stalled_carriers() {
    let d = tempdir().unwrap();
    let p = d.path().join("ctf.txt");
    fs::write(
        &p,
        "    ctf bf2_hot1: points 0/1 limits 5/5 result team 1 by points at tick 36000 pickups 9/8 drops 9/7 timeouts 2 stalls 3/18\n\
         \x20   ctf bf2_cor1: points 5/0 limits 5/5 result team 0 at tick 17766 pickups 27/0 drops 22/0 timeouts 0\n",
    )
    .unwrap();
    let rows: HashMap<String, sweep::CtfRow> = sweep::parse_ctf(&p).unwrap().into_iter().collect();
    assert_eq!(rows["bf2_hot1"].timeouts, 2);
    assert_eq!(rows["bf2_hot1"].stalls, (3, 18));
    assert_eq!(rows["bf2_hot1"].winner, Some(1));
    assert_eq!(rows["bf2_cor1"].timeouts, 0);
    assert_eq!(rows["bf2_cor1"].stalls, (0, 0));
}

#[test]
fn bot_quality_selftest_passes() {
    let (out, ok) = bq::selftest();
    assert!(ok, "{out}");
}

#[test]
fn loop_spells_counts_loop_spell() {
    let d = tempdir().unwrap();
    let mut csv = String::from("t,unit,gen,x,y,z,beh,veh,human,team,target,cp,steer,slide\n");
    for tick in 0..81 {
        csv.push_str(&format!(
            "{},0,0,0,0,0,recover,-1,0,0,-1,0,clear,0\n",
            tick as f64 / 4.0
        ));
    }
    let p = d.path().join("a_s1.csv");
    fs::write(&p, csv).unwrap();
    let spells = ls::measure_file(&p, 20.0, false).unwrap();
    assert_eq!(spells.len(), 1);
    assert!(spells[0].is_loop);
    assert_eq!(spells[0].recover_eps, 1);
}

// ---------- review fixes: Python number text and grid order ----------

#[test]
fn py_sum_matches_python_compensated_sum() {
    // Python 3.12+: sum([0.1] * 10) == 1.0; a plain fold gives 0.9999999999999999.
    assert_eq!(super::py_sum([0.1; 10]), 1.0);
    assert_eq!(super::py_sum([]), 0.0);
}

#[test]
fn py_float_matches_python_str() {
    assert_eq!(super::py_float(1.0), "1.0");
    assert_eq!(super::py_float(0.5), "0.5");
    assert_eq!(super::py_float(202.5), "202.5");
    assert_eq!(super::py_float(1e-5), "1e-05");
    assert_eq!(super::py_float(1e16), "1e+16");
    assert_eq!(super::py_float(f64::NAN), "nan");
}

#[test]
fn calibrate_proxy_spec_keeps_grid_order() {
    let head = json!({"team": 1, "map": "bf1_nab2"});
    let point: hpc::Point = vec![
        ("skill".into(), "16".into()),
        ("reaction".into(), "6".into()),
    ];
    let env = hpc::build_round_env(
        &head,
        "good",
        &point,
        Path::new("out"),
        None,
        &HashMap::new(),
    );
    assert_eq!(
        env.get("SWEEP_PROXY").map(String::as_str),
        Some("1:good,skill=16,reaction=6")
    );
}

#[test]
fn bot_census_two_block_counts_stay_integers() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    for d in [a.path(), b.path()] {
        fs::write(d.join("sweep_s1.txt"), BC_TXT).unwrap();
        fs::write(d.join("sweep_s1.err"), BC_ERR).unwrap();
    }
    let out = bc::census(a.path(), Some(b.path()), 60000).unwrap();
    let row = out.lines().find(|l| l.starts_with("| recycles |")).unwrap();
    assert_eq!(row, "| recycles | 1 | 1 | 1 | 0 | - | 0 |");
}
