//! Bot rework census and proxy-gate tables (reads sweep_s<seed>.txt/.err and
//! --difficulty-check stderr; runs nothing).

use crate::util;
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

const TICK_HZ: f64 = 30.0;
const D1_KEYS: &[&str] = &[
    "thinks",
    "human",
    "human_far",
    "human_takes",
    "human_takes_far",
    "bot",
    "bot_far",
    "bot_takes",
    "bot_takes_far",
];
const COUNTS: &[&str] = &["recycles", "relocations", "stand20 foot-s"];
const TIMED: &[&str] = &[
    "think p50 us/call",
    "think p99 us/call",
    "think p50 us/think",
    "think p99 us/think",
];
const TIERS: &[&str] = &["easy", "normal", "hard", "elite"];
const T975: &[f64] = &[
    12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160,
    2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086,
];

#[derive(Clone, Debug)]
pub struct Acc {
    pub recycles: i64,
    pub relocations: i64,
    pub stand20: i64,
    pub foot_s: i64,
    pub recover: i64,
    pub b12: i64,
    pub fight: i64,
    pub flips: i64,
    pub kills: i64,
    pub round_ticks: i64,
    pub rounds: i64,
    pub finished: i64,
    pub d1: HashMap<&'static str, i64>,
    pub levers: BTreeMap<String, i64>,
    pub lever_foot_min: f64,
    pub think: Vec<[f64; 10]>,
}

