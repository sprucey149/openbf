//! Bot-quality numbers (card BOTM): one measure for the port and the PS2.

use crate::util;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const GRID: f64 = 0.25;
pub(super) const WIN: usize = 40;
const MIN_STEP: f64 = 0.05;
pub(super) const STAY_NET: f64 = 4.0;
pub(super) const PIN_REV: usize = 6;
pub(super) const PIN_PATH: f64 = 15.0;
const CELL: f64 = 10.0;
const IDLE_S: f64 = 20.0;
const IDLE_R: f64 = 2.0;
const STANDS: &[&str] = &["capture", "guard", "ride", "overwatch"];
const MAX_GAP: f64 = 0.8;

#[derive(Clone, Debug)]
pub struct Sample {
    pub t: f64,
    pub p: [f64; 3],
    pub team: i64,
    pub seated: bool,
    pub fight: Option<bool>,
    pub post: Option<i64>,
    pub steer: String,
    pub slide: i64,
    pub beh: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub t: f64,
    pub kind: String,
    pub a_team: i64,
    pub b_team: i64,
    pub x: f64,
    pub z: f64,
    pub a_speed: f64,
}

#[derive(Clone, Debug, Default)]
pub struct HeatData {
    pub time: HashMap<(i64, i64), usize>,
    pub deaths: HashMap<(i64, i64), usize>,
}

/// Measures dictionary matching Python's dict[str, float] (with ordered insertion).
pub type Measures = Vec<(String, f64)>;

pub(super) fn m_get(m: &Measures, k: &str) -> Option<f64> {
    m.iter().find(|(key, _)| key == k).map(|(_, v)| *v)
}

fn m_set(m: &mut Measures, k: &str, v: f64) {
    if let Some((_, slot)) = m.iter_mut().find(|(key, _)| key == k) {
        *slot = v;
    } else {
        m.push((k.to_string(), v));
    }
}

fn dist3(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

type CsvTable = (HashMap<String, usize>, Vec<Vec<String>>);

fn read_csv_rows(path: &Path) -> Result<CsvTable> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut lines = util::split_lines_all(&text).into_iter();
    let Some(hdr) = lines.next() else {
        return Ok((HashMap::new(), Vec::new()));
    };
    let cols: HashMap<String, usize> = hdr
        .split(',')
        .enumerate()
        .map(|(i, s)| (s.trim().to_string(), i))
        .collect();
    let mut rows = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        rows.push(line.split(',').map(|s| s.to_string()).collect());
    }
    Ok((cols, rows))
}

fn col_str<'a>(cols: &HashMap<String, usize>, row: &'a [String], name: &str) -> &'a str {
    cols.get(name)
        .and_then(|&i| row.get(i))
        .map(|s| s.as_str())
        .unwrap_or("")
}

pub fn load_port(path: &Path) -> Result<Vec<Vec<Sample>>> {
    let (cols, rows) = read_csv_rows(path)?;
    let mut order: Vec<(i64, i64)> = Vec::new();
    let mut lives: HashMap<(i64, i64), Vec<Sample>> = HashMap::new();
    let has_beh = cols.contains_key("beh");
    for r in &rows {
        if col_str(&cols, r, "human") == "1" {
            continue;
        }
        let key = (
            col_str(&cols, r, "unit").parse::<i64>()?,
            col_str(&cols, r, "gen").parse::<i64>()?,
        );
        let goal_cp = col_str(&cols, r, "goal_cp");
        let post_s = if !goal_cp.is_empty() {
            goal_cp
        } else {
            col_str(&cols, r, "cp")
        };
        let steer = col_str(&cols, r, "steer")
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        let beh = if has_beh {
            Some(col_str(&cols, r, "beh").to_string())
        } else {
            None
        };
        let sample = Sample {
            t: col_str(&cols, r, "t").parse()?,
            p: [
                col_str(&cols, r, "x").parse()?,
                col_str(&cols, r, "y").parse()?,
                col_str(&cols, r, "z").parse()?,
            ],
            team: col_str(&cols, r, "team").parse()?,
            seated: col_str(&cols, r, "veh") != "-1",
            fight: Some(col_str(&cols, r, "target") != "-1"),
            post: Some(post_s.parse()?),
            steer,
            slide: col_str(&cols, r, "slide").parse()?,
            beh,
        };
        lives
            .entry(key)
            .or_insert_with(|| {
                order.push(key);
                Vec::new()
            })
            .push(sample);
    }
    Ok(order
        .into_iter()
        .map(|k| lives.remove(&k).unwrap())
        .collect())
}

