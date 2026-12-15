//! Pinned whole-round sim hashes for space, ground CTF, and ground proxy maps
//! (ported from scripts/round_goldens.py).

use crate::util::{repo_root, usage};
use anyhow::{bail, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const PINS_REL: &str = "engine/artifacts/loop/round_goldens.toml";
pub const SPACE_SEED: u32 = 42;
pub const SPACE_TICKS: u32 = 9000;
pub const SPACE_CHECKPOINTS: [u32; 4] = [1800, 3600, 5400, 9000];
const SPACE: [(&str, &str, &str); 2] = [
    ("spa1_ass", "bf2_spa1", "ass"),
    ("spa1_1flag", "bf2_spa1", "1flag"),
];
const GROUND_CTF: [(&str, &str, &str, &str); 2] = [
    ("bf2_kas2_ctf", "bf2_kas2", "ctf", "bf2_kas2_ctf.ron"),
    (
        "bf2_yav1_1flag",
        "bf2_yav1",
        "1flag",
        "bf2_yav1_1flag_cw.ron",
    ),
];
const GROUND_SEED: u32 = 1;
const GROUND_MAX_TICKS: u32 = 90000;
const GROUND_EVERY: u32 = 3000;
const GROUND_MAPS: [&str; 3] = ["bf1_yav2", "tat1", "bf1_nab2"];
const GROUND_TIERS: [&str; 4] = ["easy", "normal", "hard", "elite"];
const SPACE_COPIED: [&str; 4] = ["classes", "common_bf2", "side_bf2", "core_bf2"];

/// Full help: what each golden runs, the verdicts, re-bless rules and inputs.
const HELP_TEXT: &str = "\
usage: cargo xtask sim round-goldens [--tree DIR] [--target DIR] [--pins FILE] [--only NAME|KIND ...]
         [--jobs N] [--out DIR] [--bless] [--space-assets DIR] [--space-missions DIR]
         [--ground-assets DIR] [--ground-missions DIR] [--make-space-inputs DIR] [--bake PATH]

Pinned whole-round sim hashes for space and ground. Each golden is one seeded headless round;
its Sim::hash at fixed ticks is compared with a pin.

  space  bf2_spa1 Space Assault and bf2_spa1 one-flag CTF, bots only, Normal, seed 42, 9000 ticks,
         through game --sim-trace ... --no-human --state-hashes. Pinned at ticks 1800, 3600, 5400
         and 9000. Inputs: a space bake and space missions (--space-assets / --space-missions, or
         the pins file's [inputs], or OPENBF_SPACE_ASSETS / OPENBF_SPACE_MISSIONS).
  ground bf1_yav2, tat1 and bf1_nab2, GCW, one full round per tier (easy, normal, hard, elite),
         seed 1, 16 a side, a Good human proxy on team 0: round_to_outcome 90000 1 MAP.
         Pinned every 3000 ticks and at the round's end. Inputs: the tree's engine/assets_baked and
         engine/missions (--ground-assets / --ground-missions).
  ctf    bf2_kas2 2-flag CTF and bf2_yav1 1-flag CTF, bots only, Normal, seed 42, 9000 ticks, on the
         space rows' runner and ticks. Inputs: the ground assets and missions.

Verdicts, one row per golden:
  PASS   every pinned hash matches.
  MOVED  a hash differs and a second run gives the same hashes (a real change).
  FAIL   a missing binary, map, mission or pin; a run that failed or printed no hash; a second run
         that differs (nondeterminism); or the inputs' world fingerprint differs from the pin's
         (inputs changed: re-bless). Missing inputs FAIL; nothing is skipped.
Exit: 0 all PASS, 3 some MOVED and none FAIL, 1 any FAIL. --out DIR keeps the logs and results.json.

Build first: cargo build --release -p game --bin game --example round_to_outcome.

Re-bless: --bless never writes the pins; it prints them and refuses (exit 1) unless both runs of
every golden agree. Replacing the pins file needs a card that declares the move and the
maintainer's approval; moving a space pin also needs the space owner's agreement. After an input
change (a rebake makes every ground golden FAIL inputs changed), bless with a binary built from
main, then check the branch against those pins: a branch binary would fold its own behaviour
change into the new pins.

Inputs, and recovering them:
  ground  the tree's shared bake, engine/assets_baked and engine/missions (scripts/rebake.sh).
  space   a folder of their own, named in the pins file's [inputs]. Rebuild with
          --make-space-inputs DIR: bakes bf2_spa1 PS2-only from extracted/bf2, copies classes,
          common_bf2, side_bf2 and core_bf2 from the shared bake, and runs missiongen --space
          --ps2-only into DIR/missions. Needs the bake binary (--bake PATH or TARGET/release/bake)
          and refuses a DIR that already holds inputs. A rebuilt folder can differ from the pinned
          fingerprint; the rows then FAIL inputs changed until a main binary re-blesses them.

Defaults: --target $CARGO_TARGET_DIR, else TREE/engine/target; --tree this repository;
--pins TREE/engine/artifacts/loop/round_goldens.toml; --jobs 4.";

fn scrub_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(?:SWEEP_|OPENBF_|ROUND_|STUCK_|HIT_|BOT_|ANIM_|MATCHLOG|ARENA_)").unwrap()
    })
}