impl Acc {
    pub fn blank() -> Self {
        let mut d1 = HashMap::new();
        for &k in D1_KEYS {
            d1.insert(k, 0);
        }
        Self {
            recycles: 0,
            relocations: 0,
            stand20: 0,
            foot_s: 0,
            recover: 0,
            b12: 0,
            fight: 0,
            flips: 0,
            kills: 0,
            round_ticks: 0,
            rounds: 0,
            finished: 0,
            d1,
            levers: BTreeMap::new(),
            lever_foot_min: 0.0,
            think: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum MetricVal {
    Int(i64),
    Float(f64),
}

impl MetricVal {
    pub fn as_f64(self) -> f64 {
        match self {
            MetricVal::Int(n) => n as f64,
            MetricVal::Float(f) => f,
        }
    }
}

struct Patterns {
    recycle: Regex,
    relocate: Regex,
    stand20: Regex,
    behave: Regex,
    hyst: Regex,
    deaths: Regex,
    d1: Regex,
    levers: Regex,
    think: Regex,
    round: Regex,
    maprow: Regex,
}

impl Patterns {
    fn new() -> Self {
        Self {
            recycle: Regex::new(r"^recycle (\S+): seed ").unwrap(),
            relocate: Regex::new(r"^relocate (\S+): seed ").unwrap(),
            stand20: Regex::new(r"^shares (\S+): .*\| stand20 (\d+) in (\d+) foot-s").unwrap(),
            behave: Regex::new(
                r"^behave (\S+): foot-s (\d+) \| (.*?) \| B12 cover (\d+) at-position (\d+) of fight (\d+)",
            )
            .unwrap(),
            hyst: Regex::new(r"^hyst (\S+): flips (\d+) kept (\d+)").unwrap(),
            deaths: Regex::new(r"^deaths (\S+): team0 kill (\d+) .*\| team1 kill (\d+) ").unwrap(),
            d1: Regex::new(
                r"^d1 (\S+) (.+?): thinks (\d+) \| human (\d+) far (\d+) \([\d.]+ %\) takes (\d+) far (\d+) \| bot (\d+) far (\d+) \([\d.]+ %\) takes (\d+) far (\d+)$",
            )
            .unwrap(),
            levers: Regex::new(
                r"^levers (\S+) (.+?): foot-min ([\d.]+) thinks (\d+) \| (.*) \| events (.*)$",
            )
            .unwrap(),
            think: Regex::new(
                r"^think (\S+): calls (\d+) p50 ([\d.]+) p99 ([\d.]+) max ([\d.]+) us \| thinks (\d+) p50 ([\d.]+) p99 ([\d.]+) \| proxy calls (\d+) p50 ([\d.]+) p99 ([\d.]+)",
            )
            .unwrap(),
            round: Regex::new(
                r"^round (\S+) s(\d+) (\S+) winner (\S+) margin (-?\d+) tickets \S+(?:\s+proxy (\d+) \S+ kills (\d+) deaths (\d+))?",
            )
            .unwrap(),
            maprow: Regex::new(r"(?i)^(\S+)\s+(?:team ([01]) wins at tick (\d+)|no outcome\b)")
                .unwrap(),
        }
    }
}

fn read_lines(path: &Path) -> Result<Vec<String>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(util::py_splitlines(&text)
        .into_iter()
        .map(|s| s.to_string())
        .collect())
}

fn pairs(text: &str) -> Vec<(String, i64)> {
    let toks: Vec<&str> = text.split_whitespace().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < toks.len() {
        if let Ok(v) = toks[i + 1].parse::<i64>() {
            out.push((toks[i].to_string(), v));
        }
        i += 2;
    }
    out
}

fn add_census_lines_with(acc: &mut Acc, lines: &[String], pat: &Patterns) {
    for line in lines {
        if pat.recycle.is_match(line) {
            acc.recycles += 1;
        } else if pat.relocate.is_match(line) {
            acc.relocations += 1;
        } else if let Some(m) = pat.stand20.captures(line) {
            acc.stand20 += m[2].parse::<i64>().unwrap_or(0);
        } else if let Some(m) = pat.behave.captures(line) {
            acc.foot_s += m[2].parse::<i64>().unwrap_or(0);
            for (k, v) in pairs(&m[3]) {
                if k == "recover" {
                    acc.recover += v;
                }
            }
            acc.b12 += m[4].parse::<i64>().unwrap_or(0);
            acc.fight += m[6].parse::<i64>().unwrap_or(0);
        } else if let Some(m) = pat.hyst.captures(line) {
            acc.flips += m[2].parse::<i64>().unwrap_or(0);
        } else if let Some(m) = pat.deaths.captures(line) {
            acc.kills += m[2].parse::<i64>().unwrap_or(0) + m[3].parse::<i64>().unwrap_or(0);
        } else if let Some(m) = pat.d1.captures(line) {
            if !m[2].starts_with("proxy ") {
                for (idx, &k) in D1_KEYS.iter().enumerate() {
                    let v = m[idx + 3].parse::<i64>().unwrap_or(0);
                    *acc.d1.entry(k).or_insert(0) += v;
                }
            }
        } else if let Some(m) = pat.levers.captures(line) {
            if !m[2].starts_with("proxy ") {
                acc.lever_foot_min += m[3].parse::<f64>().unwrap_or(0.0);
                let mut combined: BTreeMap<String, i64> = BTreeMap::new();
                for (k, v) in pairs(&m[5]) {
                    combined.insert(k, v);
                }
                for (k, v) in pairs(&m[6]) {
                    combined.insert(k, v);
                }
                for (k, v) in combined {
                    *acc.levers.entry(k).or_insert(0) += v;
                }
            }
        } else if let Some(m) = pat.think.captures(line) {
            let mut row = [0.0f64; 10];
            for (i, slot) in row.iter_mut().enumerate() {
                *slot = m[i + 2].parse::<f64>().unwrap_or(0.0);
            }
            acc.think.push(row);
        }
    }
}

fn load_seed(txt: &Path, err: &Path, ticks: i64, pat: &Patterns) -> Result<Acc> {
    let mut acc = Acc::blank();
    for line in read_lines(txt)? {
        if let Some(m) = pat.maprow.captures(&line) {
            acc.rounds += 1;
            if m.get(2).is_some() {
                acc.finished += 1;
            }
            let rt = m
                .get(3)
                .and_then(|s| s.as_str().parse::<i64>().ok())
                .unwrap_or(ticks);
            acc.round_ticks += rt;
        }
    }
    if err.exists() {
        let lines = read_lines(err)?;
        add_census_lines_with(&mut acc, &lines, pat);
    }
    Ok(acc)
}

pub fn load_dir(dir: &Path, ticks: i64) -> Result<BTreeMap<i64, Acc>> {
    let pat = Patterns::new();
    let seed_re = Regex::new(r"^sweep_s(\d+)\.txt$").unwrap();
    let mut txts = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
            if let Some(caps) = seed_re.captures(name) {
                let seed: i64 = caps[1].parse()?;
                txts.push((seed, path));
            }
        }
    }
    txts.sort_by(|a, b| a.1.cmp(&b.1));
    if txts.is_empty() {
        bail!("bot_census: no sweep_s<seed>.txt in {}", dir.display());
    }
    let mut out = BTreeMap::new();
    for (seed, txt) in txts {
        let err = txt.with_extension("err");
        out.insert(seed, load_seed(&txt, &err, ticks, &pat)?);
    }
    Ok(out)
}

pub fn merge<'a>(accs: impl IntoIterator<Item = &'a Acc>) -> Acc {
    let mut t = Acc::blank();
    for a in accs {
        t.recycles += a.recycles;
        t.relocations += a.relocations;
        t.stand20 += a.stand20;
        t.foot_s += a.foot_s;
        t.recover += a.recover;
        t.b12 += a.b12;
        t.fight += a.fight;
        t.flips += a.flips;
        t.kills += a.kills;
        t.round_ticks += a.round_ticks;
        t.rounds += a.rounds;
        t.finished += a.finished;
        for &k in D1_KEYS {
            *t.d1.entry(k).or_insert(0) += a.d1[k];
        }
        for (k, &v) in &a.levers {
            *t.levers.entry(k.clone()).or_insert(0) += v;
        }
        t.lever_foot_min += a.lever_foot_min;
        t.think.extend_from_slice(&a.think);
    }
    t
}

