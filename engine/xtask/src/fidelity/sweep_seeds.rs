//! Multi-seed round sweep runner, report generator, and seed-42 instrument check.

use crate::fidelity::{bot_quality_report as bot_quality, sweep_report};
use crate::util;
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;
#[cfg(test)]
pub use sweep_report::fmt_deaths;
pub use sweep_report::per_map;

pub const DEATH_CAUSES: &[&str] = &[
    "kill",
    "region",
    "fall",
    "veh",
    "blast",
    "floor",
    "under",
    "lost",
    "stalled",
    "suicide",
    "hero_exhausted",
];
pub const NCAUSE: usize = 11;
#[cfg(test)]
pub const STALLED: usize = 8;
pub const CELL: f64 = 6.0;
pub const CTF_PLAY_CAPTURES: f64 = 1.0;

#[derive(Clone, Debug)]
pub struct StdoutRow {
    pub finished: bool,
    pub winner: Option<i64>,
    pub tick: Option<i64>,
    pub stuck_max: Option<i64>,
    pub line: String,
}

#[derive(Clone, Debug)]
pub struct RecycleEntry {
    pub seed: i64,
    pub team: i64,
    pub pos: [f64; 3],
    pub leg: String,
    pub locus: String,
    pub floor_dy: String,
    pub steer: String,
    pub objective: String,
}

pub type StandSummary = (i64, i64, Vec<(String, i64)>);

#[derive(Clone, Debug)]
pub struct SharesEntry {
    pub n: i64,
    pub wip: i64,
    pub n_pct: f64,
    pub slide: f64,
    pub ledge: f64,
    pub slide_in_n: f64,
    pub tops: BTreeMap<String, i64>,
    pub rim: Option<(i64, i64, i64)>,
    pub cont: Option<(f64, i64, i64)>,
    pub stand: Option<StandSummary>,
    pub seated: Option<i64>,
    pub foot: i64,
}

#[derive(Clone, Debug, Default)]
pub struct StderrData {
    pub noprog: Option<i64>,
    pub deaths: Option<[i64; NCAUSE]>,
    pub recycles: Vec<RecycleEntry>,
    pub storey: Vec<(i64, i64, i64, i64)>,
    pub shares: Option<SharesEntry>,
}

#[derive(Clone, Debug)]
pub struct CtfRow {
    pub points: (i64, i64),
    pub limits: (i64, i64),
    pub winner: Option<i64>,
    pub by_points: bool,
    pub pickups: (i64, i64),
    #[cfg(test)]
    pub timeouts: i64,
    #[cfg(test)]
    pub stalls: (i64, i64),
}

#[derive(Clone, Debug)]
pub struct MapStats {
    pub recycles: Vec<RecycleEntry>,
    pub recycled: Option<usize>,
    pub storey: Vec<(i64, i64, i64, i64)>,
    pub shares: Vec<SharesEntry>,
    pub n: usize,
    pub fin: usize,
    pub w0: usize,
    pub w1: usize,
    pub tick: Option<i64>,
    pub sm: Vec<i64>,
    pub sm_med: Option<i64>,
    pub noprog: Option<i64>,
    pub deaths: Option<[i64; NCAUSE]>,
}

pub type SeedRun = (Vec<(String, StdoutRow)>, HashMap<String, StderrData>);

fn main_root(root: &Path) -> Result<PathBuf> {
    let common = util::git(
        root,
        &[
            "rev-parse".into(),
            "--path-format=absolute".into(),
            "--git-common-dir".into(),
        ],
    )?;
    let parent = Path::new(common.trim())
        .parent()
        .context("git common dir has no parent")?;
    Ok(parent.to_path_buf())
}

pub fn parse_seeds(spec: &str) -> Result<Vec<i64>> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        if let Some((a, b)) = part.split_once('-') {
            let lo: i64 = a.parse()?;
            let hi: i64 = b.parse()?;
            for s in lo..=hi {
                out.push(s);
            }
        } else {
            out.push(part.parse()?);
        }
    }
    Ok(out)
}

pub fn lower_median(v: &[i64]) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    Some(s[(s.len() - 1) / 2])
}

pub(super) fn read_lines_lossy(path: &Path) -> Result<Vec<String>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(util::py_splitlines(&text)
        .into_iter()
        .map(|s| s.to_string())
        .collect())
}