#[derive(Clone, Debug)]
pub struct RunConfig {
    pub tree: PathBuf,
    pub target: PathBuf,
    pub game: PathBuf,
    pub rto: PathBuf,
    pub space_assets: Option<PathBuf>,
    pub space_missions: Option<PathBuf>,
    pub ground_assets: PathBuf,
    pub ground_missions: PathBuf,
    pub bake: Option<PathBuf>,
    pub bless: bool,
}

#[derive(Clone, Debug)]
pub struct Golden {
    pub name: String,
    pub kind: &'static str,
    pub map: String,
    pub assets: Option<PathBuf>,
    pub missions: Option<PathBuf>,
    pub mission: PathBuf,
    pub cmd: Vec<String>,
    pub env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct PinEntry {
    pub result: Option<String>,
    pub fingerprint: Option<String>,
    pub hashes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct PinsFile {
    pub space_assets: Option<String>,
    pub space_missions: Option<String>,
    pub pins: BTreeMap<String, PinEntry>,
}

#[derive(Clone, Debug)]
pub struct RunSample {
    pub hashes: BTreeMap<String, String>,
    pub result: String,
    pub rc: i32,
    pub log: String,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    pub kind: String,
    pub verdict: String,
    pub value: String,
    pub result: Option<String>,
    pub hashes: Option<BTreeMap<String, String>>,
    pub fingerprint: Option<String>,
    pub log: Option<String>,
}

impl Row {
    fn to_json(&self) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("name".into(), json!(self.name));
        map.insert("kind".into(), json!(self.kind));
        if let Some(ref r) = self.result {
            map.insert("result".into(), json!(r));
        }
        if let Some(ref h) = self.hashes {
            map.insert("hashes".into(), json!(h));
        }
        if let Some(ref fp) = self.fingerprint {
            map.insert("fingerprint".into(), json!(fp));
        } else if self.log.is_some() {
            map.insert("fingerprint".into(), Value::Null);
        }
        if let Some(ref l) = self.log {
            map.insert("log".into(), json!(l));
        }
        map.insert("verdict".into(), json!(self.verdict));
        map.insert("value".into(), json!(self.value));
        Value::Object(map)
    }
}

pub fn goldens(a: &RunConfig) -> Vec<Golden> {
    let mut out = Vec::new();
    let game_str = a.game.to_string_lossy().into_owned();
    let rto_str = a.rto.to_string_lossy().into_owned();
    for (name, game_map, mode) in SPACE {
        let sa = a.space_assets.as_deref().unwrap_or_else(|| Path::new(""));
        let sm = a.space_missions.as_deref().unwrap_or_else(|| Path::new(""));
        let mission = sm.join(format!("{game_map}_{mode}.ron"));
        let cmd = vec![
            game_str.clone(),
            "--sim-trace".into(),
            "{trace}".into(),
            SPACE_TICKS.to_string(),
            "--map".into(),
            sa.join(game_map).to_string_lossy().into_owned(),
            "--mode".into(),
            mode.into(),
            "--mission".into(),
            mission.to_string_lossy().into_owned(),
            "--seed".into(),
            SPACE_SEED.to_string(),
            "--no-human".into(),
            "--state-hashes".into(),
        ];
        out.push(Golden {
            name: name.into(),
            kind: "space",
            map: game_map.into(),
            assets: a.space_assets.clone(),
            missions: a.space_missions.clone(),
            mission,
            cmd,
            env: BTreeMap::new(),
        });
    }
    for (name, game_map, mode, file) in GROUND_CTF {
        let mission = a.ground_missions.join(file);
        let cmd = vec![
            game_str.clone(),
            "--sim-trace".into(),
            "{trace}".into(),
            SPACE_TICKS.to_string(),
            "--map".into(),
            a.ground_assets
                .join(game_map)
                .to_string_lossy()
                .into_owned(),
            "--mode".into(),
            mode.into(),
            "--mission".into(),
            mission.to_string_lossy().into_owned(),
            "--seed".into(),
            SPACE_SEED.to_string(),
            "--no-human".into(),
            "--state-hashes".into(),
        ];
        out.push(Golden {
            name: name.into(),
            kind: "ctf",
            map: game_map.into(),
            assets: Some(a.ground_assets.clone()),
            missions: Some(a.ground_missions.clone()),
            mission,
            cmd,
            env: BTreeMap::new(),
        });
    }
    for game_map in GROUND_MAPS {
        for tier in GROUND_TIERS {
            let mut env = BTreeMap::new();
            env.insert("SWEEP_THREADS".into(), "1".into());
            env.insert("SWEEP_PROXY".into(), "0:good".into());
            env.insert("SWEEP_COMBATANTS".into(), "16".into());
            env.insert("SWEEP_MISSION_TICKETS".into(), "1".into());
            env.insert("SWEEP_HASH_EVERY".into(), GROUND_EVERY.to_string());
            env.insert("OPENBF_BLACKBOX".into(), "0".into());
            env.insert("OPENBF_MATCHLOG".into(), "0".into());
            env.insert("SWEEP_DIFFICULTY".into(), tier.into());
            env.insert(
                "SWEEP_ASSET_DIR".into(),
                a.ground_assets.to_string_lossy().into_owned(),
            );
            env.insert(
                "SWEEP_MISSION_DIR".into(),
                a.ground_missions.to_string_lossy().into_owned(),
            );
            let cmd = vec![
                rto_str.clone(),
                GROUND_MAX_TICKS.to_string(),
                GROUND_SEED.to_string(),
                game_map.into(),
            ];
            let mission = a.ground_missions.join(format!("{game_map}_con.ron"));
            out.push(Golden {
                name: format!("{game_map}_{tier}"),
                kind: "ground",
                map: game_map.into(),
                assets: Some(a.ground_assets.clone()),
                missions: Some(a.ground_missions.clone()),
                mission,
                cmd,
                env,
            });
        }
    }
    out
}

pub fn select(all: Vec<Golden>, only: &[String]) -> Result<Vec<Golden>> {
    if only.is_empty() {
        return Ok(all);
    }
    let valid_names: BTreeSet<&str> = all
        .iter()
        .map(|g| g.name.as_str())
        .chain(["space", "ground", "ctf"])
        .collect();
    let unknown: Vec<&String> = only
        .iter()
        .filter(|o| !valid_names.contains(o.as_str()))
        .collect();
    if !unknown.is_empty() {
        let names: Vec<&str> = all.iter().map(|g| g.name.as_str()).collect();
        bail!("round_goldens: unknown golden {unknown:?} (names: {names:?})");
    }
    Ok(all
        .into_iter()
        .filter(|g| only.iter().any(|o| o == &g.name || o == g.kind))
        .collect())
}

fn recover_hint(kind: &str) -> &'static str {
    if kind == "space" {
        "regenerate: cargo xtask sim round-goldens --make-space-inputs DIR (see --help)"
    } else {
        "the shared bake: scripts/rebake.sh and missiongen (see --help)"
    }
}