pub fn load_ps2_bf2(path: &Path) -> Result<Vec<Vec<Sample>>> {
    let (cols, rows) = read_csv_rows(path)?;
    let mut order: Vec<i64> = Vec::new();
    let mut by: HashMap<i64, Vec<&Vec<String>>> = HashMap::new();
    for r in &rows {
        if col_str(&cols, r, "ai") != "1" {
            continue;
        }
        let k: i64 = col_str(&cols, r, "k").parse()?;
        by.entry(k)
            .or_insert_with(|| {
                order.push(k);
                Vec::new()
            })
            .push(r);
    }
    let mut lives = Vec::new();
    for k in order {
        let mut cur: Vec<Sample> = Vec::new();
        let mut last_t: Option<f64> = None;
        let mut ordered = false;
        for r in &by[&k] {
            let ent = col_str(&cols, r, "ent");
            let hp_s = col_str(&cols, r, "hp");
            let hp = if hp_s.is_empty() {
                0.0
            } else {
                hp_s.parse::<f64>().unwrap_or(0.0)
            };
            let alive = ent != "0" && !ent.is_empty() && hp > 0.0;
            if cur.is_empty() {
                ordered = false;
            }
            let otype = col_str(&cols, r, "otype");
            let queued = col_str(&cols, r, "queued");
            ordered |=
                otype == "8" || (!matches!(otype, "" | "0" | "1") && !matches!(queued, "" | "0"));
            let p = [
                col_str(&cols, r, "x").parse()?,
                col_str(&cols, r, "y").parse()?,
                col_str(&cols, r, "z").parse()?,
            ];
            let t: f64 = col_str(&cols, r, "t").parse()?;
            if let Some(lt) = last_t {
                if t <= lt {
                    continue;
                }
            }
            if alive
                && !cur.is_empty()
                && dist3(p, cur.last().unwrap().p) > 15.0
                && !cur.last().unwrap().seated
                && col_str(&cols, r, "veh") == "0"
            {
                lives.push(std::mem::take(&mut cur));
                ordered = false;
            }
            if alive {
                let targ = col_str(&cols, r, "target");
                let post = if ordered && !matches!(targ, "" | "-1") {
                    targ.parse::<i64>().unwrap_or(-1)
                } else {
                    -1
                };
                let s = Sample {
                    t,
                    p,
                    team: col_str(&cols, r, "team").parse::<i64>()? - 1,
                    seated: col_str(&cols, r, "veh") == "1",
                    fight: Some(otype == "2"),
                    post: Some(post),
                    steer: String::new(),
                    slide: 0,
                    beh: None,
                };
                last_t = Some(t);
                cur.push(s);
            } else if !cur.is_empty() {
                lives.push(std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            lives.push(cur);
        }
    }
    Ok(lives)
}

pub fn load_ps2_bf1(path: &Path) -> Result<Vec<Vec<Sample>>> {
    let (cols, rows) = read_csv_rows(path)?;
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Vec<&Vec<String>>> = HashMap::new();
    for r in &rows {
        let team = col_str(&cols, r, "team");
        if col_str(&cols, r, "is_player") == "1" || !matches!(team, "1" | "2") {
            continue;
        }
        let comp = col_str(&cols, r, "comp").to_string();
        by.entry(comp.clone())
            .or_insert_with(|| {
                order.push(comp);
                Vec::new()
            })
            .push(r);
    }
    let mut lives = Vec::new();
    for comp in order {
        let mut cur: Vec<Sample> = Vec::new();
        for r in &by[&comp] {
            let t: f64 = col_str(&cols, r, "t").parse()?;
            if cur.last().is_some_and(|last| t <= last.t) {
                continue;
            }
            let p = [
                col_str(&cols, r, "x").parse()?,
                col_str(&cols, r, "y").parse()?,
                col_str(&cols, r, "z").parse()?,
            ];
            let alive = col_str(&cols, r, "health").parse::<f64>()? > 0.0;
            let seated = col_str(&cols, r, "mounted") == "1";
            if alive
                && !cur.is_empty()
                && dist3(p, cur.last().unwrap().p) > 15.0
                && !seated
                && !cur.last().unwrap().seated
            {
                lives.push(std::mem::take(&mut cur));
            }
            if alive {
                cur.push(Sample {
                    t,
                    p,
                    team: col_str(&cols, r, "team").parse::<i64>()? - 1,
                    seated,
                    fight: None,
                    post: None,
                    steer: String::new(),
                    slide: 0,
                    beh: None,
                });
            } else if !cur.is_empty() {
                lives.push(std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            lives.push(cur);
        }
    }
    Ok(lives)
}

pub fn load_events(path: Option<&Path>) -> Result<Vec<Event>> {
    let mut ev = Vec::new();
    let Some(p) = path else {
        return Ok(ev);
    };
    if !p.exists() {
        return Ok(ev);
    }
    let (cols, rows) = read_csv_rows(p)?;
    for r in &rows {
        ev.push(Event {
            t: col_str(&cols, r, "t").parse()?,
            kind: col_str(&cols, r, "kind").to_string(),
            a_team: col_str(&cols, r, "a_team").parse()?,
            b_team: col_str(&cols, r, "b_team").parse()?,
            x: col_str(&cols, r, "x").parse()?,
            z: col_str(&cols, r, "z").parse()?,
            a_speed: col_str(&cols, r, "a_speed").parse()?,
        });
    }
    Ok(ev)
}

pub fn resample(life: &[Sample], t_from: f64, t_to: f64) -> Vec<Vec<(i64, Sample)>> {
    let mut runs = Vec::new();
    let mut cur = Vec::new();
    if life.is_empty() {
        return runs;
    }
    let mut j = 0usize;
    let mut gi = ((life[0].t.max(t_from) / GRID) - 1e-9).ceil() as i64;
    let end = life[life.len() - 1].t.min(t_to);
    while (gi as f64) * GRID <= end + 1e-9 {
        let t = (gi as f64) * GRID;
        while j + 1 < life.len() && life[j + 1].t < t - 1e-9 {
            j += 1;
        }
        let a = &life[j];
        let b = if j + 1 < life.len() { &life[j + 1] } else { a };
        if a.t > t + 1e-9 {
            gi += 1;
            continue;
        }
        if b.t - a.t > MAX_GAP {
            if !cur.is_empty() {
                runs.push(std::mem::take(&mut cur));
            }
            gi += 1;
            continue;
        }
        let f = if b.t <= a.t {
            0.0
        } else {
            ((t - a.t) / (b.t - a.t)).clamp(0.0, 1.0)
        };
        let mut s = if (b.t - t).abs() <= 1e-9 {
            b.clone()
        } else {
            a.clone()
        };
        s.p = [
            a.p[0] + (b.p[0] - a.p[0]) * f,
            a.p[1] + (b.p[1] - a.p[1]) * f,
            a.p[2] + (b.p[2] - a.p[2]) * f,
        ];
        cur.push((gi, s));
        gi += 1;
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    runs
}

pub fn window_stats(pts: &[(f64, f64)]) -> (f64, f64, usize) {
    let mut path = 0.0;
    let mut rev = 0usize;
    let mut prev: Option<(f64, f64)> = None;
    for pair in pts.windows(2) {
        let (dx, dz) = (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1);
        let d = dx.hypot(dz);
        path += d;
        if d <= MIN_STEP {
            continue;
        }
        if let Some((px, pz)) = prev {
            if dx * px + dz * pz < 0.0 {
                rev += 1;
            }
        }
        prev = Some((dx, dz));
    }
    let last = pts[pts.len() - 1];
    let first = pts[0];
    (path, (last.0 - first.0).hypot(last.1 - first.1), rev)
}

fn pct(a: usize, b: usize) -> f64 {
    if b > 0 {
        100.0 * a as f64 / b as f64
    } else {
        f64::NAN
    }
}

fn quant(vals: &[usize], q: f64) -> f64 {
    if vals.is_empty() {
        return f64::NAN;
    }
    let mut v = vals.to_vec();
    v.sort_unstable();
    let idx = ((q * v.len() as f64) as usize).min(v.len() - 1);
    v[idx] as f64
}

fn top_k_sum(counts: &HashMap<(i64, i64), usize>, k: usize) -> usize {
    let mut vals: Vec<usize> = counts.values().copied().collect();
    vals.sort_unstable_by(|a, b| b.cmp(a));
    vals.into_iter().take(k).sum()
}

pub fn measure(
    lives: &[Vec<Sample>],
    events: Option<&[Event]>,
    t_from: f64,
    t_to: f64,
    heat: Option<&mut HeatData>,
) -> Measures {
    let mut m = Measures::new();
    let mut runs: Vec<(usize, Vec<(i64, Sample)>)> = Vec::new();
    let mut ends: Vec<&Sample> = Vec::new();
    for (li, life) in lives.iter().enumerate() {
        for r in resample(life, t_from, t_to) {
            runs.push((li, r));
        }
        if let Some(last) = life.last() {
            if last.t >= t_from && last.t < t_to {
                ends.push(last);
            }
        }
    }
    if runs.is_empty() {
        return m;
    }
    let g0 = runs.iter().map(|(_, r)| r[0].0).min().unwrap();
    let g1 = runs.iter().map(|(_, r)| r[r.len() - 1].0).max().unwrap();
    let span = (g1 - g0) as f64 * GRID;
    let deaths: Vec<&Sample> = ends
        .into_iter()
        .filter(|e| e.t < (g1 as f64) * GRID - 1.0)
        .collect();
    m_set(&mut m, "span_s", span);
    m_set(&mut m, "lives", lives.len() as f64);
    m_set(
        &mut m,
        "deaths_per_min",
        if span != 0.0 {
            deaths.len() as f64 / (span / 60.0)
        } else {
            f64::NAN
        },
    );

    let mut by_g: HashMap<i64, Vec<&Sample>> = HashMap::new();
    let mut n_all = 0usize;
    let mut n_seat = 0usize;
    for (_, r) in &runs {
        for (gi, s) in r {
            n_all += 1;
            if s.seated {
                n_seat += 1;
            }
            by_g.entry(*gi).or_default().push(s);
        }
    }
    let unit_s = n_all as f64 * GRID;
    m_set(&mut m, "unit_s", unit_s);
    m_set(&mut m, "seated_pct", pct(n_seat, n_all));

    let mut near15 = 0usize;
    let mut near3 = 0usize;
    let mut c20 = 0usize;
    let mut c60 = 0usize;
    let mut foot = 0usize;
    let mut cells: HashMap<(i64, i64), usize> = HashMap::new();

    for units in by_g.values() {
        for (ia, a) in units.iter().enumerate() {
            if a.seated {
                continue;
            }
            foot += 1;
            let cell = (
                (a.p[0] / CELL).floor() as i64,
                (a.p[2] / CELL).floor() as i64,
            );
            *cells.entry(cell).or_insert(0) += 1;
            let mut dm = 1e9f64;
            let mut de = 1e9f64;
            for (ib, b) in units.iter().enumerate() {
                if ia == ib {
                    continue;
                }
                let d = (a.p[0] - b.p[0]).hypot(a.p[2] - b.p[2]);
                if b.team == a.team {
                    if !b.seated && (a.p[1] - b.p[1]).abs() < 2.0 {
                        dm = dm.min(d);
                    }
                } else {
                    de = de.min(dist3(a.p, b.p));
                }
            }
            if dm < 1.5 {
                near15 += 1;
            }
            if dm < 3.0 {
                near3 += 1;
            }
            if de < 20.0 {
                c20 += 1;
            }
            if de < 60.0 {
                c60 += 1;
            }
        }
    }
    m_set(&mut m, "mate_1p5_pct", pct(near15, foot));
    m_set(&mut m, "mate_3_pct", pct(near3, foot));
    m_set(&mut m, "contact20_pct", pct(c20, foot));
    m_set(&mut m, "contact60_pct", pct(c60, foot));

    let tot: usize = cells.values().sum();
    let mut ranked: Vec<usize> = cells.values().copied().collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    let mut acc = 0usize;
    let mut half = 0usize;
    for &n in &ranked {
        acc += n;
        half += 1;
        if acc * 2 >= tot {
            break;
        }
    }
    m_set(&mut m, "cells_used", ranked.len() as f64);
    m_set(&mut m, "cells_half_time", half as f64);
    m_set(
        &mut m,
        "top3_time_pct",
        pct(ranked.iter().take(3).sum(), tot),
    );

    let mut dcell: HashMap<(i64, i64), usize> = HashMap::new();
    for e in &deaths {
        let c = (
            (e.p[0] / CELL).floor() as i64,
            (e.p[2] / CELL).floor() as i64,
        );
        *dcell.entry(c).or_insert(0) += 1;
    }
    m_set(
        &mut m,
        "top3_death_pct",
        pct(top_k_sum(&dcell, 3), deaths.len()),
    );
    if let Some(h) = heat {
        h.time = cells;
        h.deaths = dcell;
    }

    let mut wins: Vec<(f64, f64, usize, usize)> = Vec::new();
    let mut still = 0usize;
    let mut walk = 0usize;
    let mut run_c = 0usize;
    let mut idle = 0usize;
    let mut idle_nofight = 0usize;
    let mut stand = 0usize;
    let mut has_fight = false;
    let mut has_beh = false;
    let mut retarget = 0usize;
    let mut foot_s = 0.0f64;
    let mut flips = 0usize;
    let mut steer: HashMap<String, usize> = HashMap::new();
    let need = (IDLE_S / GRID) as usize;

    for (_, r) in &runs {
        let mut segs: Vec<Vec<&Sample>> = Vec::new();
        let mut seg: Vec<&Sample> = Vec::new();
        for (_, s) in r {
            if s.seated {
                if !seg.is_empty() {
                    segs.push(std::mem::take(&mut seg));
                }
            } else {
                seg.push(s);
            }
        }
        if !seg.is_empty() {
            segs.push(seg);
        }
        let mut last_post: Option<i64> = None;
        for (_, s) in r {
            if s.post.is_none() || s.seated {
                continue;
            }
            let p = s.post.unwrap();
            if p >= 0 {
                if let Some(lp) = last_post {
                    if p != lp {
                        retarget += 1;
                    }
                }
                last_post = Some(p);
            }
        }
        for seg in segs {
            foot_s += seg.len() as f64 * GRID;
            let xz: Vec<(f64, f64)> = seg.iter().map(|s| (s.p[0], s.p[2])).collect();
            for pair in xz.windows(2) {
                let v = (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1) / GRID;
                if v < 0.5 {
                    still += 1;
                } else if v < 3.5 {
                    walk += 1;
                } else {
                    run_c += 1;
                }
            }
            for s in &seg {
                if !s.steer.is_empty() {
                    *steer.entry(s.steer.clone()).or_insert(0) += 1;
                }
            }
            if seg.len() >= WIN {
                let mut i = 0;
                while i + WIN <= seg.len() {
                    let w = &seg[i..i + WIN];
                    let (path, net, rev) = window_stats(&xz[i..i + WIN]);
                    let sides: Vec<i64> = w.iter().map(|s| s.slide).filter(|&v| v != 0).collect();
                    let fl = sides.windows(2).filter(|p| p[0] != p[1]).count();
                    flips += fl;
                    wins.push((path, net, rev, fl));
                    i += WIN;
                }
            }
            if seg[0].beh.is_some() {
                has_beh = true;
                let mut n0 = 0usize;
                let mut at: Option<(f64, f64)> = None;
                for (k, s) in seg.iter().enumerate() {
                    let ok = !s.fight.unwrap_or(false)
                        && !STANDS.contains(&s.beh.as_deref().unwrap_or(""));
                    if ok && at.is_some_and(|a| (xz[k].0 - a.0).hypot(xz[k].1 - a.1) < IDLE_R) {
                        n0 += 1;
                        if n0 == need {
                            stand += n0;
                        } else if n0 > need {
                            stand += 1;
                        }
                    } else if ok {
                        n0 = 1;
                        at = Some(xz[k]);
                    } else {
                        n0 = 0;
                        at = None;
                    }
                }
            }
            let mut i = 0;
            while i < seg.len() {
                let mut j = i + 1;
                while j < seg.len() && (xz[j].0 - xz[i].0).hypot(xz[j].1 - xz[i].1) <= IDLE_R {
                    j += 1;
                }
                if j - i >= need {
                    idle += j - i;
                    if seg[i].fight.is_some() {
                        has_fight = true;
                        if !seg[i..j].iter().any(|s| s.fight.unwrap_or(false)) {
                            idle_nofight += j - i;
                        }
                    }
                    i = j;
                } else {
                    i += 1;
                }
            }
        }
    }

    let steps = still + walk + run_c;
    m_set(&mut m, "still_pct", pct(still, steps));
    m_set(&mut m, "walk_pct", pct(walk, steps));
    m_set(&mut m, "run_pct", pct(run_c, steps));
    m_set(&mut m, "windows", wins.len() as f64);

    if !wins.is_empty() {
        let revs: Vec<usize> = wins.iter().map(|w| w.2).collect();
        let rev_sum: usize = revs.iter().sum();
        m_set(&mut m, "rev_mean", rev_sum as f64 / wins.len() as f64);
        m_set(&mut m, "rev_p90", quant(&revs, 0.9));
        m_set(&mut m, "rev_max", *revs.iter().max().unwrap() as f64);
        m_set(
            &mut m,
            "rev6_pct",
            pct(revs.iter().filter(|&&r| r > PIN_REV).count(), wins.len()),
        );
        let sum_path: f64 = wins.iter().map(|w| w.0).sum();
        let sum_net: f64 = wins.iter().map(|w| w.1).sum();
        m_set(&mut m, "path_net", sum_path / sum_net.max(1e-6));
        let stay: Vec<&(f64, f64, usize, usize)> = wins.iter().filter(|w| w.1 < STAY_NET).collect();
        m_set(&mut m, "stay_pct", pct(stay.len(), wins.len()));
        m_set(
            &mut m,
            "stay_path",
            if !stay.is_empty() {
                stay.iter().map(|w| w.0).sum::<f64>() / stay.len() as f64
            } else {
                f64::NAN
            },
        );
        m_set(
            &mut m,
            "stay_rev",
            if !stay.is_empty() {
                stay.iter().map(|w| w.2 as f64).sum::<f64>() / stay.len() as f64
            } else {
                f64::NAN
            },
        );
        m_set(
            &mut m,
            "pinball_pct",
            pct(
                stay.iter()
                    .filter(|w| w.2 > PIN_REV || w.0 > PIN_PATH)
                    .count(),
                wins.len(),
            ),
        );
        if !steer.is_empty() {
            m_set(&mut m, "flips_per_w", flips as f64 / wins.len() as f64);
        }
    }
    m_set(&mut m, "idle20_pct", pct(idle, foot));
    if has_beh {
        m_set(&mut m, "stand20_pct", pct(stand, foot));
    }
    if has_fight {
        m_set(&mut m, "idle20_nofight_pct", pct(idle_nofight, foot));
    }
    if runs
        .iter()
        .any(|(_, r)| r.first().is_some_and(|(_, s)| s.post.is_some()))
    {
        m_set(
            &mut m,
            "retarget_per_min",
            if foot_s != 0.0 {
                retarget as f64 / (foot_s / 60.0)
            } else {
                f64::NAN
            },
        );
    }
    if !steer.is_empty() {
        let n: usize = steer.values().sum();
        for k in ["slide", "fan", "back", "ledge"] {
            m_set(
                &mut m,
                &format!("steer_{k}_pct"),
                pct(*steer.get(k).unwrap_or(&0), n),
            );
        }
    }

    if let Some(ev_all) = events {
        if !ev_all.is_empty() {
            let ev: Vec<&Event> = ev_all
                .iter()
                .filter(|e| e.t >= t_from && e.t < t_to)
                .collect();
            let kills: Vec<&&Event> = ev.iter().filter(|e| e.kind == "kill").collect();
            let hits: Vec<&&Event> = ev.iter().filter(|e| e.kind == "hit").collect();
            let shots: Vec<&&Event> = ev.iter().filter(|e| e.kind == "shot").collect();
            m_set(&mut m, "kills", kills.len() as f64);
            m_set(
                &mut m,
                "teamkill_pct",
                pct(
                    kills.iter().filter(|e| e.a_team == e.b_team).count(),
                    kills.len(),
                ),
            );
            m_set(
                &mut m,
                "friend_hit_pct",
                pct(
                    hits.iter().filter(|e| e.a_team == e.b_team).count(),
                    hits.len(),
                ),
            );
            m_set(&mut m, "hit_rate_pct", pct(hits.len(), shots.len()));
            m_set(
                &mut m,
                "shots_moving_pct",
                pct(
                    shots.iter().filter(|e| e.a_speed > 1.0).count(),
                    shots.len(),
                ),
            );
            m_set(
                &mut m,
                "shots_per_bot_min",
                shots.len() as f64 / (unit_s / 60.0),
            );
            let mut kc: HashMap<(i64, i64), usize> = HashMap::new();
            for e in &kills {
                let c = ((e.x / CELL).floor() as i64, (e.z / CELL).floor() as i64);
                *kc.entry(c).or_insert(0) += 1;
            }
            m_set(&mut m, "top3_kill_pct", pct(top_k_sum(&kc, 3), kills.len()));
        }
    }

    m
}