pub fn parse_stdout(path: &Path) -> Result<Vec<(String, StdoutRow)>> {
    let row_re = Regex::new(r"(?i)^\S+\s+(?:team [01] wins at tick \d+|no outcome\b)").unwrap();
    let win_re = Regex::new(r"team (\d+) wins at tick (\d+)").unwrap();
    let sm_re = Regex::new(r"stuck_max (\d+)").unwrap();
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, StdoutRow> = HashMap::new();
    for line in read_lines_lossy(path)? {
        if !row_re.is_match(&line) {
            continue;
        }
        let key = line.split_whitespace().next().unwrap_or("").to_string();
        let wm = win_re.captures(&line);
        let sm = sm_re.captures(&line);
        let row = StdoutRow {
            finished: wm.is_some(),
            winner: wm.as_ref().and_then(|c| c[1].parse().ok()),
            tick: wm.as_ref().and_then(|c| c[2].parse().ok()),
            stuck_max: sm.as_ref().and_then(|c| c[1].parse().ok()),
            line,
        };
        if !map.contains_key(&key) {
            order.push(key.clone());
        }
        map.insert(key, row);
    }
    Ok(order
        .into_iter()
        .map(|k| {
            let v = map.remove(&k).unwrap();
            (k, v)
        })
        .collect())
}

