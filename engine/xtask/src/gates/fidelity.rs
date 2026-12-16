//! The fidelity gate (card FIDL): bot and map numbers from a finished
//! `cargo xtask fidelity sweep-seeds --botq` run compared with the
//! gates.toml [fidelity] baselines (port of the gates.py fidelity half).

use super::toml::Tv;
use crate::fidelity::{bot_quality, loop_spells, sweep_seeds};
use crate::json::num::{float_repr, fsum};
use crate::json::{quote, Value};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Which way is better is set per metric in gates.toml; these are measured.
pub const FID_BOTQ: [&str; 12] = [
    "still_pct",
    "mate_3_pct",
    "mate_1p5_pct",
    "contact20_pct",
    "rev_mean",
    "rev6_pct",
    "pinball_pct",
    "idle20_pct",
    "stand20_pct",
    "teamkill_pct",
    "deaths_per_min",
    "loop20",
];
/// Per map these are sums over the seeds and so is the all-map value; the rest are means.
pub const FID_SUM: [&str; 3] = ["recycled", "noprog", "loop20"];

/// One metric's values: per map in measured order, and over all maps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metric {
    pub maps: Vec<(String, f64)>,
    pub agg: Option<f64>,
    /// Integer counts (loop20), written without a decimal point.
    pub int: bool,
}

impl Metric {
    pub fn map(&self, k: &str) -> Option<f64> {
        self.maps.iter().find(|(m, _)| m == k).map(|(_, v)| *v)
    }
}

pub type FidValues = BTreeMap<String, Metric>;

/// A compared value: (metric, map or "", baseline, now).
pub type Item = (String, String, f64, f64);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FidRes {
    pub regress: Vec<Item>,
    pub declared: Vec<Item>,
    pub better: Vec<Item>,
    pub checked: usize,
}

#[derive(Clone, Debug)]
pub enum FidNum {
    Int(i64),
    Float(f64),
}