pub fn missing_inputs(g: &Golden) -> Vec<String> {
    let (Some(assets), Some(missions)) = (g.assets.as_ref(), g.missions.as_ref()) else {
        let src = if g.kind == "space" { "space" } else { "ground" };
        return vec![format!(
            "{} inputs unset (--{src}-assets / --{src}-missions)",
            g.kind
        )];
    };
    let need = [
        PathBuf::from(&g.cmd[0]),
        assets.clone(),
        missions.clone(),
        assets.join(&g.map).join("manifest.ron"),
        g.mission.clone(),
    ];
    need.into_iter()
        .filter(|p| !p.exists())
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

pub fn missing_text(g: &Golden, miss: &[String]) -> String {
    let has_data = miss.iter().any(|p| p != &g.cmd[0]);
    let mut text = format!("missing: {}", miss.join(", "));
    if has_data {
        text.push_str("; ");
        text.push_str(recover_hint(g.kind));
    }
    text
}

pub fn parse_space(text: &str) -> (BTreeMap<String, String>, String) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?m)^state (\d+) ([0-9a-f]{16})$").unwrap());
    let mut got = BTreeMap::new();
    for caps in re.captures_iter(text) {
        if let Ok(t) = caps[1].parse::<u32>() {
            if SPACE_CHECKPOINTS.contains(&t) {
                got.insert(caps[1].to_owned(), caps[2].to_owned());
            }
        }
    }
    (got, String::new())
}

pub fn parse_ground(text: &str, game_map: &str) -> (BTreeMap<String, String>, String) {
    let esc = regex::escape(game_map);
    let cp_re = Regex::new(&format!(
        r"(?m)^\s+checkpoint {esc} (\d+) ([0-9a-f]{{16}})$"
    ))
    .unwrap();
    let end_re = Regex::new(&format!(
        r"(?m)^{esc}\s+(team \d wins at tick \d+|NO OUTCOME in \d+ ticks)\b.*\bhash ([0-9a-f]{{16}})$"
    ))
    .unwrap();
    let mut got = BTreeMap::new();
    for caps in cp_re.captures_iter(text) {
        got.insert(caps[1].to_owned(), caps[2].to_owned());
    }
    let Some(end) = end_re.captures(text) else {
        return (BTreeMap::new(), String::new());
    };
    got.insert("end".into(), end[2].to_owned());
    (got, end[1].to_owned())
}

fn tick_order_key(k: &str) -> (bool, u64) {
    (k == "end", k.parse::<u64>().unwrap_or(0))
}