pub fn parse_stderr(path: &Path) -> Result<HashMap<String, StderrData>> {
    let mut out: HashMap<String, StderrData> = HashMap::new();
    if !path.exists() {
        return Ok(out);
    }
    let noprog_re = Regex::new(r"^census (\S+): (\d+) alive units on one leg").unwrap();
    let team_pat = concat!(
        r"kill (\d+) region (\d+) fall (\d+) vehicle (\d+) blast (\d+)",
        r"(?: floor (\d+) under (\d+) lost (\d+))?(?: stalled (\d+))?",
        r"(?: suicide (\d+) hero_exhausted (\d+))?"
    );
    let deaths_re = Regex::new(&format!(
        r"^deaths (\S+): team0 {team_pat} \| team1 {team_pat}"
    ))
    .unwrap();
    let recycle_re = Regex::new(
        r"^recycle (\S+): seed (\d+) tick (\d+) unit (\d+) gen (\d+) team (\d+) class (\d+) pos \(([-\d.]+),([-\d.]+),([-\d.]+)\) leg (.*?)(?: wp (\S+))? locus (\S+) floor_dy (\S+) steer (.*?) objective (.*)$",
    )
    .unwrap();
    let recycle_lv_re = Regex::new(
        r"^recycle_lv (\S+): seed (\d+) tick (\d+) unit (\d+) hub (\d+) hub_floor (\S+) feet_dy (\S+) hub_d (\S+) hub_r (\S+) ",
    )
    .unwrap();
    let shares_re = Regex::new(concat!(
        r"^shares (\S+): unit-s (\d+) \| walk-in-place (\d+) \([\d.]+ %\) \| locus H ([\d.]+) % A ([\d.]+) % ",
        r"N ([\d.]+) % \| steer idle ([\d.]+) fwd ([\d.]+) slide ([\d.]+) fan ([\d.]+) back ([\d.]+) ",
        r"ledge ([\d.]+) % \| slide-in-N ([\d.]+) % ",
        r"(?:\| rim (\d+) \([\d.]+ %\) on-level (\d+) longest (\d+) s )?",
        r"(?:\| contact20 ([\d.]+) % \| retarget (\d+) in (\d+) foot-s )?",
        r"(?:\| stand20 (\d+) in (\d+) foot-s \([\d.]+ %\) \[([^\]]*)\] )?",
        r"(?:\| seated (\d+) \([\d.]+ %\) foot (\d+) )?\| top (.*)$"
    ))
    .unwrap();

    for line in read_lines_lossy(path)? {
        if let Some(m) = noprog_re.captures(&line) {
            out.entry(m[1].to_string()).or_default().noprog = m[2].parse().ok();
        }
        if let Some(m) = deaths_re.captures(&line) {
            let mut n = [0i64; NCAUSE * 2];
            for (i, slot) in n.iter_mut().enumerate() {
                *slot = m
                    .get(i + 2)
                    .and_then(|g| g.as_str().parse::<i64>().ok())
                    .unwrap_or(0);
            }
            let mut sums = [0i64; NCAUSE];
            for i in 0..NCAUSE {
                sums[i] = n[i] + n[i + NCAUSE];
            }
            out.entry(m[1].to_string()).or_default().deaths = Some(sums);
        }
        if let Some(m) = recycle_re.captures(&line) {
            out.entry(m[1].to_string())
                .or_default()
                .recycles
                .push(RecycleEntry {
                    seed: m[2].parse().unwrap_or(0),
                    team: m[6].parse().unwrap_or(0),
                    pos: [
                        m[8].parse().unwrap_or(0.0),
                        m[9].parse().unwrap_or(0.0),
                        m[10].parse().unwrap_or(0.0),
                    ],
                    leg: m[11].to_string(),
                    locus: m[13].to_string(),
                    floor_dy: m[14].to_string(),
                    steer: m[15].to_string(),
                    objective: m[16].to_string(),
                });
        }
        if let Some(m) = recycle_lv_re.captures(&line) {
            if &m[7] != "-" {
                let feet_dy: f64 = m[7].parse().unwrap_or(0.0);
                let hub_d: f64 = m[8].parse().unwrap_or(0.0);
                let hub_r: f64 = m[9].parse().unwrap_or(0.0);
                if feet_dy.abs() > 3.0 && hub_d <= hub_r.clamp(6.0, 10.0) {
                    out.entry(m[1].to_string()).or_default().storey.push((
                        m[2].parse().unwrap_or(0),
                        m[3].parse().unwrap_or(0),
                        m[4].parse().unwrap_or(0),
                        m[5].parse().unwrap_or(0),
                    ));
                }
            }
        }
        if let Some(m) = shares_re.captures(&line) {
            let n_val: i64 = m[2].parse().unwrap_or(0);
            let mut tops = BTreeMap::new();
            for c in m[25].split_whitespace() {
                if let Some((k, v)) = c.rsplit_once(':') {
                    if let Ok(iv) = v.parse::<i64>() {
                        tops.insert(k.to_string(), iv);
                    }
                }
            }
            let rim = m.get(14).map(|_| {
                (
                    m[14].parse().unwrap_or(0),
                    m[15].parse().unwrap_or(0),
                    m[16].parse().unwrap_or(0),
                )
            });
            let cont = m.get(17).map(|_| {
                (
                    m[17].parse().unwrap_or(0.0),
                    m[18].parse().unwrap_or(0),
                    m[19].parse().unwrap_or(0),
                )
            });
            let stand = m.get(20).map(|_| {
                let mut by_beh = Vec::new();
                let raw = m.get(22).map(|g| g.as_str()).unwrap_or("");
                for b in raw.split(", ") {
                    if !b.is_empty() {
                        if let Some((bk, bv)) = b.rsplit_once(' ') {
                            by_beh.push((bk.to_string(), bv.parse().unwrap_or(0)));
                        }
                    }
                }
                (
                    m[20].parse().unwrap_or(0),
                    m[21].parse().unwrap_or(0),
                    by_beh,
                )
            });
            let (seated, foot) = match m.get(23) {
                None => (None, n_val),
                Some(_) => (m[23].parse().ok(), m[24].parse().unwrap_or(n_val)),
            };
            out.entry(m[1].to_string()).or_default().shares = Some(SharesEntry {
                n: n_val,
                wip: m[3].parse().unwrap_or(0),
                n_pct: m[6].parse().unwrap_or(0.0),
                slide: m[9].parse().unwrap_or(0.0),
                ledge: m[12].parse().unwrap_or(0.0),
                slide_in_n: m[13].parse().unwrap_or(0.0),
                tops,
                rim,
                cont,
                stand,
                seated,
                foot,
            });
        }
    }
    Ok(out)
}

pub fn load_run(dir: &Path, seeds: Option<&HashSet<i64>>) -> Result<BTreeMap<i64, SeedRun>> {
    let re = Regex::new(r"^sweep_s(\d+)\.txt$").unwrap();
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(m) = re.captures(name) {
            let s: i64 = m[1].parse()?;
            if seeds.is_none_or(|set| set.contains(&s)) {
                let err = dir.join(format!("sweep_s{s}.err"));
                out.insert(s, (parse_stdout(&path)?, parse_stderr(&err)?));
            }
        }
    }
    Ok(out)
}