impl Serialize for FidNum {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            FidNum::Int(i) => s.serialize_i64(*i),
            FidNum::Float(f) => crate::json::write::f64(f, s),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct MetricJson {
    pub agg: Option<FidNum>,
    pub maps: BTreeMap<String, FidNum>,
}

fn num_val(v: f64, int: bool) -> FidNum {
    if int && v.fract() == 0.0 && v.abs() < 9e15 {
        FidNum::Int(v as i64)
    } else {
        FidNum::Float(v)
    }
}

/// {metric: {"agg", "maps"}} as typed JSON (keys sorted for Style::sorted).
pub fn values_json(vals: &FidValues) -> BTreeMap<String, MetricJson> {
    vals.iter()
        .map(|(m, r)| {
            let maps = r
                .maps
                .iter()
                .map(|(k, v)| (k.clone(), num_val(*v, r.int)))
                .collect();
            let agg = r.agg.map(|a| num_val(a, r.int));
            (m.clone(), MetricJson { agg, maps })
        })
        .collect()
}

/// The inverse of values_json (a missing or non-number value is left out).
pub fn values_from_json(v: &Value) -> FidValues {
    let mut out = FidValues::new();
    let Some(obj) = v.as_obj() else {
        return out;
    };
    for (m, rec) in obj {
        let mut metric = Metric::default();
        if let Some(maps) = rec.get("maps").and_then(Value::as_obj) {
            for (k, x) in maps {
                if let Some(f) = x.as_f64() {
                    metric.maps.push((k.clone(), f));
                }
                metric.int |= matches!(x, Value::Int(_));
            }
        }
        metric.agg = rec.get("agg").and_then(Value::as_f64);
        out.insert(m.clone(), metric);
    }
    out
}

fn botq_one(f: &Path) -> Result<Vec<(String, f64)>> {
    let name = f.to_string_lossy();
    let ev = Path::new(&format!("{}.ev.csv", &name[..name.len() - 4])).to_path_buf();
    let events = bot_quality::load_events(Some(&ev))?;
    let lives = bot_quality::load_port(f)?;
    let evs = (!events.is_empty()).then_some(events.as_slice());
    let mut m = bot_quality::measure(&lives, evs, 40.0, 540.0, None);
    // RLOOP counts whole-life spells, including the opening (no 40 s warm-up cut).
    let n = loop_spells::measure_file(f, 20.0, false)?.len();
    m.retain(|(k, _)| k != "loop20");
    m.push(("loop20".into(), n as f64));
    Ok(m)
}

/// The fidelity values of a finished sweep-seeds --botq out dir.
pub fn fidelity_measure(d: &Path) -> Result<FidValues> {
    let run = sweep_seeds::load_run(d, None)?;
    if run.is_empty() {
        bail!("no sweep_s<seed>.txt");
    }
    let stats = sweep_seeds::per_map(&run);
    let mut out: BTreeMap<&str, Metric> = BTreeMap::new();
    let mut put = |m: &'static str, k: &str, v: f64| {
        out.entry(m).or_default().maps.push((k.to_string(), v));
    };
    for (k, st) in &stats {
        let n = if st.n == 0 { 1 } else { st.n };
        put("finished_pct", k, 100.0 * st.fin as f64 / n as f64);
        if !st.sm.is_empty() {
            if let Some(med) = st.sm_med {
                put("stuck_max_med", k, med as f64);
            }
        }
        if let Some(r) = st.recycled {
            put("recycled", k, r as f64);
        }
        if let Some(np) = st.noprog {
            put("noprog", k, np as f64);
        }
        if let Some(deaths) = st.deaths {
            let tot: i64 = deaths.iter().sum();
            let tot = if tot == 0 { 1 } else { tot };
            put(
                "world_death_pct",
                k,
                100.0 * deaths[1..].iter().sum::<i64>() as f64 / tot as f64,
            );
        }
        if !st.shares.is_empty() {
            let w: i64 = st.shares.iter().map(|x| x.n).sum();
            let w = if w == 0 { 1 } else { w } as f64;
            put(
                "wip_pct",
                k,
                100.0 * st.shares.iter().map(|x| x.wip).sum::<i64>() as f64 / w,
            );
            put(
                "offgraph_pct",
                k,
                fsum(st.shares.iter().map(|x| x.n_pct * x.n as f64)) / w,
            );
        }
    }
    // The 4 Hz samples, grouped by map in file name order.
    let bq = d.join("botq");
    let mut by: Vec<(String, Vec<std::path::PathBuf>)> = Vec::new();
    if bq.is_dir() {
        let mut names: Vec<String> = std::fs::read_dir(&bq)
            .with_context(|| format!("reading {}", bq.display()))?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for f in names {
            if f.ends_with(".csv") && !f.ends_with(".ev.csv") && f.contains("_s") {
                let key = f
                    .rsplit_once("_s")
                    .map(|(a, _)| a)
                    .unwrap_or(&f)
                    .to_string();
                let path = bq.join(&f);
                match by.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, v)) => v.push(path),
                    None => by.push((key, vec![path])),
                }
            }
        }
    }
    let flat: Vec<&std::path::PathBuf> = by.iter().flat_map(|(_, v)| v.iter()).collect();
    let got = measure_all(&flat)?;
    for (k, files) in &by {
        let mut files: Vec<&std::path::PathBuf> = files.iter().collect();
        files.sort();
        for key in FID_BOTQ {
            let v: Vec<f64> = files
                .iter()
                .filter_map(|f| got.get(*f))
                .filter_map(|m| m.iter().find(|(n, _)| n == key).map(|(_, x)| *x))
                .filter(|x| !x.is_nan())
                .collect();
            if !v.is_empty() {
                let s = fsum(v.iter().copied());
                let val = if FID_SUM.contains(&key) {
                    s
                } else {
                    s / v.len() as f64
                };
                out.entry(key).or_default().maps.push((k.clone(), val));
            }
        }
    }
    let mut res = FidValues::new();
    for (m, mut rec) in out {
        if rec.maps.is_empty() {
            continue;
        }
        let s = fsum(rec.maps.iter().map(|(_, v)| *v));
        rec.agg = Some(if FID_SUM.contains(&m) {
            s
        } else {
            s / rec.maps.len() as f64
        });
        rec.int = m == "loop20";
        res.insert(m.to_string(), rec);
    }
    Ok(res)
}

