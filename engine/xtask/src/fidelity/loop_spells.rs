//! RLOOP spell census over the sweep's 4 Hz bot sample CSVs.
//!
//! A spell is one life (unit, gen) on foot inside a 2 m box (x and z extent)
//! for at least --min seconds. A LOOP spell has recover + travel >= 80% of its
//! samples and at least one recover sample.

use crate::util;
use anyhow::{bail, Context, Result};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const BOX: f64 = 2.0;

#[derive(Clone, Debug)]
pub struct Spell {
    pub dur: f64,
    pub seed: i64,
    pub unit: i64,
    pub gen: i64,
    pub start_t: f64,
    pub cx: f64,
    pub y: f64,
    pub cz: f64,
    pub recover_eps: usize,
    pub top_beh: Vec<(String, usize)>,
    pub how: &'static str,
    pub is_loop: bool,
}

impl Spell {
    fn cmp_key(&self, other: &Self) -> std::cmp::Ordering {
        self.dur
            .total_cmp(&other.dur)
            .then_with(|| self.seed.cmp(&other.seed))
            .then_with(|| self.unit.cmp(&other.unit))
            .then_with(|| self.gen.cmp(&other.gen))
            .then_with(|| self.start_t.total_cmp(&other.start_t))
            .then_with(|| self.cx.total_cmp(&other.cx))
            .then_with(|| self.y.total_cmp(&other.y))
            .then_with(|| self.cz.total_cmp(&other.cz))
            .then_with(|| self.recover_eps.cmp(&other.recover_eps))
            .then_with(|| self.how.cmp(other.how))
            .then_with(|| self.is_loop.cmp(&other.is_loop))
    }
}

/// Parse one bot sample CSV filename into (map, seed).
pub fn parse_sample_name(path: &Path) -> Option<(String, i64)> {
    let name = path.file_name()?.to_str()?;
    let re = Regex::new(r"^(.*)_s(\d+)\.csv$").ok()?;
    let caps = re.captures(name)?;
    let map = caps.get(1)?.as_str().to_string();
    let seed = caps.get(2)?.as_str().parse::<i64>().ok()?;
    Some((map, seed))
}

/// Return RLOOP spells for one bot sample CSV.
pub fn measure_file(path: &Path, minimum: f64, all_spells: bool) -> Result<Vec<Spell>> {
    let Some((_, seed)) = parse_sample_name(path) else {
        bail!("not a bot sample filename: {}", path.display());
    };
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut lines = text.lines();
    let Some(header_line) = lines.next() else {
        return Ok(Vec::new());
    };
    let headers: Vec<&str> = header_line.split(',').map(|s| s.trim()).collect();
    let col = |name: &str| -> Result<usize> {
        headers
            .iter()
            .position(|&h| h == name)
            .with_context(|| format!("missing column {name} in {}", path.display()))
    };
    let i_t = col("t")?;
    let i_unit = col("unit")?;
    let i_gen = col("gen")?;
    let i_x = col("x")?;
    let i_y = col("y")?;
    let i_z = col("z")?;
    let i_beh = col("beh")?;
    let i_veh = col("veh")?;
    let i_human = col("human")?;

    // Preserve first-seen life key order like Python dict.
    type SampleRow = (f64, f64, f64, String, f64);
    let mut life_order: Vec<(i64, i64)> = Vec::new();
    let mut lives: HashMap<(i64, i64), Vec<SampleRow>> = HashMap::new();
    for raw in lines {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split(',').collect();
        if f.len() <= i_human.max(i_veh).max(i_beh).max(i_z) {
            continue;
        }
        if f[i_veh] != "-1" || f[i_human] != "0" {
            continue;
        }
        let u: i64 = f[i_unit].parse()?;
        let g: i64 = f[i_gen].parse()?;
        let t: f64 = f[i_t].parse()?;
        let x: f64 = f[i_x].parse()?;
        let y: f64 = f[i_y].parse()?;
        let z: f64 = f[i_z].parse()?;
        let beh = f[i_beh].to_string();
        let entry = lives.entry((u, g)).or_insert_with(|| {
            life_order.push((u, g));
            Vec::new()
        });
        entry.push((t, x, z, beh, y));
    }

    let mut spells = Vec::new();
    for (u, g) in life_order {
        let s = &lives[&(u, g)];
        let n = s.len();
        let mut i = 0;
        while i < n {
            let mut lox = s[i].1;
            let mut hix = s[i].1;
            let mut loz = s[i].2;
            let mut hiz = s[i].2;
            let mut j = i;
            while j + 1 < n && s[j + 1].0 - s[j].0 < 1.0 {
                let (x, z) = (s[j + 1].1, s[j + 1].2);
                let (a, b, c, e) = (lox.min(x), hix.max(x), loz.min(z), hiz.max(z));
                if b - a > BOX || e - c > BOX {
                    break;
                }
                lox = a;
                hix = b;
                loz = c;
                hiz = e;
                j += 1;
            }
            let dur = s[j].0 - s[i].0;
            if dur < minimum {
                i += 1;
                continue;
            }
            // Count behaviours preserving first-seen insertion order for Counter.most_common(3).
            let mut beh_order: Vec<String> = Vec::new();
            let mut cnt: HashMap<String, usize> = HashMap::new();
            let mut ep = 0usize;
            for k in i..=j {
                let b = &s[k].3;
                if b == "recover" && (k == i || s[k - 1].3 != "recover") {
                    ep += 1;
                }
                if !cnt.contains_key(b) {
                    beh_order.push(b.clone());
                }
                *cnt.entry(b.clone()).or_insert(0) += 1;
            }
            let len = (j - i + 1) as f64;
            let rec = *cnt.get("recover").unwrap_or(&0);
            let trv = *cnt.get("travel").unwrap_or(&0);
            let rt = (rec + trv) as f64 / len;
            let is_loop = rt >= 0.8 && rec > 0;
            let how = if j + 1 < n && s[j + 1].0 - s[j].0 < 1.0 {
                "free"
            } else {
                "end"
            };
            if is_loop || all_spells {
                let mut pairs: Vec<(String, usize, usize)> = beh_order
                    .into_iter()
                    .enumerate()
                    .map(|(ord, k)| {
                        let c = cnt[&k];
                        (k, c, ord)
                    })
                    .collect();
                pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
                let top_beh = pairs.into_iter().take(3).map(|(k, c, _)| (k, c)).collect();
                spells.push(Spell {
                    dur,
                    seed,
                    unit: u,
                    gen: g,
                    start_t: s[i].0,
                    cx: (lox + hix) / 2.0,
                    y: s[i].4,
                    cz: (loz + hiz) / 2.0,
                    recover_eps: ep,
                    top_beh,
                    how,
                    is_loop,
                });
            }
            i = j + 1;
        }
    }
    Ok(spells)
}