pub fn parse_ctf(path: &Path) -> Result<Vec<(String, CtfRow)>> {
    let re = Regex::new(
        r"^\s+ctf (\S+): points (\d+)/(\d+) limits (\d+)/(\d+) result (.+?) at tick (\d+) pickups (\d+)/(\d+) drops (\d+)/(\d+)(?: timeouts (\d+))?(?: stalls (\d+)/(\d+))?",
    )
    .unwrap();
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, CtfRow> = HashMap::new();
    for line in read_lines_lossy(path)? {
        let Some(m) = re.captures(&line) else {
            continue;
        };
        let res = &m[6];
        let winner = if res.starts_with("team 0") {
            Some(0)
        } else if res.starts_with("team 1") {
            Some(1)
        } else {
            None
        };
        let key = m[1].to_string();
        let row = CtfRow {
            points: (m[2].parse()?, m[3].parse()?),
            limits: (m[4].parse()?, m[5].parse()?),
            winner,
            by_points: res.contains("by points"),
            pickups: (m[8].parse()?, m[9].parse()?),
            #[cfg(test)]
            timeouts: m.get(12).and_then(|g| g.as_str().parse().ok()).unwrap_or(0),
            #[cfg(test)]
            stalls: (
                m.get(13).and_then(|g| g.as_str().parse().ok()).unwrap_or(0),
                m.get(14).and_then(|g| g.as_str().parse().ok()).unwrap_or(0),
            ),
        };
        if !map.contains_key(&key) {
            order.push(key.clone());
        }
        map.insert(key, row);
    }
    Ok(order
        .into_iter()
        .map(|k| {
            let v = map.remove(&k).unwrap();
            (k, v)
        })
        .collect())
}

pub fn ctf_band(rs: &[CtfRow]) -> &'static str {
    let n = rs.len();
    let w0 = rs.iter().filter(|r| r.winner == Some(0)).count();
    let w1 = rs.iter().filter(|r| r.winner == Some(1)).count();
    let caps: i64 = rs.iter().map(|r| r.points.0 + r.points.1).sum();
    if n == 0 || (w0 + w1 == 0 && caps == 0) || (caps as f64 / n as f64) < CTF_PLAY_CAPTURES {
        return "no play";
    }
    let share = (w0 as f64 + (n - w0 - w1) as f64 / 2.0) / n as f64;
    if (0.40..=0.60).contains(&share) {
        "in"
    } else {
        "OUT"
    }
}