/// Python's not (x > y): true for NaN too.
fn not_above(x: f64, y: f64) -> bool {
    !matches!(x.partial_cmp(&y), Some(std::cmp::Ordering::Greater))
}

/// Measure each sample file; the files are independent, so a few threads.
fn measure_all(
    files: &[&std::path::PathBuf],
) -> Result<BTreeMap<std::path::PathBuf, Vec<(String, f64)>>> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 16)
        .min(files.len().max(1));
    let chunks: Vec<Vec<&std::path::PathBuf>> = (0..threads)
        .map(|i| files.iter().skip(i).step_by(threads).copied().collect())
        .collect();
    type Measured = Vec<(std::path::PathBuf, Vec<(String, f64)>)>;
    let results: Vec<Result<Measured>> = std::thread::scope(|s| {
        let hs: Vec<_> = chunks
            .iter()
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|f| Ok(((*f).clone(), botq_one(f)?)))
                        .collect::<Result<Vec<_>>>()
                })
            })
            .collect();
        hs.into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| bail!("a measuring thread panicked"))
            })
            .collect()
    });
    let mut out = BTreeMap::new();
    for r in results {
        out.extend(r?);
    }
    Ok(out)
}

fn num(spec: &Tv, key: &str) -> f64 {
    spec.get(key).and_then(Tv::as_f64).unwrap_or(0.0)
}

/// Allowed worsening for one value: max(abs, rel * |baseline|).
pub fn fidelity_tol(spec: &Tv, base: f64, scope: &str) -> f64 {
    let a = num(spec, &format!("tol_{scope}_abs"));
    let r = num(spec, &format!("tol_{scope}_rel")) * base.abs();
    // Python max(): the first wins a tie or a NaN.
    if r > a {
        r
    } else {
        a
    }
}

fn dir_of(spec: &Tv) -> &str {
    spec.get("dir").and_then(Tv::as_str).unwrap_or("track")
}

/// A configured baseline value (None when absent or not a number).
fn base_val(v: Option<&Tv>) -> Option<f64> {
    v.and_then(Tv::as_f64)
}

/// Required finite observations that are missing (metric@agg, metric@map).
pub fn fidelity_missing(cfg: &Tv, new: &FidValues) -> Vec<String> {
    let finite = |v: Option<f64>| v.is_some_and(f64::is_finite);
    let mut missing = Vec::new();
    let empty = Metric::default();
    for (m, spec) in cfg.get("metrics").map(Tv::items).unwrap_or(&[]) {
        if dir_of(spec) == "track" {
            continue;
        }
        let cur = new.get(m).unwrap_or(&empty);
        if base_val(spec.get("agg")).is_some() && !finite(cur.agg) {
            missing.push(format!("{m}@agg"));
        }
        for (k, b) in spec.get("maps").map(Tv::items).unwrap_or(&[]) {
            if base_val(Some(b)).is_some() && !finite(cur.map(k)) {
                missing.push(format!("{m}@{k}"));
            }
        }
    }
    missing
}