pub fn ratio(a: f64, b: f64, scale: f64) -> f64 {
    if b != 0.0 {
        scale * a / b
    } else {
        f64::NAN
    }
}

fn median(mut vals: Vec<f64>) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let n = vals.len();
    if n == 0 {
        return f64::NAN;
    }
    if n % 2 == 1 {
        vals[n / 2]
    } else {
        (vals[n / 2 - 1] + vals[n / 2]) / 2.0
    }
}

fn sample_variance(vals: &[f64]) -> f64 {
    let n = vals.len() as f64;
    let m = vals.iter().sum::<f64>() / n;
    vals.iter().map(|&x| (x - m).powi(2)).sum::<f64>() / (n - 1.0)
}

pub fn stdev(vals: &[f64]) -> f64 {
    sample_variance(vals).sqrt()
}

pub fn metrics(a: &Acc) -> Vec<(&'static str, MetricVal)> {
    let fm = a.foot_s as f64 / 60.0;
    let mut out = vec![
        ("recycles", MetricVal::Int(a.recycles)),
        ("relocations", MetricVal::Int(a.relocations)),
        ("stand20 foot-s", MetricVal::Int(a.stand20)),
        (
            "stand20 % of foot",
            MetricVal::Float(ratio(a.stand20 as f64, a.foot_s as f64, 100.0)),
        ),
        (
            "recover % of foot",
            MetricVal::Float(ratio(a.recover as f64, a.foot_s as f64, 100.0)),
        ),
        (
            "B12 cover % of fight",
            MetricVal::Float(ratio(a.b12 as f64, a.fight as f64, 100.0)),
        ),
        (
            "kills/min",
            MetricVal::Float(ratio(
                a.kills as f64,
                a.round_ticks as f64 / TICK_HZ / 60.0,
                1.0,
            )),
        ),
        (
            "kills/foot-min",
            MetricVal::Float(ratio(a.kills as f64, fm, 1.0)),
        ),
        (
            "flips/fight-min",
            MetricVal::Float(ratio(a.flips as f64, a.fight as f64 / 60.0, 1.0)),
        ),
        (
            "d1 bot far %",
            MetricVal::Float(ratio(a.d1["bot_far"] as f64, a.d1["bot"] as f64, 100.0)),
        ),
    ];
    if !a.think.is_empty() {
        out.push((
            "think p50 us/call",
            MetricVal::Float(median(a.think.iter().map(|t| t[1]).collect())),
        ));
        out.push((
            "think p99 us/call",
            MetricVal::Float(median(a.think.iter().map(|t| t[2]).collect())),
        ));
        out.push((
            "think p50 us/think",
            MetricVal::Float(median(a.think.iter().map(|t| t[5]).collect())),
        ));
        out.push((
            "think p99 us/think",
            MetricVal::Float(median(a.think.iter().map(|t| t[6]).collect())),
        ));
    }
    out
}

fn metric_get(ms: &[(&'static str, MetricVal)], name: &str) -> MetricVal {
    ms.iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| *v)
        .unwrap_or(MetricVal::Float(f64::NAN))
}

fn per_seed_mean(seeds: &BTreeMap<i64, Acc>, name: &str) -> Vec<f64> {
    seeds
        .values()
        .map(|a| metric_get(&metrics(a), name).as_f64())
        .filter(|x| !x.is_nan())
        .collect()
}

fn block_value(seeds: &BTreeMap<i64, Acc>, name: &str) -> MetricVal {
    if COUNTS.contains(&name) {
        let mut sum: i64 = 0;
        let n = seeds.len() as i64;
        for a in seeds.values() {
            if let MetricVal::Int(v) = metric_get(&metrics(a), name) {
                sum += v;
            }
        }
        if n > 0 && sum % n == 0 {
            MetricVal::Int(sum / n)
        } else {
            MetricVal::Float(sum as f64 / n as f64)
        }
    } else {
        let merged = merge(seeds.values());
        metric_get(&metrics(&merged), name)
    }
}

pub fn band(values: &[f64], n_a: usize, n_b: usize) -> f64 {
    if values.len() < 2 || n_a == 0 || n_b == 0 {
        return f64::NAN;
    }
    2.0 * stdev(values) * (1.0 / n_a as f64 + 1.0 / n_b as f64).sqrt()
}

fn block_band(seeds: &BTreeMap<i64, Acc>, name: &str, n_a: usize, n_b: usize) -> f64 {
    band(&per_seed_mean(seeds, name), n_a, n_b)
}

pub fn fmt_val(x: MetricVal) -> String {
    match x {
        MetricVal::Int(n) => n.to_string(),
        MetricVal::Float(f) => fmt_f64(f),
    }
}

fn fmt_f64(x: f64) -> String {
    if x.is_nan() {
        return "-".to_string();
    }
    if x.abs() < 1.0 {
        format!("{x:.3}")
    } else if x.abs() < 100.0 {
        format!("{x:.2}")
    } else {
        format!("{x:.1}")
    }
}

fn combine_maps(a: &BTreeMap<i64, Acc>, b: Option<&BTreeMap<i64, Acc>>) -> BTreeMap<i64, Acc> {
    let mut both = a.clone();
    if let Some(bm) = b {
        for (&k, v) in bm {
            both.insert(k, v.clone());
        }
    }
    both
}

fn lever_table(groups: &[(String, Acc)]) -> Vec<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for (_, g) in groups {
        for k in g.levers.keys() {
            names.insert(k.clone());
        }
    }
    let header_names: Vec<&str> = groups.iter().map(|(n, _)| n.as_str()).collect();
    let mut out = vec![
        format!("| lever per foot-min | {} |", header_names.join(" | ")),
        format!("|---|{}", "---:|".repeat(groups.len())),
    ];
    for n in names {
        let cells: Vec<String> = groups
            .iter()
            .map(|(_, g)| {
                let v = *g.levers.get(&n).unwrap_or(&0) as f64;
                fmt_f64(ratio(v, g.lever_foot_min, 1.0))
            })
            .collect();
        out.push(format!("| {n} | {} |", cells.join(" | ")));
    }
    let fms: Vec<String> = groups
        .iter()
        .map(|(_, g)| format!("{:.0}", g.lever_foot_min))
        .collect();
    out.push(format!("| (foot-min) | {} |", fms.join(" | ")));
    out
}