pub fn first_moved(
    pinned: &BTreeMap<String, String>,
    got: &BTreeMap<String, String>,
) -> Option<(String, Option<String>, Option<String>)> {
    let mut keys: Vec<String> = pinned
        .keys()
        .chain(got.keys())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    keys.sort_by_key(|k| tick_order_key(k));
    for k in keys {
        if pinned.get(&k) != got.get(&k) {
            return Some((k.clone(), pinned.get(&k).cloned(), got.get(&k).cloned()));
        }
    }
    None
}

fn complete(g: &Golden, hashes: &BTreeMap<String, String>) -> bool {
    if hashes.is_empty() {
        return false;
    }
    if matches!(g.kind, "space" | "ctf") {
        SPACE_CHECKPOINTS
            .iter()
            .all(|t| hashes.contains_key(&t.to_string()))
    } else {
        hashes.contains_key("end")
    }
}

pub fn judge(
    g: &Golden,
    pin: Option<&PinEntry>,
    fp: Option<&str>,
    fp_err: &str,
    runs: &[RunSample],
    bless: bool,
) -> Row {
    let r0 = &runs[0];
    let make_row = |verdict: &str, value: String| Row {
        name: g.name.clone(),
        kind: g.kind.into(),
        verdict: verdict.into(),
        value,
        result: Some(r0.result.clone()),
        hashes: Some(r0.hashes.clone()),
        fingerprint: fp.map(str::to_owned),
        log: Some(r0.log.clone()),
    };
    if r0.rc != 0 || !complete(g, &r0.hashes) {
        return make_row(
            "FAIL",
            format!(
                "run failed (exit {}) or printed no hash: {}.out / .err",
                r0.rc, r0.log
            ),
        );
    }
    let Some(fp_val) = fp else {
        return make_row("FAIL", format!("world fingerprint failed: {fp_err}"));
    };
    if runs.len() > 1
        && (runs[1].hashes != r0.hashes || runs[1].result != r0.result || runs[1].rc != r0.rc)
    {
        let k = first_moved(&r0.hashes, &runs[1].hashes);
        let at = k.as_ref().map_or("exit/result", |(kk, _, _)| kk.as_str());
        return make_row("FAIL", format!("nondeterministic: two runs differ at {at}"));
    }
    if bless {
        return make_row("PASS", "blessed".into());
    }
    let Some(pin) = pin else {
        return make_row("FAIL", "no pin for this golden (bless)".into());
    };
    if pin.fingerprint.as_deref() != Some(fp_val) {
        let got_prefix: String = fp_val.chars().take(12).collect();
        let pin_prefix: String = pin
            .fingerprint
            .as_deref()
            .unwrap_or("None")
            .chars()
            .take(12)
            .collect();
        return make_row(
            "FAIL",
            format!("inputs changed: fingerprint {got_prefix} vs pinned {pin_prefix} (re-bless)"),
        );
    }
    let Some((k, old, new)) = first_moved(&pin.hashes, &r0.hashes) else {
        let desc = if r0.result.is_empty() {
            "space round"
        } else {
            &r0.result
        };
        return make_row(
            "PASS",
            format!("{} hashes identical ({desc})", r0.hashes.len()),
        );
    };
    if runs.len() < 2 {
        return make_row("RERUN", String::new());
    }
    let old_s = old.as_deref().unwrap_or("None");
    let new_s = new.as_deref().unwrap_or("None");
    let desc = if r0.result.is_empty() {
        "space round"
    } else {
        &r0.result
    };
    make_row(
        "MOVED",
        format!("from tick {k}: {old_s} -> {new_s}; now {desc}"),
    )
}

fn run_once(g: &Golden, workdir: &Path, tree: &Path, n: usize) -> Result<RunSample> {
    let log = workdir.join(format!("{}_{n}", g.name));
    let log_str = log.to_string_lossy().into_owned();
    let trace_path = PathBuf::from(format!("{log_str}.trace"));
    let out_path = PathBuf::from(format!("{log_str}.out"));
    let err_path = PathBuf::from(format!("{log_str}.err"));

    let args: Vec<String> = g.cmd[1..]
        .iter()
        .map(|c| c.replace("{trace}", &trace_path.to_string_lossy()))
        .collect();
    let mut cmd = Command::new(&g.cmd[0]);
    cmd.args(&args).current_dir(tree.join("engine"));
    cmd.env_clear();
    let re = scrub_re();
    for (k, v) in std::env::vars() {
        if !re.is_match(&k) {
            cmd.env(k, v);
        }
    }
    for (k, v) in &g.env {
        cmd.env(k, v);
    }
    let so = std::fs::File::create(&out_path)?;
    let se = std::fs::File::create(&err_path)?;
    cmd.stdout(so).stderr(se);
    let rc = cmd.status()?.code().unwrap_or(1);
    if trace_path.exists() {
        let _ = std::fs::remove_file(&trace_path);
    }
    let raw = std::fs::read(&out_path)?;
    let text = String::from_utf8_lossy(&raw);
    let (hashes, result) = if matches!(g.kind, "space" | "ctf") {
        parse_space(&text)
    } else {
        parse_ground(&text, &g.map)
    };
    Ok(RunSample {
        hashes,
        result,
        rc,
        log: log_str,
    })
}