/// Compare measured values with the baselines. allow: metric, metric@map,
/// metric@agg, @map, all.
pub fn fidelity_compare(cfg: &Tv, new: &FidValues, allow: &BTreeSet<String>) -> FidRes {
    let mut res = FidRes::default();
    for (m, spec) in cfg.get("metrics").map(Tv::items).unwrap_or(&[]) {
        let direction = dir_of(spec);
        let Some(cur) = new.get(m) else { continue };
        if direction == "track" || (cur.maps.is_empty() && cur.agg.is_none()) {
            continue;
        }
        let sgn = if direction == "down" { 1.0 } else { -1.0 };
        let mut rows = vec![(String::new(), base_val(spec.get("agg")), cur.agg, "agg")];
        for (k, b) in spec.get("maps").map(Tv::items).unwrap_or(&[]) {
            rows.push((k.clone(), base_val(Some(b)), cur.map(k), "map"));
        }
        for (k, b, v, scope) in rows {
            let (Some(b), Some(v)) = (b, v) else { continue };
            res.checked += 1;
            let worse = sgn * (v - b);
            let tol = fidelity_tol(spec, b, scope);
            let item = (m.clone(), k.clone(), b, v);
            if worse > tol {
                let free = allow.contains("all")
                    || allow.contains(m)
                    || (!k.is_empty()
                        && (allow.contains(&format!("{m}@{k}"))
                            || allow.contains(&format!("@{k}"))))
                    || (k.is_empty() && allow.contains(&format!("{m}@agg")));
                if free {
                    res.declared.push(item);
                } else {
                    res.regress.push(item);
                }
            } else if worse < -tol {
                res.better.push(item);
            }
        }
    }
    res
}

/// MAIN's own values on the confirm seeds, or None when not taken for these seeds.
pub fn confirm_base(cfg: &Tv, path: &Path) -> Option<FidValues> {
    let text = std::fs::read_to_string(path).ok()?;
    let d = Value::parse(&text).ok()?;
    let seeds = match d.get("seeds") {
        Some(Value::Str(s)) => s.clone(),
        Some(Value::Null) | None => "None".into(),
        Some(v) => v
            .text(crate::json::Style::line().allow_nan())
            .unwrap_or_default(),
    };
    let want = cfg
        .get("confirm_seeds")
        .map(Tv::as_text)
        .unwrap_or_else(|| "None".into());
    (seeds == want).then(|| d.get("values").map(values_from_json).unwrap_or_default())
}

/// Dropped: (metric, map, base, first block, second block).
pub type Dropped = (String, String, f64, f64, f64);

/// Second look at a per-map failure (and at an all-map SUM): keep it only
/// when the second seed block is worse too. Returns (kept, dropped).
pub fn fidelity_confirm(
    cfg: &Tv,
    res: &FidRes,
    new2: &FidValues,
    base2: Option<&FidValues>,
) -> (Vec<Item>, Vec<Dropped>) {
    let (mut kept, mut dropped) = (Vec::new(), Vec::new());
    let empty = Tv::empty();
    for (m, k, b, v) in &res.regress {
        let spec = cfg.get("metrics").and_then(|t| t.get(m)).unwrap_or(&empty);
        let sgn = if spec.get("dir").and_then(Tv::as_str) == Some("down") {
            1.0
        } else {
            -1.0
        };
        let cur2 = new2.get(m);
        let main2 = base2.and_then(|b| b.get(m));
        if k.is_empty() {
            let v2 = cur2.and_then(|c| c.agg);
            let b2 = main2.and_then(|c| c.agg);
            match (FID_SUM.contains(&m.as_str()), v2, b2) {
                (true, Some(v2), Some(b2))
                    if not_above(sgn * (v2 - b2), fidelity_tol(spec, b2, "agg")) =>
                {
                    dropped.push((m.clone(), k.clone(), *b, *v, v2))
                }
                _ => kept.push((m.clone(), k.clone(), *b, *v)),
            }
            continue;
        }
        let v2 = cur2.and_then(|c| c.map(k));
        let b2 = main2.and_then(|c| c.map(k)).unwrap_or(*b);
        match v2 {
            Some(v2) if not_above(sgn * (v2 - b2), fidelity_tol(spec, b2, "map")) => {
                dropped.push((m.clone(), k.clone(), *b, *v, v2))
            }
            _ => kept.push((m.clone(), k.clone(), *b, *v)),
        }
    }
    (kept, dropped)
}