pub fn census(a: &Path, b: Option<&Path>, ticks: i64) -> Result<String> {
    let ma = load_dir(a, ticks)?;
    let mb = match b {
        Some(p) => Some(load_dir(p, ticks)?),
        None => None,
    };
    let merged_a = merge(ma.values());
    let names: Vec<&'static str> = metrics(&merged_a).into_iter().map(|(k, _)| k).collect();
    let both = combine_maps(&ma, mb.as_ref());
    let mut rows = vec![
        if let Some(ref bm) = mb {
            format!(
                "| metric | A ({} seeds) | B ({} seeds) | both | abs(A - B) | band | noise |",
                ma.len(),
                bm.len()
            )
        } else {
            format!(
                "| metric | A ({} seeds) | band ({} against {}) |",
                ma.len(),
                ma.len(),
                ma.len()
            )
        },
        format!("|---|{}", "---:|".repeat(if mb.is_some() { 6 } else { 2 })),
    ];
    for n in names {
        let va = block_value(&ma, n);
        if let Some(ref bm) = mb {
            let vb = block_value(bm, n);
            // Python keeps int-ness: abs of two ints stays an int, and
            // max(d, s) returns d unless s is larger.
            let d = match (va, vb) {
                (MetricVal::Int(x), MetricVal::Int(y)) => MetricVal::Int((x - y).abs()),
                _ => MetricVal::Float((va.as_f64() - vb.as_f64()).abs()),
            };
            let s = block_band(&both, n, ma.len(), bm.len());
            let noise = if !s.is_nan() && s > d.as_f64() {
                MetricVal::Float(s)
            } else {
                d
            };
            rows.push(format!(
                "| {n} | {} | {} | {} | {} | {} | {} |",
                fmt_val(va),
                fmt_val(vb),
                fmt_val(block_value(&both, n)),
                fmt_val(d),
                fmt_f64(s),
                fmt_val(noise)
            ));
        } else {
            rows.push(format!(
                "| {n} | {} | {} |",
                fmt_val(va),
                fmt_f64(block_band(&ma, n, ma.len(), ma.len()))
            ));
        }
    }
    let t = merge(both.values());
    rows.push(String::new());
    rows.push(format!(
        "rounds {} finished {}; recycles and relocations and stand20 foot-s are the mean per seed (all maps); the rest are ratios over the block; think rows are machine time (median over rounds); band = 2 sd sqrt(1/n_a + 1/n_b), sd the per-seed spread over every block shown",
        t.rounds, t.finished
    ));
    rows.push(String::new());
    rows.extend(lever_table(&[("all".to_string(), t)]));
    Ok(rows.join("\n"))
}