fn collect_csvs(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return Ok(files);
    };
    let re = Regex::new(r"^.*_s[0-9].*\.csv$")?;
    for entry in rd {
        let entry = entry?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.ends_with(".ev.csv") || !re.is_match(name) {
            continue;
        }
        files.push(path);
    }
    files.sort();
    Ok(files)
}

fn fmt_int_map(map: &BTreeMap<usize, usize>) -> String {
    let items: Vec<String> = map.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    format!("{{{}}}", items.join(", "))
}

fn fmt_beh_dict(top: &[(String, usize)]) -> String {
    let items: Vec<String> = top.iter().map(|(k, v)| format!("'{k}': {v}")).collect();
    format!("{{{}}}", items.join(", "))
}

pub fn format_report(dir: &Path, minimum: f64, all_spells: bool, rows: bool) -> Result<String> {
    let files = collect_csvs(dir)?;
    let mut per: BTreeMap<String, Vec<Spell>> = BTreeMap::new();
    for f in &files {
        let Some((map, _)) = parse_sample_name(f) else {
            bail!("not a bot sample filename: {}", f.display());
        };
        let spells = measure_file(f, minimum, all_spells)?;
        if !spells.is_empty() {
            per.entry(map).or_default().extend(spells);
        }
    }
    let mut free_n: BTreeMap<usize, usize> = BTreeMap::new();
    let mut end_n: BTreeMap<usize, usize> = BTreeMap::new();
    for spells in per.values() {
        for sp in spells {
            if sp.is_loop {
                let target = if sp.how == "free" {
                    &mut free_n
                } else {
                    &mut end_n
                };
                *target.entry(sp.recover_eps).or_insert(0) += 1;
            }
        }
    }
    let mut out = String::new();
    out.push_str("| map | spells | seconds | longest s | over 30 s | free / end | worst spot |\n");
    out.push_str("|---|---|---|---|---|---|---|\n");
    let mut tot = 0usize;
    let mut long30 = 0usize;
    let mut tot_sec = 0.0f64;
    for (m, v) in &per {
        let w = v.iter().max_by(|a, b| a.cmp_key(b)).unwrap();
        let sum_dur: f64 = v.iter().map(|x| x.dur).sum();
        let over30 = v.iter().filter(|x| x.dur > 30.0).count();
        let free_c = v.iter().filter(|x| x.how == "free").count();
        let end_c = v.iter().filter(|x| x.how == "end").count();
        tot += v.len();
        long30 += over30;
        tot_sec += sum_dur;
        out.push_str(&format!(
            "| {m} | {} | {:.0} | {:.0} | {over30} | {free_c} / {end_c} | s{} u{} ({:.0},{:.0},{:.0}) |\n",
            v.len(),
            sum_dur,
            w.dur,
            w.seed,
            w.unit,
            w.cx,
            w.y,
            w.cz
        ));
    }
    out.push_str(&format!(
        "total spells {tot}, over 30 s {long30}, seconds {:.0}, files {}\n",
        tot_sec,
        files.len()
    ));
    out.push_str(&format!(
        "recover episodes in a loop spell that got FREE : {}\n",
        fmt_int_map(&free_n)
    ));
    out.push_str(&format!(
        "recover episodes in a loop spell that ENDED    : {}\n",
        fmt_int_map(&end_n)
    ));
    if rows {
        for (m, v) in &per {
            let mut sorted = v.clone();
            sorted.sort_by(|a, b| b.cmp_key(a));
            for x in sorted {
                out.push_str(&format!(
                    "{m} s{} u{} g{} t={:.1} len={:.0} at ({:.1},{:.1},{:.1}) rec_eps={} {} loop={} beh={}\n",
                    x.seed,
                    x.unit,
                    x.gen,
                    x.start_t,
                    x.dur,
                    x.cx,
                    x.y,
                    x.cz,
                    x.recover_eps,
                    x.how,
                    usize::from(x.is_loop),
                    fmt_beh_dict(&x.top_beh)
                ));
            }
        }
    }
    Ok(out)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = util::Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!(
            "usage: cargo xtask fidelity loop-spells <directory> [--min 20.0] [--all] [--rows]"
        );
        return Ok(0);
    }
    let minimum = match a.value("--min")? {
        Some(v) => v
            .parse::<f64>()
            .map_err(|_| util::UsageError(format!("--min: invalid float value: '{v}'")))?,
        None => 20.0,
    };
    let all_spells = a.flag("--all");
    let rows = a.flag("--rows");
    let pos = a.positional(1, "DIRECTORY")?;
    let report = format_report(Path::new(&pos[0]), minimum, all_spells, rows)?;
    print!("{report}");
    Ok(0)
}