fn cfg_str(cfg: &Tv, key: &str) -> String {
    cfg.get(key)
        .map(Tv::as_text)
        .unwrap_or_else(|| "None".into())
}

pub fn fidelity_dropped_note(dropped: &[Dropped], cfg: &Tv) -> String {
    if dropped.is_empty() {
        return String::new();
    }
    let mut l = vec![
        String::new(),
        format!(
            "## Worse on seeds {}, not confirmed on seeds {} (treated as noise)",
            cfg_str(cfg, "seeds"),
            cfg_str(cfg, "confirm_seeds")
        ),
        String::new(),
        "| metric | map | baseline | first block | second block |".into(),
        "|---|---|---|---|---|".into(),
    ];
    for (m, k, b, v, v2) in dropped {
        let k = if k.is_empty() { "(all maps)" } else { k };
        l.push(format!("| {m} | {k} | {b:.2} | {v:.2} | {v2:.2} |"));
    }
    l.join("\n") + "\n"
}

pub fn fidelity_report(res: &FidRes, cfg: &Tv) -> String {
    let src = cfg
        .get("source")
        .map(Tv::as_text)
        .unwrap_or_else(|| "?".into());
    let date = cfg
        .get("date")
        .map(Tv::as_text)
        .unwrap_or_else(|| "?".into());
    let mut l = vec![
        "# Fidelity gate".to_string(),
        String::new(),
        format!("baselines: {src} ({date})"),
        String::new(),
    ];
    for (title, items) in [
        ("Worse, NOT declared", &res.regress),
        ("Worse, declared", &res.declared),
        ("Better than baseline", &res.better),
    ] {
        l.push(format!("## {title} ({})", items.len()));
        l.push(String::new());
        if !items.is_empty() {
            l.push("| metric | map | baseline | now | dir |".into());
            l.push("|---|---|---|---|---|".into());
            for (m, k, b, v) in items {
                let dir = cfg
                    .get("metrics")
                    .and_then(|t| t.get(m))
                    .and_then(|s| s.get("dir"))
                    .map(Tv::as_text)
                    .unwrap_or_else(|| "None".into());
                let k = if k.is_empty() { "(all maps)" } else { k };
                l.push(format!("| {m} | {k} | {b:.2} | {v:.2} | {dir} |"));
            }
        }
        l.push(String::new());
    }
    l.join("\n") + "\n"
}

/// An approval marked `exposes` keeps only metric@map tokens of a `down`
/// metric whose main baseline there is above zero. Returns (kept, void).
pub fn exposed_filter(
    cfg: &Tv,
    allow: &BTreeSet<String>,
    exposes: &str,
) -> (BTreeSet<String>, Vec<String>) {
    if exposes.is_empty() {
        return (allow.clone(), Vec::new());
    }
    let (mut kept, mut void) = (BTreeSet::new(), Vec::new());
    for t in allow {
        let (m, k) = t.split_once('@').unwrap_or((t.as_str(), ""));
        let spec = cfg.get("metrics").and_then(|x| x.get(m));
        let base = if !k.is_empty() && k != "agg" {
            spec.and_then(|s| s.get("maps"))
                .and_then(|x| x.get(k))
                .and_then(Tv::as_f64)
        } else {
            None
        };
        let down = spec.and_then(|s| s.get("dir")).and_then(Tv::as_str) == Some("down");
        if spec.is_some_and(Tv::truthy) && down && base.is_some_and(|b| b > 0.0) {
            kept.insert(t.clone());
        } else {
            void.push(t.clone());
        }
    }
    void.sort();
    (kept, void)
}

/// A value as the rewrite writes it into gates.toml.
fn q(v: &Tv) -> String {
    match v {
        Tv::Str(s) => quote(s),
        Tv::Bool(b) => if *b { "true" } else { "false" }.into(),
        Tv::Float(f) => {
            let r: f64 = format!("{f:.4}").parse().unwrap_or(*f);
            float_repr(r)
        }
        other => other.as_text(),
    }
}