pub fn compare(
    base: &Path,
    cand: &Path,
    noise_dir: Option<&Path>,
    ticks: i64,
) -> Result<(String, usize)> {
    let mb = load_dir(base, ticks)?;
    let mc = load_dir(cand, ticks)?;
    let mn = match noise_dir {
        Some(p) => Some(load_dir(p, ticks)?),
        None => None,
    };
    let merged_b = merge(mb.values());
    let names: Vec<&'static str> = metrics(&merged_b).into_iter().map(|(k, _)| k).collect();
    let base_plus_noise = combine_maps(&mb, mn.as_ref());
    let mut rows = vec![
        "| metric | base | cand | cand - base | noise | verdict |".to_string(),
        "|---|---:|---:|---:|---:|---|".to_string(),
    ];
    let mut bad = 0usize;
    for n in names {
        let vb = block_value(&mb, n);
        let vc = block_value(&mc, n);
        let mut noise = block_band(&base_plus_noise, n, mb.len(), mc.len());
        if let Some(ref nm) = mn {
            let gap = (vb.as_f64() - block_value(nm, n).as_f64()).abs();
            noise = if noise.is_nan() { gap } else { noise.max(gap) };
        }
        let d = vc.as_f64() - vb.as_f64();
        let timed = TIMED.contains(&n);
        let ok = d.is_nan() || d.abs() <= noise;
        if !ok && !timed {
            bad += 1;
        }
        let verdict = if timed {
            "machine time: compare only alternating pinned runs"
        } else if ok {
            "inside"
        } else {
            "OUTSIDE"
        };
        rows.push(format!(
            "| {n} | {} | {} | {:+.3} | {} | {verdict} |",
            fmt_val(vb),
            fmt_val(vc),
            d,
            fmt_f64(noise)
        ));
    }
    Ok((rows.join("\n"), bad))
}

fn t975(df: usize) -> f64 {
    if df <= T975.len() {
        T975[df - 1]
    } else {
        1.96 + 2.4 / df as f64
    }
}

fn fmt_g(x: f64) -> String {
    if (x - x.round()).abs() < 1e-12 && x.abs() < 1e6 {
        format!("{}", x.round() as i64)
    } else {
        format!("{x}")
    }
}