fn compute_fingerprint(assets: &Path, missions: &Path, game_map: &str) -> (Option<String>, String) {
    let script = repo_root().join("scripts/world_fingerprint.py");
    let out = Command::new("python3")
        .arg(&script)
        .arg(assets)
        .arg(missions)
        .arg(game_map)
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let txt = String::from_utf8_lossy(&o.stdout);
            match serde_json::from_str::<Value>(&txt)
                .ok()
                .and_then(|v| v.get("sha256").and_then(Value::as_str).map(str::to_owned))
            {
                Some(sha) => (Some(sha), String::new()),
                None => (None, "invalid world_fingerprint output".into()),
            }
        }
        Ok(o) => {
            let msg = if !o.stderr.is_empty() {
                String::from_utf8_lossy(&o.stderr).trim().to_owned()
            } else {
                String::from_utf8_lossy(&o.stdout).trim().to_owned()
            };
            (None, msg)
        }
        Err(e) => (None, e.to_string()),
    }
}

pub fn check_one(
    g: &Golden,
    pin: Option<&PinEntry>,
    a: &RunConfig,
    workdir: &Path,
    fp_res: Option<&(Option<String>, String)>,
) -> Result<Row> {
    let miss = missing_inputs(g);
    if !miss.is_empty() {
        return Ok(Row {
            name: g.name.clone(),
            kind: g.kind.into(),
            verdict: "FAIL".into(),
            value: missing_text(g, &miss),
            result: None,
            hashes: None,
            fingerprint: None,
            log: None,
        });
    }
    let (fp, fp_err) = match fp_res {
        Some((f, e)) => (f.as_deref(), e.as_str()),
        None => (None, "missing fingerprint"),
    };
    let mut runs = vec![run_once(g, workdir, &a.tree, 1)?];
    if a.bless {
        runs.push(run_once(g, workdir, &a.tree, 2)?);
    }
    let mut row = judge(g, pin, fp, fp_err, &runs, a.bless);
    if row.verdict == "RERUN" {
        runs.push(run_once(g, workdir, &a.tree, 2)?);
        row = judge(g, pin, fp, fp_err, &runs, a.bless);
    }
    Ok(row)
}

fn parse_quoted_str(s: &str) -> Result<String> {
    serde_json::from_str::<String>(s.trim())
        .map_err(|e| anyhow::anyhow!("invalid TOML string {s}: {e}"))
}