fn file_hash(path: &Path) -> Result<String> {
    let mut f = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let digest = h.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

fn completed_artifacts(
    out_dir: &Path,
    seed: i64,
    maps: &[String],
    botq: bool,
) -> Result<BTreeMap<String, String>> {
    let o = format!("sweep_s{seed}.txt");
    let e = format!("sweep_s{seed}.err");
    let rows: HashMap<String, StdoutRow> = parse_stdout(&out_dir.join(&o))?.into_iter().collect();
    let err_text = fs::read_to_string(out_dir.join(&e))?;
    let done_re = Regex::new(r"(?m)^(\S+) done \((\d+)/(\d+),").unwrap();
    let done: Vec<(String, usize, usize)> = done_re
        .captures_iter(&err_text)
        .filter_map(|c| Some((c[1].to_string(), c[2].parse().ok()?, c[3].parse().ok()?)))
        .collect();
    let expected: BTreeSet<String> = if !maps.is_empty() {
        maps.iter().cloned().collect()
    } else {
        done.iter().map(|(m, _, _)| m.clone()).collect()
    };
    if expected.is_empty() {
        bail!("missing/incomplete selected-map inventory");
    }
    if maps.is_empty() {
        let idxs: HashSet<usize> = done.iter().map(|(_, i, _)| *i).collect();
        let want_idxs: HashSet<usize> = (1..=expected.len()).collect();
        if done.len() != expected.len()
            || done.iter().any(|(_, _, n)| *n != expected.len())
            || idxs != want_idxs
        {
            bail!("missing/incomplete selected-map inventory");
        }
    }
    let row_keys: BTreeSet<String> = rows.keys().cloned().collect();
    if row_keys != expected || expected.iter().any(|m| rows[m].stuck_max.is_none()) {
        bail!("missing/incomplete result rows for selected maps");
    }
    let out_text = fs::read_to_string(out_dir.join(&o))?;
    let footer_re = Regex::new(r"(?m)^sweep: finished \d+/(\d+)  stuck_max median ").unwrap();
    let footer_n = footer_re
        .captures(&out_text)
        .and_then(|c| c[1].parse::<usize>().ok());
    if footer_n != Some(expected.len()) {
        bail!("missing/incomplete sweep scoreboard");
    }
    let mut artifacts = vec![o.clone(), e.clone()];
    if botq {
        for m in &expected {
            artifacts.push(format!("botq/{m}_s{seed}.csv"));
            artifacts.push(format!("botq/{m}_s{seed}.ev.csv"));
        }
    }
    for f in &artifacts {
        if f != &e && fs::metadata(out_dir.join(f))?.len() == 0 {
            bail!("empty required artifact");
        }
    }
    let mut hashes = BTreeMap::new();
    for f in artifacts {
        hashes.insert(f.clone(), file_hash(&out_dir.join(&f))?);
    }
    Ok(hashes)
}

fn reusable(receipt: &Path, identity: &Value, out_dir: &Path) -> bool {
    let Ok(text) = fs::read_to_string(receipt) else {
        return false;
    };
    let Ok(rec) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if rec.get("identity") != Some(identity) {
        return false;
    }
    let Some(seed) = identity.get("seed").and_then(|v| v.as_i64()) else {
        return false;
    };
    let maps: Vec<String> = identity
        .get("maps")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let botq = identity
        .get("botq")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let Ok(art) = completed_artifacts(out_dir, seed, &maps, botq) else {
        return false;
    };
    let art_val = Value::Object(
        art.into_iter()
            .map(|(k, v)| (k, Value::String(v)))
            .collect(),
    );
    rec.get("artifacts") == Some(&art_val)
}

fn write_completion(
    receipt: &Path,
    identity: &Value,
    artifacts: &BTreeMap<String, String>,
) -> Result<()> {
    let dir = receipt.parent().context("receipt has no parent")?;
    let tmp = dir.join(format!(
        ".sweep-receipt-{}-{}",
        std::process::id(),
        receipt
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("tmp")
    ));
    let mut obj = Map::new();
    obj.insert(
        "artifacts".into(),
        Value::Object(
            artifacts
                .iter()
                .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                .collect(),
        ),
    );
    obj.insert("identity".into(), identity.clone());
    fs::write(&tmp, serde_json::to_string(&Value::Object(obj))?)?;
    fs::rename(&tmp, receipt)?;
    Ok(())
}

fn read_gates_baseline_dir(gates_toml: &Path) -> Option<String> {
    let text = fs::read_to_string(gates_toml).ok()?;
    let re = Regex::new(r#"^\s*baseline_dir\s*=\s*"([^"]+)""#).ok()?;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        if let Some(c) = re.captures(trimmed) {
            return Some(c[1].to_string());
        }
    }
    None
}

// Unix needs an exec bit; elsewhere a plain file is enough.
fn is_executable(m: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        m.is_file()
    }
}

fn local_timestamp() -> String {
    Command::new("date")
        .arg("+%Y-%m-%d %H:%M")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "0000-00-00 00:00".into())
}

