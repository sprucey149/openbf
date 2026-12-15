//! One-player gate (issue #194, splitscreen phase 0; ported from scripts/one_player_gate.py).
//!
//! Runs the game's own battle setup headless on three maps with one scripted human
//! (OPENBF_BENCH_PLAYER=script: spawn screens, walking, turning, firing, jumping, reloading, the
//! weapon switch, the action key, respawn) and compares the sim hash every 30 ticks with the
//! committed rows in engine/crates/game/tests/data/one_player_gate.json. A refactor of the player
//! path (WalkSim, input, the render split) must leave every row unchanged.
//!
//!     cargo xtask sim one-player-gate [--bin engine/target/release/game] [--assets DIR] [--update]
//!
//! A change that is meant to move the rows (a sim rule change) reruns with --update and says why
//! in its commit. The gate also fails if a scenario recorded with a death no longer has one, so a
//! script that stops reaching a death cannot pass quietly.
//!
//! Re-pins, newest first (what moved and why):
//! - card BNDY2 (the boundary for every unit) and issue #202 (destroyable objectives), approved by
//!   The maintainer 2026-12-10. BNDY2 keeps every tactical position (ai/tactic.rs Builder::stand)
//!   inside the map's boundary: bf1_hot1 loses 20 positions and bf1_tat2 42. The table renumbers,
//!   so each bot's per-position bias re-rolls: bf1_hot1's first Tactician grant, sim tick 855,
//!   takes (-136.49, 2.69, -14.39) instead of (-137.25, 2.57, -14.90), and the row moves from the
//!   tick-870 sample. The positions are in the digest's nav group, so the LAN soak digest moved
//!   524ccf69f1e4a6ca -> ec05ab3c3b053ff9; #202 then added destroyable, station and kill_region
//!   to the post table (props group) -> d02f558d9373b20e. bf2_uta1, bf2_spa1, the deaths and
//!   spawns, and the soak's tick and check counts did not move.
//! - issue #193 (bots aim at the hit area): a bot's aim point and the sight ray it shares with
//!   perception moved onto the target's bolt prims. bf1_hot1 moves from tick 810 and bf2_uta1
//!   from tick 780; space assault, the deaths and spawns and the LAN soak digest did not move.
//! - public pull request #195 (two-flag CTF, saber hit rework, mods, VR): the LAN soak's static
//!   digest only. Lightsaber weapons gained hand_edges (the hilt-to-hand segments the reworked
//!   saber hits test), a new field of the weapons digest group. The three scenarios' sim hashes,
//!   deaths and spawns did not move.

use crate::util::{repo_root, Args};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const GOLDEN_REL: &str = "engine/crates/game/tests/data/one_player_gate.json";
const SCENARIOS: [(&str, &str); 3] = [
    ("bf1_hot1", "con"),
    ("bf2_uta1", "con"),
    ("bf2_spa1", "ass"),
];
const SEED: &str = "1";
const AI: &str = "8";
const TICKS: &str = "900";

fn temp_dir(prefix: &str) -> Result<PathBuf> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{ts}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn tail(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > 800 {
        chars[chars.len() - 800..].iter().collect()
    } else {
        s.into_owned()
    }
}

fn run_scenario(bin: &Path, assets: &Path, map_name: &str, mode: &str) -> Result<Value> {
    let tmp = temp_dir("one_player_bench")?;
    let out = tmp.join("bench.json");
    let res = Command::new(bin)
        .args([
            "--map",
            &assets.join(map_name).to_string_lossy(),
            "--mode",
            mode,
            "--bench",
            "--bench-ticks",
            TICKS,
            "--bench-frames",
            "0",
            "--ai",
            AI,
            "--seed",
            SEED,
        ])
        .env("OPENBF_BENCH_DETAIL", &out)
        .env("OPENBF_BENCH_PLAYER", "script")
        .output()?;
    if !res.status.success() || !out.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!(
            "{map_name}: bench failed\n{}\n{}",
            tail(&res.stdout),
            tail(&res.stderr)
        );
    }
    let r: Value = serde_json::from_str(&std::fs::read_to_string(&out)?)?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(json!({
        "initial_hash": r["initial_hash"],
        "sim_hash": r["sim_hash"],
        "tick_hashes": r["tick_hashes"],
        "player_deaths": r["player_deaths"],
        "player_spawns": r["player_spawns"],
    }))
}

fn run_soak(bin: &Path, assets: &Path) -> Result<Value> {
    let tmp = temp_dir("one_player_soak")?;
    let out = tmp.join("soak.json");
    let missions = assets
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("missions");
    let res = Command::new(bin)
        .args([
            "--net-soak",
            "--assets",
            &assets.to_string_lossy(),
            "--missions",
            &missions.to_string_lossy(),
            "--ticks",
            "1500",
            "--seed",
            "1",
            "--out",
            &out.to_string_lossy(),
        ])
        .output()?;
    if !out.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
        bail!(
            "net-soak failed to run\n{}\n{}",
            tail(&res.stdout),
            tail(&res.stderr)
        );
    }
    let r: Value = serde_json::from_str(&std::fs::read_to_string(&out)?)?;
    let _ = std::fs::remove_dir_all(&tmp);
    let failures_empty = r["failures"].as_array().is_some_and(Vec::is_empty);
    let ok = res.status.success()
        && failures_empty
        && r["mismatches"].as_i64() == Some(0)
        && r["desync_events"].as_i64() == Some(0)
        && r["static_digests_equal"].as_bool() == Some(true);
    Ok(json!({
        "ok": ok,
        "ticks": r["ticks"],
        "hash_checks": r["hash_checks"],
        "static_digest": r["static_digest"],
        "map": r["map"],
    }))
}