pub fn timing(path: &Path, base: &str, cand: &str, budget: f64) -> Result<(String, String)> {
    let re = Regex::new(r"^(\S+) (\d+) wall ([\d.]+) s user ([\d.]+) s").unwrap();
    let mut runs: HashMap<String, Vec<f64>> = HashMap::new();
    for line in read_lines(path)? {
        if let Some(m) = re.captures(&line) {
            runs.entry(m[1].to_string())
                .or_default()
                .push(m[4].parse::<f64>()?);
        }
    }
    let b = runs.get(base).cloned().unwrap_or_default();
    let c = runs.get(cand).cloned().unwrap_or_default();
    if b.len() < 2 || c.len() < 2 {
        bail!(
            "bot_census: timing needs two or more runs of {base} and of {cand} in {}",
            path.display()
        );
    }
    let mb = b.iter().sum::<f64>() / b.len() as f64;
    let mc = c.iter().sum::<f64>() / c.len() as f64;
    let df = b.len() + c.len() - 2;
    let pooled = (((b.len() - 1) as f64 * sample_variance(&b)
        + (c.len() - 1) as f64 * sample_variance(&c))
        / df as f64)
        .sqrt();
    let diff = 100.0 * (mc / mb - 1.0);
    let bnd = 100.0 * t975(df) * pooled * (1.0 / b.len() as f64 + 1.0 / c.len() as f64).sqrt() / mb;
    let verdict = if diff + bnd <= budget {
        "within budget".to_string()
    } else if diff - bnd > budget {
        "OVER budget".to_string()
    } else {
        let room = budget - diff;
        let rel = 100.0 * pooled / mb;
        let need = if room > 0.0 {
            (2usize..200).find(|&n| t975(2 * n - 2) * rel * (2.0 / n as f64).sqrt() < room)
        } else {
            None
        };
        match need {
            Some(n) => format!("unresolved: about {n} runs a side would resolve it"),
            None => "unresolved: the difference is at or over the budget; run more pairs".into(),
        }
    };
    let lines = [
        format!("{base}: {} runs, user mean {mb:.2} s, sd {:.2} s", b.len(), stdev(&b)),
        format!("{cand}: {} runs, user mean {mc:.2} s, sd {:.2} s", c.len(), stdev(&c)),
        format!(
            "{cand} - {base}: {diff:+.2} %, band +-{bnd:.2} % (t {:.2} x pooled sd x sqrt(1/{} + 1/{})), budget +{} %: {verdict}",
            t975(df),
            b.len(),
            c.len(),
            fmt_g(budget)
        ),
    ];
    Ok((lines.join("\n"), verdict))
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    fn gauss(&mut self) -> f64 {
        let u1 = self.next_f64().max(1e-15);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

pub fn selftest(trials: usize, seed: u64) -> (String, bool) {
    assert!((band(&[0.0, 2.0], 6, 6) - 2.0 * 2.0f64.sqrt() * (1.0f64 / 3.0).sqrt()).abs() < 1e-12);
    assert!(band(&[1.0], 6, 6).is_nan());
    let mut rng = SplitMix64(seed);
    let mut inside = 0usize;
    let mut inside_gap = 0usize;
    let mut inside_old = 0usize;
    let mut caught = 0usize;
    for _ in 0..trials {
        let base: Vec<f64> = (0..6).map(|_| rng.gauss()).collect();
        let other: Vec<f64> = (0..6).map(|_| rng.gauss()).collect();
        let cand: Vec<f64> = (0..6).map(|_| rng.gauss()).collect();
        let moved: Vec<f64> = cand.iter().map(|&x| x + 3.0).collect();
        let mut both = base.clone();
        both.extend_from_slice(&other);
        let b = band(&both, 6, 6);
        let m_base = base.iter().sum::<f64>() / 6.0;
        let m_other = other.iter().sum::<f64>() / 6.0;
        let m_cand = cand.iter().sum::<f64>() / 6.0;
        let m_moved = moved.iter().sum::<f64>() / 6.0;
        let d = (m_cand - m_base).abs();
        let gap = (m_base - m_other).abs();
        if d <= b {
            inside += 1;
        }
        if d <= b.max(gap) {
            inside_gap += 1;
        }
        if d <= 2.0 * stdev(&both) / 12.0f64.sqrt() {
            inside_old += 1;
        }
        if (m_moved - m_base).abs() > b.max(gap) {
            caught += 1;
        }
    }
    let t = trials as f64;
    let (cover, cover_gap, cover_old, power) = (
        inside as f64 / t,
        inside_gap as f64 / t,
        inside_old as f64 / t,
        caught as f64 / t,
    );
    let report = format!(
        "selftest: {trials} simulated re-rolls, 6 seeds against 6: band holds {:.1} %, max(band, block gap) {:.1} %, the old 2 SE band {:.1} %; a move of 3 per-seed sd is caught {:.1} %",
        100.0 * cover,
        100.0 * cover_gap,
        100.0 * cover_old,
        100.0 * power
    );
    let ok =
        (0.90..=0.97).contains(&cover) && cover_gap >= cover && cover_old < 0.75 && power >= 0.9;
    (report, ok)
}

pub fn wilson(w: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (f64::NAN, f64::NAN);
    }
    let z = 1.959964f64;
    let nf = n as f64;
    let p = w as f64 / nf;
    let d = 1.0 + z * z / nf;
    let c = (p + z * z / (2.0 * nf)) / d;
    let h = z * (p * (1.0 - p) / nf + z * z / (4.0 * nf * nf)).sqrt() / d;
    (100.0 * (c - h), 100.0 * (c + h))
}

fn pct1(x: f64) -> String {
    if x.is_nan() {
        "-".to_string()
    } else {
        format!("{x:.1}")
    }
}

pub fn interval(w: usize, n: usize) -> String {
    let (lo, hi) = wilson(w, n);
    format!("{}-{}", pct1(lo), pct1(hi))
}

pub fn parse_seeds(s: Option<&str>) -> Result<Option<HashSet<i64>>> {
    let Some(s) = s else {
        return Ok(None);
    };
    if s.is_empty() {
        return Ok(None);
    }
    let mut out = HashSet::new();
    for part in s.split(',') {
        if let Some((lo, hi)) = part.split_once('-') {
            let a: i64 = lo.parse()?;
            let b: i64 = hi.parse()?;
            for x in a..=b {
                out.insert(x);
            }
        } else {
            out.insert(part.parse()?);
        }
    }
    Ok(Some(out))
}

#[derive(Clone, Debug)]
pub struct DcRound {
    pub map: String,
    pub seed: i64,
    pub tier: String,
    pub side: i64,
    pub won: bool,
    pub finished: bool,
    pub lines: Vec<String>,
}

pub fn load_dc(path: &Path) -> Result<Vec<DcRound>> {
    let pat = Patterns::new();
    let mut rounds = Vec::new();
    let mut pending = Vec::new();
    for line in read_lines(path)? {
        if line.starts_with("d1 ") || line.starts_with("levers ") || line.starts_with("think ") {
            pending.push(line);
        } else if let Some(m) = pat.round.captures(&line) {
            let Some(side_m) = m.get(6) else {
                continue;
            };
            let side: i64 = side_m.as_str().parse()?;
            let winner: Option<i64> = if &m[4] == "-" {
                None
            } else {
                Some(m[4].parse()?)
            };
            rounds.push(DcRound {
                map: m[1].to_string(),
                seed: m[2].parse()?,
                tier: m[3].to_string(),
                side,
                won: winner == Some(side),
                finished: winner.is_some(),
                lines: std::mem::take(&mut pending),
            });
        }
    }
    Ok(rounds)
}

fn rate(rs: &[&DcRound]) -> String {
    let w = rs.iter().filter(|r| r.won).count();
    let n = rs.len();
    format!(
        "{w}/{n} | {} | {}",
        pct1(ratio(w as f64, n as f64, 100.0)),
        interval(w, n)
    )
}

pub fn dc(path: &Path, seeds: Option<&HashSet<i64>>, maps: Option<&[String]>) -> Result<String> {
    let all = load_dc(path)?;
    let rs: Vec<DcRound> = all
        .into_iter()
        .filter(|r| {
            seeds.is_none_or(|s| s.contains(&r.seed))
                && maps.is_none_or(|m| m.is_empty() || m.contains(&r.map))
        })
        .collect();
    if rs.is_empty() {
        bail!("bot_census: no proxy rounds in {}", path.display());
    }
    let mlist: Vec<String> = rs
        .iter()
        .map(|r| r.map.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let unfinished = rs.iter().filter(|r| !r.finished).count();
    let min_seed = rs.iter().map(|r| r.seed).min().unwrap();
    let max_seed = rs.iter().map(|r| r.seed).max().unwrap();

    let mut out = vec![
        format!(
            "rounds {}, unfinished {unfinished}, seeds {min_seed}-{max_seed}, maps {}",
            rs.len(),
            mlist.join(" ")
        ),
        String::new(),
        "| tier | all: wins | % | Wilson 95 % | proxy t0: wins | % | Wilson | proxy t1: wins | % | Wilson |".into(),
        "|---|---:|---:|---|---:|---:|---|---:|---:|---|".into(),
    ];
    let tiers: Vec<&str> = TIERS
        .iter()
        .copied()
        .filter(|&t| rs.iter().any(|r| r.tier == t))
        .collect();
    for &t in &tiers {
        let tr: Vec<&DcRound> = rs.iter().filter(|r| r.tier == t).collect();
        let t0: Vec<&DcRound> = tr.iter().copied().filter(|r| r.side == 0).collect();
        let t1: Vec<&DcRound> = tr.iter().copied().filter(|r| r.side == 1).collect();
        out.push(format!(
            "| {t} | {} | {} | {} |",
            rate(&tr),
            rate(&t0),
            rate(&t1)
        ));
    }
    out.push(String::new());
    out.push("| tier | map | t0 wins | t1 wins | both | % | Wilson 95 % |".into());
    out.push("|---|---|---:|---:|---:|---:|---|".into());
    for &t in &tiers {
        for m in &mlist {
            let mr: Vec<&DcRound> = rs.iter().filter(|r| r.tier == t && &r.map == m).collect();
            let w0 = mr.iter().filter(|r| r.side == 0 && r.won).count();
            let n0 = mr.iter().filter(|r| r.side == 0).count();
            let w1 = mr.iter().filter(|r| r.side == 1 && r.won).count();
            let n1 = mr.iter().filter(|r| r.side == 1).count();
            out.push(format!(
                "| {t} | {m} | {w0}/{n0} | {w1}/{n1} | {}/{} | {} | {} |",
                w0 + w1,
                n0 + n1,
                pct1(ratio((w0 + w1) as f64, (n0 + n1) as f64, 100.0)),
                interval(w0 + w1, n0 + n1)
            ));
        }
    }
    out.push(String::new());
    out.push("| tier | human-target thinks | far % | far % of takes | bot-target thinks | far % | far % of takes |".into());
    out.push("|---|---:|---:|---:|---:|---:|---:|".into());
    let pat = Patterns::new();
    let mut groups: Vec<(String, Acc)> = Vec::new();
    for &t in &tiers {
        let mut facing = Acc::blank();
        let mut allies = Acc::blank();
        for r in rs.iter().filter(|r| r.tier == t) {
            for line in &r.lines {
                let grp = pat
                    .d1
                    .captures(line)
                    .or_else(|| pat.levers.captures(line))
                    .map(|m| m[2].to_string());
                let Some(grp) = grp else {
                    continue;
                };
                if grp.starts_with("proxy ") {
                    continue;
                }
                let target = if grp.ends_with(" vs-human") {
                    &mut facing
                } else {
                    &mut allies
                };
                add_census_lines_with(target, std::slice::from_ref(line), &pat);
            }
        }
        let d = &facing.d1;
        out.push(format!(
            "| {t} | {} | {} | {} | {} | {} | {} |",
            d["human"],
            fmt_f64(ratio(d["human_far"] as f64, d["human"] as f64, 100.0)),
            fmt_f64(ratio(
                d["human_takes_far"] as f64,
                d["human_takes"] as f64,
                100.0
            )),
            d["bot"],
            fmt_f64(ratio(d["bot_far"] as f64, d["bot"] as f64, 100.0)),
            fmt_f64(ratio(
                d["bot_takes_far"] as f64,
                d["bot_takes"] as f64,
                100.0
            ))
        ));
        groups.push((format!("{t} facing"), facing));
        groups.push((format!("{t} allies"), allies));
    }
    out.push(String::new());
    out.push("Levers per foot-minute: `facing` = the bots on the proxy's enemy team (the host row), `allies` = the proxy's own bots (their DTEAM row).".into());
    out.push(String::new());
    out.extend(lever_table(&groups));

    let mut th: Vec<[f64; 10]> = Vec::new();
    for r in &rs {
        for line in &r.lines {
            if let Some(m) = pat.think.captures(line) {
                let mut row = [0.0f64; 10];
                for (i, slot) in row.iter_mut().enumerate() {
                    *slot = m[i + 2].parse::<f64>().unwrap_or(0.0);
                }
                th.push(row);
            }
        }
    }
    if !th.is_empty() {
        out.push(String::new());
        out.push(format!(
            "think (machine time, median over {} rounds): per call p50 {} p99 {} us; per think tick p50 {} p99 {} us; proxy per call p50 {} p99 {} us",
            th.len(),
            fmt_f64(median(th.iter().map(|t| t[1]).collect())),
            fmt_f64(median(th.iter().map(|t| t[2]).collect())),
            fmt_f64(median(th.iter().map(|t| t[5]).collect())),
            fmt_f64(median(th.iter().map(|t| t[6]).collect())),
            fmt_f64(median(th.iter().map(|t| t[8]).collect())),
            fmt_f64(median(th.iter().map(|t| t[9]).collect())),
        ));
    }
    Ok(out.join("\n"))
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!(
            "usage: cargo xtask fidelity bot-census <census|compare|dc|timing|selftest> [args]"
        );
        return Ok(0);
    }
    let sub = args.remove(0);
    match sub.as_str() {
        "census" => {
            let mut ticks = 60000i64;
            let mut pos: Vec<String> = Vec::new();
            let mut i = 0;
            while i < args.len() {
                if args[i] == "--ticks" {
                    if i + 1 >= args.len() {
                        return util::usage("--ticks needs a value");
                    }
                    ticks = args[i + 1].parse()?;
                    i += 2;
                } else if let Some(v) = args[i].strip_prefix("--ticks=") {
                    ticks = v.parse()?;
                    i += 1;
                } else if args[i].starts_with("--") {
                    return util::usage(format!("unrecognized argument: {}", args[i]));
                } else {
                    pos.push(args[i].clone());
                    i += 1;
                }
            }
            if pos.is_empty() || pos.len() > 2 {
                return util::usage("census requires A [B]");
            }
            println!(
                "{}",
                census(Path::new(&pos[0]), pos.get(1).map(Path::new), ticks)?
            );
            Ok(0)
        }
        "compare" => {
            let mut a = util::Args::new(args);
            let noise = a.value("--noise")?;
            let ticks = a.int("--ticks")?.unwrap_or(60000);
            let pos = a.positional(2, "BASE CAND")?;
            let (text, bad) = compare(
                Path::new(&pos[0]),
                Path::new(&pos[1]),
                noise.as_deref().map(Path::new),
                ticks,
            )?;
            println!("{text}");
            Ok(if bad > 0 { 3 } else { 0 })
        }
        "timing" => {
            let mut a = util::Args::new(args);
            let base = a.value("--base")?.unwrap_or_else(|| "main".into());
            let cand = a.value("--cand")?.unwrap_or_else(|| "branch".into());
            let budget = match a.value("--budget")? {
                Some(v) => v
                    .parse::<f64>()
                    .map_err(|_| util::UsageError(format!("--budget: invalid float: '{v}'")))?,
                None => 5.0,
            };
            let pos = a.positional(1, "FILE")?;
            let (text, verdict) = timing(Path::new(&pos[0]), &base, &cand, budget)?;
            println!("{text}");
            Ok(if verdict.starts_with("OVER") { 3 } else { 0 })
        }
        "selftest" => {
            let (text, ok) = selftest(4000, 1);
            println!("{text}");
            println!("selftest {}", if ok { "PASS" } else { "FAIL" });
            Ok(if ok { 0 } else { 1 })
        }
        "dc" => {
            let mut err_path: Option<String> = None;
            let mut seeds_arg: Option<String> = None;
            let mut maps_arg: Vec<String> = Vec::new();
            let mut i = 0;
            while i < args.len() {
                if args[i] == "--seeds" {
                    if i + 1 >= args.len() {
                        return util::usage("--seeds needs a value");
                    }
                    seeds_arg = Some(args[i + 1].clone());
                    i += 2;
                } else if let Some(v) = args[i].strip_prefix("--seeds=") {
                    seeds_arg = Some(v.to_string());
                    i += 1;
                } else if args[i] == "--maps" {
                    i += 1;
                    while i < args.len() && !args[i].starts_with('-') {
                        maps_arg.push(args[i].clone());
                        i += 1;
                    }
                } else if args[i].starts_with("--") {
                    return util::usage(format!("unrecognized argument: {}", args[i]));
                } else if err_path.is_none() {
                    err_path = Some(args[i].clone());
                    i += 1;
                } else {
                    return util::usage(format!("unexpected positional argument: {}", args[i]));
                }
            }
            let Some(err_path) = err_path else {
                return util::usage("dc requires ERR");
            };
            let seeds = parse_seeds(seeds_arg.as_deref())?;
            let maps = if maps_arg.is_empty() {
                None
            } else {
                Some(maps_arg.as_slice())
            };
            println!("{}", dc(Path::new(&err_path), seeds.as_ref(), maps)?);
            Ok(0)
        }
        _ => util::usage(format!("unknown bot-census subcommand: {sub}")),
    }
}