pub const FIDELITY_MARK: &str = "# ---- fidelity";

/// The [fidelity] block of gates.toml.
pub fn fidelity_toml(cfg: &Tv) -> String {
    let mut l = vec![
        "# ---- fidelity (card FIDL; values written by cargo xtask gates --rebaseline-fidelity, directions/tolerances hand-set) ----".to_string(),
        "[fidelity]".to_string(),
    ];
    for k in [
        "enabled",
        "seeds",
        "confirm_seeds",
        "ticks",
        "jobs",
        "source",
        "date",
    ] {
        if let Some(v) = cfg.get(k) {
            l.push(format!("{k} = {}", q(v)));
        }
    }
    for (m, spec) in cfg.get("metrics").map(Tv::items).unwrap_or(&[]) {
        l.push(String::new());
        l.push(format!("[fidelity.metrics.{m}]"));
        for (k, v) in spec.items() {
            if k != "maps" {
                l.push(format!("{k} = {}", q(v)));
            }
        }
        l.push(format!("[fidelity.metrics.{m}.maps]"));
        let mut maps: Vec<&(String, Tv)> = spec
            .get("maps")
            .map(Tv::items)
            .unwrap_or(&[])
            .iter()
            .collect();
        maps.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in maps {
            l.push(format!("{k} = {}", q(v)));
        }
    }
    l.join("\n") + "\n"
}

fn json_to_tv(v: &Value) -> Tv {
    match v {
        Value::Null => Tv::Str("None".into()),
        Value::Bool(b) => Tv::Bool(*b),
        Value::Int(i) => Tv::Int(*i),
        Value::BigInt(s) => Tv::Float(s.parse::<f64>().unwrap_or(f64::NAN)),
        Value::Float(f) => Tv::Float(*f),
        Value::Str(s) => Tv::Str(s.clone()),
        Value::Arr(a) => Tv::Arr(a.iter().map(json_to_tv).collect()),
        Value::Obj(o) => Tv::Table(o.iter().map(|(k, v)| (k.clone(), json_to_tv(v))).collect()),
    }
}

/// Rewrite the [fidelity] block of gates.toml with a fidelity_new.json's
/// values (all metrics, or just `only`). Text above the marker is kept.
pub fn fidelity_rebaseline(
    toml_path: &Path,
    new_json: &Path,
    only: Option<&BTreeSet<String>>,
    source: &str,
    date: &str,
) -> Result<()> {
    let new = Value::parse(
        &std::fs::read_to_string(new_json)
            .with_context(|| format!("reading {}", new_json.display()))?,
    )?;
    let text = std::fs::read_to_string(toml_path)?;
    let mut cfg = super::toml::parse(&text)?
        .get("fidelity")
        .cloned()
        .unwrap_or_else(Tv::empty);
    let keep = match text.find(FIDELITY_MARK) {
        Some(i) => text[..i].to_string(),
        None => format!("{text}\n"),
    };
    let metrics = cfg.entry("metrics", Tv::empty());
    for (m, rec) in new.as_obj().into_iter().flatten() {
        if only.is_some_and(|o| !o.contains(m)) {
            continue;
        }
        let spec = metrics.entry(m, Tv::Table(vec![("dir".into(), Tv::Str("track".into()))]));
        spec.set(
            "agg",
            rec.get("agg")
                .map(json_to_tv)
                .unwrap_or(Tv::Str("None".into())),
        );
        spec.set(
            "maps",
            rec.get("maps").map(json_to_tv).unwrap_or_else(Tv::empty),
        );
    }
    if !source.is_empty() {
        cfg.set("source", Tv::Str(source.into()));
    }
    if !date.is_empty() {
        cfg.set("date", Tv::Str(date.into()));
    }
    std::fs::write(toml_path, keep + &fidelity_toml(&cfg))?;
    Ok(())
}