fn py_env_hash(env: &BTreeMap<String, String>) -> String {
    let mut s = String::from("{");
    for (i, (k, v)) in env.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&serde_json::to_string(k).unwrap());
        s.push_str(": ");
        s.push_str(&serde_json::to_string(v).unwrap());
    }
    s.push('}');
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let d = h.finalize();
    let mut hex = String::with_capacity(64);
    for b in d {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let root = util::repo_root();
    let mut out_arg: Option<String> = None;
    let mut seeds_arg = "1-8".to_string();
    let mut ticks: i64 = 60000;
    let mut maps: Vec<String> = Vec::new();
    let mut target = root.join("engine/target").to_string_lossy().into_owned();
    let mut jobs: usize = 0;
    let mut threads: usize = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let mut baseline: Option<String> = None;
    let mut check_arg: Option<String> = None;
    let mut reuse = false;
    let mut mode = "con".to_string();
    let mut era = "gcw".to_string();
    let mut report_only = false;
    let mut botq = false;
    let mut no_botq_report = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask fidelity sweep-seeds --out DIR [--seeds 1-8] [--ticks 60000] [--maps M...] [--target DIR] [--jobs N] [--threads N] [--baseline DIR] [--check FILE] [--reuse] [--mode con|ctf|1flag] [--era gcw|cw] [--report-only] [--botq] [--no-botq-report]"
                );
                return Ok(0);
            }
            "--out" => {
                out_arg = Some(args.get(i + 1).context("--out needs value")?.clone());
                i += 2;
            }
            "--seeds" => {
                seeds_arg = args.get(i + 1).context("--seeds needs value")?.clone();
                i += 2;
            }
            "--ticks" => {
                ticks = args.get(i + 1).context("--ticks needs value")?.parse()?;
                i += 2;
            }
            "--maps" => {
                i += 1;
                while i < args.len() && !args[i].starts_with("--") {
                    maps.push(args[i].clone());
                    i += 1;
                }
            }
            "--target" => {
                target = args.get(i + 1).context("--target needs value")?.clone();
                i += 2;
            }
            "--jobs" => {
                jobs = args.get(i + 1).context("--jobs needs value")?.parse()?;
                i += 2;
            }
            "--threads" => {
                threads = args.get(i + 1).context("--threads needs value")?.parse()?;
                i += 2;
            }
            "--baseline" => {
                baseline = Some(args.get(i + 1).context("--baseline needs value")?.clone());
                i += 2;
            }
            "--check" => {
                check_arg = Some(args.get(i + 1).context("--check needs value")?.clone());
                i += 2;
            }
            "--reuse" => {
                reuse = true;
                i += 1;
            }
            "--mode" => {
                mode = args.get(i + 1).context("--mode needs value")?.clone();
                if !matches!(mode.as_str(), "con" | "ctf" | "1flag") {
                    return util::usage(format!("invalid --mode: {mode}"));
                }
                i += 2;
            }
            "--era" => {
                era = args.get(i + 1).context("--era needs value")?.clone();
                if !matches!(era.as_str(), "gcw" | "cw") {
                    return util::usage(format!("invalid --era: {era}"));
                }
                i += 2;
            }
            "--report-only" => {
                report_only = true;
                i += 1;
            }
            "--botq" => {
                botq = true;
                i += 1;
            }
            "--no-botq-report" => {
                no_botq_report = true;
                i += 1;
            }
            other => {
                return util::usage(format!("unrecognized argument: {other}"));
            }
        }
    }

    let Some(out_str) = out_arg else {
        return util::usage("--out is required");
    };
    let out = if Path::new(&out_str).is_absolute() {
        PathBuf::from(&out_str)
    } else {
        std::env::current_dir()?.join(&out_str)
    };
    fs::create_dir_all(&out)?;
    let seeds = parse_seeds(&seeds_arg)?;
    let target_abs = if Path::new(&target).is_absolute() {
        PathBuf::from(&target)
    } else {
        std::env::current_dir()?.join(&target)
    };
    let exe = target_abs.join("release/examples/round_to_outcome");
    let mroot = main_root(&root)?;
    let lock_path = mroot.join("engine/artifacts/loop/ci.lock");
    let gates_toml = mroot.join("engine/artifacts/loop/gates.toml");

    let mut wall: Option<f64> = None;
    let mut rcs: BTreeMap<i64, i32> = BTreeMap::new();

    if !report_only {
        let is_exec = fs::metadata(&exe)
            .map(|m| is_executable(&m))
            .unwrap_or(false);
        if !is_exec {
            bail!(
                "sweep_seeds: no {} \u{2014} build it: cargo build --release -p game --example round_to_outcome",
                exe.display()
            );
        }
        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        env.insert("STUCK_CENSUS".into(), "1".into());
        env.insert("SWEEP_DEATHS".into(), "1".into());
        env.insert("SWEEP_THREADS".into(), threads.to_string());
        if mode != "con" {
            env.insert("SWEEP_MODE".into(), mode.clone());
        }
        if era != "gcw" {
            env.insert("SWEEP_ERA".into(), era.clone());
        }
        if botq {
            env.insert(
                "BOT_SAMPLES".into(),
                out.join("botq").to_string_lossy().into_owned(),
            );
            env.insert("BOT_SAMPLES_SECS".into(), "540".into());
        }
        let binary_hash = file_hash(&exe)?;
        let exe_real = fs::canonicalize(&exe).unwrap_or_else(|_| exe.clone());
        let env_hash = py_env_hash(&env);

        if let Some(parent) = lock_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lk = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .with_context(|| format!("opening lock {}", lock_path.display()))?;
        println!("[sweep_seeds] waiting for {}", lock_path.display());
        lk.lock().context("locking ci.lock")?;

        let t_all = Instant::now();
        let workers = if jobs > 0 { jobs } else { seeds.len().max(1) };
        let queue = Arc::new(Mutex::new(seeds.clone().into_iter()));
        let results = Arc::new(Mutex::new(BTreeMap::<i64, i32>::new()));
        let engine_dir = root.join("engine");

        std::thread::scope(|s| {
            for _ in 0..workers {
                let queue = Arc::clone(&queue);
                let results = Arc::clone(&results);
                let out = &out;
                let exe = &exe;
                let exe_real = &exe_real;
                let engine_dir = &engine_dir;
                let maps = &maps;
                let env = &env;
                let binary_hash = &binary_hash;
                let env_hash = &env_hash;
                s.spawn(move || loop {
                    let seed = { queue.lock().unwrap().next() };
                    let Some(seed) = seed else {
                        break;
                    };
                    let o = out.join(format!("sweep_s{seed}.txt"));
                    let e = out.join(format!("sweep_s{seed}.err"));
                    let receipt = out.join(format!("sweep_s{seed}.complete.json"));
                    let identity = serde_json::json!({
                        "binary": binary_hash,
                        "botq": botq,
                        "environment": env_hash,
                        "executable": exe_real.to_string_lossy(),
                        "maps": maps,
                        "seed": seed,
                        "threads": threads,
                        "ticks": ticks,
                        "version": 1,
                    });
                    if reuse && reusable(&receipt, &identity, out) {
                        results.lock().unwrap().insert(seed, 0);
                        continue;
                    }
                    let _ = fs::remove_file(&receipt);
                    if botq {
                        if let Ok(rd) = fs::read_dir(out.join("botq")) {
                            let s1 = format!("_s{seed}.csv");
                            let s2 = format!("_s{seed}.ev.csv");
                            for entry in rd.flatten() {
                                let p = entry.path();
                                if let Some(n) = p.file_name().and_then(|x| x.to_str()) {
                                    if n.ends_with(&s1) || n.ends_with(&s2) {
                                        let _ = fs::remove_file(&p);
                                    }
                                }
                            }
                        }
                    }
                    let t0 = Instant::now();
                    let mut rc = 1i32;
                    if let (Ok(fo), Ok(fe)) = (File::create(&o), File::create(&e)) {
                        let mut cmd = Command::new(exe);
                        cmd.arg(ticks.to_string())
                            .arg(seed.to_string())
                            .args(maps)
                            .current_dir(engine_dir)
                            .env_clear()
                            .envs(env)
                            .stdout(fo)
                            .stderr(fe);
                        if let Ok(st) = cmd.status() {
                            rc = st.code().unwrap_or(1);
                        }
                    }
                    if rc == 0 {
                        let res = completed_artifacts(out, seed, maps, botq).and_then(|art| {
                            if file_hash(exe)? != *binary_hash {
                                bail!("binary changed during run");
                            }
                            write_completion(&receipt, &identity, &art)?;
                            Ok(())
                        });
                        if let Err(exc) = res {
                            eprintln!("[sweep_seeds] seed {seed}: incomplete output: {exc}");
                            rc = 1;
                        }
                    }
                    println!(
                        "[sweep_seeds] seed {seed}: exit {rc}, {:.0} s",
                        t0.elapsed().as_secs_f64()
                    );
                    results.lock().unwrap().insert(seed, rc);
                });
            }
        });
        wall = Some(t_all.elapsed().as_secs_f64());
        rcs = results.lock().unwrap().clone();
    }

    let seed_set: HashSet<i64> = seeds.iter().copied().collect();
    let run_data = load_run(&out, Some(&seed_set))?;
    let missing: Vec<i64> = seeds
        .iter()
        .copied()
        .filter(|s| !run_data.contains_key(s))
        .collect();
    if !missing.is_empty() {
        bail!("sweep_seeds: no output for seeds {missing:?}");
    }
    let stats = per_map(&run_data);
    let base_vec = match &baseline {
        Some(b) => Some(per_map(&load_run(Path::new(b), Some(&seed_set))?)),
        None => None,
    };
    let base_map: Option<HashMap<String, &MapStats>> = base_vec
        .as_ref()
        .map(|v| v.iter().map(|(k, s)| (k.clone(), s)).collect());

    let commit = util::git(
        &root,
        &["rev-parse".into(), "--short".into(), "HEAD".into()],
    )
    .unwrap_or_default()
    .trim()
    .to_string();
    let seeds_space: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
    let maps_part = if maps.is_empty() {
        String::new()
    } else {
        format!(" {}", maps.join(" "))
    };
    let wall_part = match wall {
        Some(w) => format!(
            "{w:.0} s ({} seeds at once, SWEEP_THREADS={threads})",
            if jobs > 0 { jobs } else { seeds.len() }
        ),
        None => "not run here (--report-only)".into(),
    };
    let mut lines = vec![
        format!(
            "# Round sweep over {} seeds \u{2014} {}",
            seeds.len(),
            local_timestamp()
        ),
        String::new(),
        format!(
            "- tree `{}` at `{commit}`; binary `{}`",
            root.display(),
            exe.display()
        ),
        format!(
            "- `round_to_outcome {ticks} <seed>{maps_part}`, seeds {seeds_arg} ({}); STUCK_CENSUS=1 SWEEP_DEATHS=1 (stderr only)",
            seeds_space.join(" ")
        ),
        format!("- wall time: {wall_part}"),
    ];
    let failed_seeds: Vec<i64> = seeds
        .iter()
        .copied()
        .filter(|s| rcs.get(s).copied().unwrap_or(0) != 0)
        .collect();
    if !failed_seeds.is_empty() {
        lines.push(format!(
            "- **FAILED seeds: {failed_seeds:?}** (see sweep_s<seed>.err)"
        ));
    }
    if let Some(ref b) = baseline {
        lines.push(format!(
            "- baseline: `{b}` (\u{0394} columns, over the same seeds; its rounds are those files)"
        ));
    }
    let mut rc = if !failed_seeds.is_empty() { 1 } else { 0 };
    let check_path = match check_arg {
        Some(c) => Some(PathBuf::from(c)),
        None if seeds.contains(&42) => {
            read_gates_baseline_dir(&gates_toml).map(|d| Path::new(&d).join("sweep_main_1.txt"))
        }
        None => None,
    };
    if let Some(cp) = check_path {
        if seeds.contains(&42) {
            let (ok, clines) = sweep_report::check_42(&out, &cp, !maps.is_empty())?;
            lines.push(String::new());
            lines.push("## Instrument check".into());
            lines.extend(clines);
            if !ok && rc == 0 {
                rc = 2;
            }
        }
    }
    lines.push(String::new());
    lines.push("## Per map".into());
    lines.push(String::new());
    lines.extend(sweep_report::table(&stats, seeds.len(), base_map.as_ref()));

    let ctf = sweep_report::ctf_table(&out, &seeds)?;
    if !ctf.is_empty() {
        lines.push(String::new());
        lines.push("## CTF (card GCTF)".into());
        lines.push(String::new());
        lines.push(format!("Mode {mode}, era {era}."));
        lines.push(String::new());
        lines.extend(ctf);
    }

    lines.push(String::new());
    lines.push(
        "Deaths are summed over the seeds and both teams: kills = `Event::Kill`, world = `Event::EnvDeath` (region / fall / veh = a destroyed vehicle's rider / blast = an attackerless blast / stalled = recycled / suicide = confirmed Respawn / hero_exhausted = hero time drain with no credited attacker). noprog = alive units on one leg or with stationary flight intent >= NO_PROGRESS_TICKS at the round's end, summed over the seeds; recycled = bots the last resort gave up, summed over the seeds."
            .into(),
    );
    lines.push(String::new());
    lines.push("## Recycles".into());
    lines.push(String::new());
    lines.extend(sweep_report::recycle_section(&stats));
    lines.push(String::new());
    lines.push(
        "## Walking in place, off graph, sliding (shares of alive unit-seconds, over the seeds)"
            .into(),
    );
    lines.push(String::new());
    lines.extend(sweep_report::shares_section(&stats));

    let botq_dir = out.join("botq");
    if botq_dir.is_dir() && !no_botq_report {
        lines.push(String::new());
        lines.push(
            "## Bot quality (card BOTM; 4 Hz samples, 40 - 540 s of each round; `scripts/bot_quality.py`)"
                .into(),
        );
        lines.push(String::new());
        lines.extend(bot_quality::seeds_section(&botq_dir, 540.0)?);
    }

    let report = lines.join("\n");
    fs::write(out.join("seeds.md"), format!("{report}\n"))?;
    println!("{report}");
    Ok(rc)
}

#[cfg(test)]
#[path = "sweep_seeds_tests.rs"]
mod sweep_tests;