/// Format JSON matching Python json.dumps(value, indent=1, sort_keys=True) + "\n".
pub fn dumps_indent1_sorted(val: &Value) -> String {
    fn write_val(v: &Value, out: &mut String, depth: usize) {
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => out.push_str(&n.to_string()),
            Value::String(s) => out.push_str(&serde_json::to_string(s).unwrap()),
            Value::Array(arr) => {
                if arr.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push('[');
                for (i, item) in arr.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push('\n');
                    for _ in 0..=depth {
                        out.push(' ');
                    }
                    write_val(item, out, depth + 1);
                }
                out.push('\n');
                for _ in 0..depth {
                    out.push(' ');
                }
                out.push(']');
            }
            Value::Object(map) => {
                if map.is_empty() {
                    out.push_str("{}");
                    return;
                }
                let sorted: BTreeMap<&String, &Value> = map.iter().collect();
                out.push('{');
                for (i, (k, val)) in sorted.into_iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push('\n');
                    for _ in 0..=depth {
                        out.push(' ');
                    }
                    out.push_str(&serde_json::to_string(k).unwrap());
                    out.push_str(": ");
                    write_val(val, out, depth + 1);
                }
                out.push('\n');
                for _ in 0..depth {
                    out.push(' ');
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    write_val(val, &mut out, 0);
    out.push('\n');
    out
}

pub fn check_against(got: &Map<String, Value>, want: &Map<String, Value>) -> Vec<String> {
    let mut bad = Vec::new();
    for (k, w) in want {
        let Some(g) = got.get(k) else {
            bad.push(format!("{k}: not run"));
            continue;
        };
        if k == "lan_soak" {
            if g.get("ok").and_then(Value::as_bool) != Some(true) {
                bad.push("lan_soak: the soak reported a failure, mismatch or desync".into());
            }
            if g != w {
                bad.push(format!(
                    "lan_soak: differs from the pinned run ({g} vs {w})"
                ));
            }
            continue;
        }
        if g.get("tick_hashes") != w.get("tick_hashes")
            || g.get("initial_hash") != w.get("initial_hash")
        {
            let first = g
                .get("tick_hashes")
                .and_then(Value::as_array)
                .zip(w.get("tick_hashes").and_then(Value::as_array))
                .and_then(|(ga, wa)| {
                    ga.iter()
                        .zip(wa.iter())
                        .find(|(a, b)| a != b)
                        .and_then(|(_, b)| b.as_array()?.first()?.as_i64())
                });
            let suffix = match first {
                Some(t) => format!(", first at tick {t}"),
                None => String::new(),
            };
            bad.push(format!("{k}: hashes differ{suffix}"));
        }
        let wd = w.get("player_deaths").and_then(Value::as_i64).unwrap_or(0);
        let gd = g.get("player_deaths").and_then(Value::as_i64).unwrap_or(0);
        if wd > 0 && gd == 0 {
            bad.push(format!("{k}: the script no longer reaches a death"));
        }
    }
    bad
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut p = Args::new(args);
    if p.flag("-h") || p.flag("--help") {
        println!(
            "usage: cargo xtask sim one-player-gate [--bin engine/target/release/game] [--assets DIR] [--update]"
        );
        return Ok(0);
    }
    let root = repo_root();
    let bin = p
        .value("--bin")?
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("engine/target/release/game"));
    let assets = p
        .value("--assets")?
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("engine/assets_baked"));
    let update = p.flag("--update");
    p.positional(0, "")?;

    let mut got = Map::new();
    for (m, mode) in SCENARIOS {
        let key = format!("{m}:{mode}");
        let v = run_scenario(&bin, &assets, m, mode)?;
        println!(
            "{key}: sim {} deaths {} spawns {}",
            v["sim_hash"].as_str().unwrap_or(""),
            v["player_deaths"],
            v["player_spawns"]
        );
        got.insert(key, v);
    }
    let soak = run_soak(&bin, &assets)?;
    println!("lan_soak: {soak}");
    got.insert("lan_soak".into(), soak);

    let golden_path = root.join(GOLDEN_REL);
    if update {
        let text = dumps_indent1_sorted(&Value::Object(got));
        std::fs::write(&golden_path, text)?;
        println!("wrote {GOLDEN_REL}");
        return Ok(0);
    }
    let want: Value = serde_json::from_str(&std::fs::read_to_string(&golden_path)?)?;
    let want_map = want
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("one_player_gate.json root must be an object"))?;
    let bad = check_against(&got, want_map);
    if !bad.is_empty() {
        eprintln!("one-player gate FAILED:\n  {}", bad.join("\n  "));
        return Ok(1);
    }
    println!("one-player gate: every row matches");
    Ok(0)
}