pub fn parse_pins_toml(text: &str) -> Result<PinsFile> {
    let mut out = PinsFile::default();
    let mut section = String::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_owned();
            if let Some(name) = section.strip_prefix("pins.") {
                out.pins.entry(name.to_owned()).or_default();
            }
            continue;
        }
        let Some((k_raw, v_raw)) = line.split_once('=') else {
            continue;
        };
        let key = k_raw.trim();
        let val = v_raw.trim();
        if section == "inputs" {
            let s = parse_quoted_str(val)?;
            if key == "space_assets" {
                out.space_assets = Some(s);
            } else if key == "space_missions" {
                out.space_missions = Some(s);
            }
        } else if let Some(name) = section.strip_prefix("pins.") {
            let entry = out.pins.entry(name.to_owned()).or_default();
            match key {
                "result" => entry.result = Some(parse_quoted_str(val)?),
                "fingerprint" => entry.fingerprint = Some(parse_quoted_str(val)?),
                "hashes" => {
                    let inner = val
                        .strip_prefix('{')
                        .and_then(|s| s.strip_suffix('}'))
                        .ok_or_else(|| anyhow::anyhow!("invalid inline hashes table"))?;
                    for pair in inner.split(',') {
                        let pair = pair.trim();
                        if pair.is_empty() {
                            continue;
                        }
                        let Some((hk, hv)) = pair.split_once('=') else {
                            bail!("invalid hash entry {pair}");
                        };
                        entry
                            .hashes
                            .insert(parse_quoted_str(hk)?, parse_quoted_str(hv)?);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn fmt_time(st: SystemTime) -> String {
    let secs = st
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn fmt_today() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02} UTC")
}

fn bless_text(rows: &[Row], a: &RunConfig, head: &str) -> String {
    let sa = a
        .space_assets
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sm = a
        .space_missions
        .as_deref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = vec![
        "# Round goldens: pinned Sim::hash values for cargo xtask sim round-goldens (re-bless: its --help).".into(),
        format!(
            "# Blessed {} at {head} with --target {}.",
            fmt_today(),
            a.target.display()
        ),
        "# After an input change, bless with a binary built from main (its --help says why).".into(),
        String::new(),
        "[inputs]".into(),
        format!("space_assets = {}", json!(sa)),
        format!("space_missions = {}", json!(sm)),
        String::new(),
    ];
    for r in rows {
        out.push(format!("[pins.{}]", r.name));
        if let Some(ref res) = r.result {
            if !res.is_empty() {
                out.push(format!("result = {}", json!(res)));
            }
        }
        out.push(format!(
            "fingerprint = {}",
            json!(r.fingerprint.as_deref().unwrap_or(""))
        ));
        if let Some(ref hashes) = r.hashes {
            let mut keys: Vec<&String> = hashes.keys().collect();
            keys.sort_by_key(|k| tick_order_key(k));
            let pairs: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{} = {}", json!(k), json!(&hashes[k])))
                .collect();
            out.push(format!("hashes = {{ {} }}", pairs.join(", ")));
        }
        out.push(String::new());
    }
    out.join("\n")
}

fn binaries_used(chosen: &[Golden]) -> Vec<String> {
    let paths: BTreeSet<&str> = chosen.iter().map(|g| g.cmd[0].as_str()).collect();
    paths
        .into_iter()
        .map(|p| {
            let when = std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map(fmt_time)
                .unwrap_or_else(|_| "missing".into());
            format!("{p} (built {when})")
        })
        .collect()
}

pub fn make_space_inputs(dest: &Path, a: &RunConfig) -> i32 {
    let dest = std::env::current_dir()
        .map(|d| d.join(dest))
        .unwrap_or_else(|_| dest.to_path_buf());
    let assets = dest.join("assets");
    let missions = dest.join("missions");
    let lvl = a.tree.join("extracted/bf2/lvl/DATA/_LVL_PS2");
    let spa = lvl.join("SPA/SPA1.LVL");
    let sky = lvl.join("SPA/SPA_SKY.LVL");
    let load = lvl.join("LOAD/SPA.LVL");
    let bake = a
        .bake
        .clone()
        .unwrap_or_else(|| a.target.join("release/bake"));
    let mut problems = Vec::new();
    for (path, what) in [
        (
            &bake,
            "bake binary (cargo build --release -p bake --bin bake, or --bake PATH)",
        ),
        (&spa, "PS2 BF2 disc extract"),
        (&sky, "PS2 BF2 disc extract"),
        (
            &a.tree.join("extracted/bf2/lua/mission"),
            "PS2 BF2 mission scripts",
        ),
    ] {
        if !path.exists() {
            problems.push(format!("{} ({what})", path.display()));
        }
    }
    for name in SPACE_COPIED {
        let p = a.ground_assets.join(name);
        if !p.is_dir() {
            problems.push(format!("{} (shared bake)", p.display()));
        }
    }
    for path in [&assets, &missions] {
        if path.exists()
            && std::fs::read_dir(path)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false)
        {
            problems.push(format!(
                "{} already holds inputs (move it aside first)",
                path.display()
            ));
        }
    }
    if !problems.is_empty() {
        eprintln!(
            "round_goldens: cannot make the space inputs:\n  {}",
            problems.join("\n  ")
        );
        return 1;
    }
    if let Err(e) = std::fs::create_dir_all(&assets) {
        eprintln!("round_goldens: {e}");
        return 1;
    }
    let mut steps: Vec<Vec<String>> = vec![vec![
        bake.to_string_lossy().into_owned(),
        "map".into(),
        spa.to_string_lossy().into_owned(),
        assets.join("bf2_spa1").to_string_lossy().into_owned(),
        "--sky-sublevel".into(),
        sky.to_string_lossy().into_owned(),
        "yav".into(),
    ]];
    if load.exists() {
        steps.push(vec![
            bake.to_string_lossy().into_owned(),
            "loadscreen".into(),
            load.to_string_lossy().into_owned(),
            assets.join("bf2_spa1").to_string_lossy().into_owned(),
        ]);
    }
    for name in SPACE_COPIED {
        steps.push(vec![
            "cp".into(),
            "-a".into(),
            a.ground_assets.join(name).to_string_lossy().into_owned(),
            assets.to_string_lossy().into_owned(),
        ]);
    }
    let missiongen_bin = a.target.join("release/missiongen");
    if missiongen_bin.exists() {
        steps.push(vec![
            missiongen_bin.to_string_lossy().into_owned(),
            "--space".into(),
            "--ps2-only".into(),
            "--out".into(),
            missions.to_string_lossy().into_owned(),
        ]);
    } else {
        steps.push(vec![
            "cargo".into(),
            "run".into(),
            "--release".into(),
            "--locked".into(),
            "--manifest-path".into(),
            a.tree
                .join("engine/Cargo.toml")
                .to_string_lossy()
                .into_owned(),
            "-p".into(),
            "missiongen".into(),
            "--".into(),
            "--space".into(),
            "--ps2-only".into(),
            "--out".into(),
            missions.to_string_lossy().into_owned(),
        ]);
    }
    for cmd in &steps {
        eprintln!("+ {}", cmd.join(" "));
        let rc = Command::new(&cmd[0])
            .args(&cmd[1..])
            .current_dir(&a.tree)
            .status()
            .ok()
            .and_then(|s| s.code())
            .unwrap_or(1);
        if rc != 0 {
            eprintln!(
                "round_goldens: step failed (exit {rc}); {} is incomplete",
                dest.display()
            );
            return 1;
        }
    }
    for (_, game_map, mode) in SPACE {
        if !missions.join(format!("{game_map}_{mode}.ron")).exists() {
            eprintln!("round_goldens: missiongen wrote no {game_map}_{mode}.ron");
            return 1;
        }
    }
    eprintln!(
        "space inputs in {}; check them against the pins: cargo xtask sim round-goldens --only space --space-assets {} --space-missions {}",
        dest.display(),
        assets.display(),
        missions.display()
    );
    0
}

fn abs_path(p: PathBuf) -> PathBuf {
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)
    }
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut tree = repo_root();
    let mut target: Option<PathBuf> = None;
    let mut pins_arg: Option<PathBuf> = None;
    let mut space_assets: Option<PathBuf> = None;
    let mut space_missions: Option<PathBuf> = None;
    let mut ground_assets: Option<PathBuf> = None;
    let mut ground_missions: Option<PathBuf> = None;
    let mut only: Vec<String> = Vec::new();
    let mut jobs: usize = 4;
    let mut out_dir: Option<PathBuf> = None;
    let mut bless = false;
    let mut make_space: Option<PathBuf> = None;
    let mut bake: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--tree" => {
                i += 1;
                tree = PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| anyhow::anyhow!("--tree needs a value"))?,
                );
                i += 1;
            }
            "--target" => {
                i += 1;
                target = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| anyhow::anyhow!("--target needs a value"))?,
                ));
                i += 1;
            }
            "--pins" => {
                i += 1;
                pins_arg = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| anyhow::anyhow!("--pins needs a value"))?,
                ));
                i += 1;
            }
            "--space-assets" => {
                i += 1;
                space_assets =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        anyhow::anyhow!("--space-assets needs a value")
                    })?));
                i += 1;
            }
            "--space-missions" => {
                i += 1;
                space_missions =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        anyhow::anyhow!("--space-missions needs a value")
                    })?));
                i += 1;
            }
            "--ground-assets" => {
                i += 1;
                ground_assets =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        anyhow::anyhow!("--ground-assets needs a value")
                    })?));
                i += 1;
            }
            "--ground-missions" => {
                i += 1;
                ground_missions =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        anyhow::anyhow!("--ground-missions needs a value")
                    })?));
                i += 1;
            }
            "--only" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    only.push(args[i].clone());
                    i += 1;
                }
            }
            "--jobs" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| anyhow::anyhow!("--jobs needs a value"))?;
                jobs = v.parse()?;
                i += 1;
            }
            "--out" => {
                i += 1;
                out_dir = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| anyhow::anyhow!("--out needs a value"))?,
                ));
                i += 1;
            }
            "--bless" => {
                bless = true;
                i += 1;
            }
            "--make-space-inputs" => {
                i += 1;
                make_space =
                    Some(PathBuf::from(args.get(i).ok_or_else(|| {
                        anyhow::anyhow!("--make-space-inputs needs a value")
                    })?));
                i += 1;
            }
            "--bake" => {
                i += 1;
                bake = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| anyhow::anyhow!("--bake needs a value"))?,
                ));
                i += 1;
            }
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                return Ok(0);
            }
            other => return usage(format!("unknown argument {other}")),
        }
    }

    tree = abs_path(tree);
    let target = abs_path(
        target
            .or_else(|| std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from))
            .unwrap_or_else(|| tree.join("engine/target")),
    );
    let ground_assets = abs_path(ground_assets.unwrap_or_else(|| tree.join("engine/assets_baked")));
    let ground_missions = abs_path(ground_missions.unwrap_or_else(|| tree.join("engine/missions")));

    let mut cfg = RunConfig {
        game: target.join("release/game"),
        rto: target.join("release/examples/round_to_outcome"),
        tree: tree.clone(),
        target: target.clone(),
        space_assets: None,
        space_missions: None,
        ground_assets,
        ground_missions,
        bake,
        bless,
    };

    if let Some(dest) = make_space {
        return Ok(make_space_inputs(&dest, &cfg));
    }

    let pins_path = pins_arg.unwrap_or_else(|| tree.join(PINS_REL));
    let pins = if pins_path.exists() {
        Some(parse_pins_toml(&std::fs::read_to_string(&pins_path)?)?)
    } else {
        None
    };
    if pins.is_none() && !bless {
        eprintln!(
            "round_goldens: FAIL no pins file at {}",
            pins_path.display()
        );
        return Ok(1);
    }

    let sa = space_assets
        .or_else(|| std::env::var_os("OPENBF_SPACE_ASSETS").map(PathBuf::from))
        .or_else(|| {
            pins.as_ref()
                .and_then(|p| p.space_assets.as_deref())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .map(abs_path);
    let sm = space_missions
        .or_else(|| std::env::var_os("OPENBF_SPACE_MISSIONS").map(PathBuf::from))
        .or_else(|| {
            pins.as_ref()
                .and_then(|p| p.space_missions.as_deref())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .map(abs_path);
    cfg.space_assets = sa;
    cfg.space_missions = sm;

    let chosen = select(goldens(&cfg), &only)?;
    let pinned_map = pins.map(|p| p.pins).unwrap_or_default();

    let workdir = match out_dir {
        Some(ref d) => {
            std::fs::create_dir_all(d)?;
            d.clone()
        }
        None => {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let d = std::env::temp_dir().join(format!("round_goldens.{ts}"));
            std::fs::create_dir_all(&d)?;
            d
        }
    };

    // Deduplicate world fingerprint calls across goldens sharing (assets, missions, map).
    let mut fp_keys: Vec<(PathBuf, PathBuf, String)> = Vec::new();
    for g in &chosen {
        if missing_inputs(g).is_empty() {
            let key = (
                g.assets.clone().unwrap(),
                g.missions.clone().unwrap(),
                g.map.clone(),
            );
            if !fp_keys.contains(&key) {
                fp_keys.push(key);
            }
        }
    }
    let worker_count = jobs.max(1);
    type FpResult = (Option<String>, String);
    let fp_slots: Vec<std::sync::Mutex<Option<FpResult>>> = (0..fp_keys.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let fp_next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..worker_count.min(fp_keys.len().max(1)) {
            s.spawn(|| loop {
                let idx = fp_next.fetch_add(1, Ordering::Relaxed);
                if idx >= fp_keys.len() {
                    break;
                }
                let (ref a, ref m, ref gm) = fp_keys[idx];
                let res = compute_fingerprint(a, m, gm);
                *fp_slots[idx].lock().unwrap() = Some(res);
            });
        }
    });
    let mut fps: BTreeMap<(PathBuf, PathBuf, String), (Option<String>, String)> = BTreeMap::new();
    for (k, slot) in fp_keys.into_iter().zip(fp_slots) {
        if let Some(res) = slot.into_inner().unwrap() {
            fps.insert(k, res);
        }
    }

    let row_slots: Vec<std::sync::Mutex<Option<Result<Row>>>> = (0..chosen.len())
        .map(|_| std::sync::Mutex::new(None))
        .collect();
    let next_idx = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..worker_count.min(chosen.len().max(1)) {
            s.spawn(|| loop {
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= chosen.len() {
                    break;
                }
                let g = &chosen[idx];
                let fp_res = g
                    .assets
                    .as_ref()
                    .zip(g.missions.as_ref())
                    .and_then(|(a, m)| fps.get(&(a.clone(), m.clone(), g.map.clone())));
                let res = check_one(g, pinned_map.get(&g.name), &cfg, &workdir, fp_res);
                *row_slots[idx].lock().unwrap() = Some(res);
            });
        }
    });

    let mut rows = Vec::with_capacity(chosen.len());
    for slot in row_slots {
        rows.push(slot.into_inner().unwrap().unwrap()?);
    }

    let mut pass = 0usize;
    let mut moved = 0usize;
    let mut fail = 0usize;
    for r in &rows {
        match r.verdict.as_str() {
            "PASS" => pass += 1,
            "MOVED" => moved += 1,
            _ => fail += 1,
        }
        let line = format!("[rounds] {:16} {:5} {}", r.name, r.verdict, r.value);
        if bless {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    }
    let summary = format!(
        "round goldens: {pass} PASS, {moved} MOVED, {fail} FAIL of {}",
        rows.len()
    );
    if bless {
        eprintln!("{summary}");
    } else {
        println!("{summary}");
    }
    for b in binaries_used(&chosen) {
        if bless {
            eprintln!("  binary {b}");
        } else {
            println!("  binary {b}");
        }
    }

    if let Some(ref d) = out_dir {
        let json_rows: Vec<Value> = rows.iter().map(Row::to_json).collect();
        let text = serde_json::to_string_pretty(&json_rows)?;
        std::fs::write(d.join("results.json"), text)?;
    }
    if bless {
        if fail > 0 {
            eprintln!("round_goldens: not blessed (a golden failed)");
            return Ok(1);
        }
        let head = Command::new("git")
            .args([
                "-C",
                &cfg.tree.to_string_lossy(),
                "rev-parse",
                "--short=8",
                "HEAD",
            ])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "?".into());
        println!("{}", bless_text(&rows, &cfg, &head));
        return Ok(0);
    }
    Ok(if fail > 0 {
        1
    } else if moved > 0 {
        3
    } else {
        0
    })
}
