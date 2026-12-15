//! Player profile from match logs and proxy calibration loop (card DPRX).

use crate::util;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const HZ: f64 = 30.0;
const SAMPLE: i64 = 5;
const BIN_WINDOW: i64 = 20;
pub(super) const FIT: &[&str] = &["kd", "kills_min", "acc", "sight_hit_s", "life_s"];
const RANGES: &[(i64, f64)] = &[(0, 10.0), (10, 25.0), (25, 50.0), (50, 100.0), (100, 1e9)];

#[derive(Clone, Debug)]
pub struct Tally {
    pub kills: i64,
    pub deaths: i64,
    pub shots: i64,
    pub hits: i64,
    pub taken: f64,
    pub engage: Vec<f64>,
    pub dropped: i64,
    pub lives: Vec<i64>,
    pub alive_ticks: i64,
    pub foot: i64,
    pub dist: f64,
    pub strafe: i64,
    pub strafe_starts: i64,
    pub crouch: i64,
    pub crouch_starts: i64,
    pub prone: i64,
    pub prone_starts: i64,
    pub minutes: f64,
    pub cheats: Vec<String>,
}

impl Tally {
    fn add(&mut self, other: &Self) {
        self.kills += other.kills;
        self.deaths += other.deaths;
        self.shots += other.shots;
        self.hits += other.hits;
        self.taken += other.taken;
        self.engage.extend_from_slice(&other.engage);
        self.dropped += other.dropped;
        self.lives.extend_from_slice(&other.lives);
        self.alive_ticks += other.alive_ticks;
        self.foot += other.foot;
        self.dist += other.dist;
        self.strafe += other.strafe;
        self.strafe_starts += other.strafe_starts;
        self.crouch += other.crouch;
        self.crouch_starts += other.crouch_starts;
        self.prone += other.prone;
        self.prone_starts += other.prone_starts;
        self.minutes += other.minutes;
        self.cheats.extend(other.cheats.iter().cloned());
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub minutes: f64,
    pub kills: i64,
    pub deaths: i64,
    pub kd: f64,
    pub kills_min: f64,
    pub shots: i64,
    pub hits: i64,
    pub acc: f64,
    pub sight_hit_s: f64,
    pub sight_hit_n: usize,
    pub sight_conv: f64,
    pub lives: usize,
    pub life_s: f64,
    pub taken_min: f64,
    pub dist_min: f64,
    pub strafe_min: f64,
    pub strafe_share: f64,
    pub crouch_min: f64,
    pub crouch_share: f64,
    pub prone_min: f64,
    pub prone_share: f64,
}

impl Profile {
    pub(super) fn get_f64(&self, k: &str) -> f64 {
        match k {
            "minutes" => self.minutes,
            "kills" => self.kills as f64,
            "deaths" => self.deaths as f64,
            "kd" => self.kd,
            "kills_min" => self.kills_min,
            "shots" => self.shots as f64,
            "hits" => self.hits as f64,
            "acc" => self.acc,
            "sight_hit_s" => self.sight_hit_s,
            "sight_hit_n" => self.sight_hit_n as f64,
            "sight_conv" => self.sight_conv,
            "lives" => self.lives as f64,
            "life_s" => self.life_s,
            "taken_min" => self.taken_min,
            "dist_min" => self.dist_min,
            "strafe_min" => self.strafe_min,
            "strafe_share" => self.strafe_share,
            "crouch_min" => self.crouch_min,
            "crouch_share" => self.crouch_share,
            "prone_min" => self.prone_min,
            "prone_share" => self.prone_share,
            _ => f64::NAN,
        }
    }

    fn fmt_row(&self, k: &str) -> String {
        match k {
            "minutes" => format!("{:.1}", self.minutes),
            "kills" => format!("{}", self.kills),
            "deaths" => format!("{}", self.deaths),
            "kd" => format!("{:.2}", self.kd),
            "kills_min" => format!("{:.2}", self.kills_min),
            "shots" => format!("{}", self.shots),
            "hits" => format!("{}", self.hits),
            "acc" => format!("{:.3}", self.acc),
            "sight_hit_s" => fmt_float_or_nan(self.sight_hit_s, 2),
            "sight_hit_n" => format!("{}", self.sight_hit_n),
            "sight_conv" => format!("{:.2}", self.sight_conv),
            "lives" => format!("{}", self.lives),
            "life_s" => format!("{:.1}", self.life_s),
            "taken_min" => format!("{:.0}", self.taken_min),
            "dist_min" => format!("{:.1}", self.dist_min),
            "strafe_min" => format!("{:.2}", self.strafe_min),
            "strafe_share" => format!("{:.3}", self.strafe_share),
            "crouch_min" => format!("{:.2}", self.crouch_min),
            "crouch_share" => format!("{:.3}", self.crouch_share),
            "prone_min" => format!("{:.2}", self.prone_min),
            "prone_share" => format!("{:.3}", self.prone_share),
            _ => String::new(),
        }
    }
}

const ROW_KEYS: &[&str] = &[
    "minutes",
    "kills",
    "deaths",
    "kd",
    "kills_min",
    "shots",
    "hits",
    "acc",
    "sight_hit_s",
    "sight_hit_n",
    "sight_conv",
    "lives",
    "life_s",
    "taken_min",
    "dist_min",
    "strafe_min",
    "strafe_share",
    "crouch_min",
    "crouch_share",
    "prone_min",
    "prone_share",
];

fn fmt_float_or_nan(x: f64, digits: usize) -> String {
    if x.is_nan() {
        "nan".to_string()
    } else {
        format!("{x:.*}", digits)
    }
}

fn median(mut vals: Vec<f64>) -> f64 {
    if vals.is_empty() {
        return f64::NAN;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let n = vals.len();
    if n % 2 == 1 {
        vals[n / 2]
    } else {
        (vals[n / 2 - 1] + vals[n / 2]) / 2.0
    }
}

pub fn load(path: &Path, allow_cheats: bool) -> Result<(Value, Vec<Value>, Value)> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let lines: Vec<&str> = util::py_splitlines(&text);
    if lines.is_empty() {
        bail!("{}: empty", path.display());
    }
    let head: Value = serde_json::from_str(lines[0])
        .with_context(|| format!("{}: bad header json", path.display()))?;
    if head.get("kind").and_then(|v| v.as_str()) != Some("header") {
        bail!(
            "{}: not a match log (first line is not its header)",
            path.display()
        );
    }
    let end: Value = serde_json::from_str(lines[lines.len() - 1])
        .with_context(|| format!("{}: bad footer json", path.display()))?;
    if !end.is_object() || end.get("kind").and_then(|v| v.as_str()) != Some("end") {
        bail!("{}: no footer: refused (cut file?)", path.display());
    }
    let mut rows = Vec::with_capacity(lines.len().saturating_sub(2));
    for line in &lines[1..lines.len() - 1] {
        rows.push(serde_json::from_str(line)?);
    }
    let cheats: Vec<String> = end
        .get("cheats")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if !cheats.is_empty() {
        let msg = format!(
            "{}: CHEATS WERE ON in this match: {}",
            path.display(),
            cheats.join(", ")
        );
        if !allow_cheats {
            bail!(
                "{msg} - refused (a calibration match must be clean; --allow-cheats to read it anyway)"
            );
        }
        eprintln!("{}\n{msg}\n{}", "!".repeat(72), "!".repeat(72));
    }
    Ok((head, rows, end))
}

fn row_kind(r: &Value) -> &str {
    r.as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

fn row_i64(r: &Value, idx: usize) -> Option<i64> {
    r.as_array()
        .and_then(|a| a.get(idx))
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
}

fn row_f64(r: &Value, idx: usize) -> Option<f64> {
    r.as_array()
        .and_then(|a| a.get(idx))
        .and_then(|v| v.as_f64())
}

fn row_bool_or_int(r: &Value, idx: usize) -> bool {
    r.as_array()
        .and_then(|a| a.get(idx))
        .is_some_and(|v| v.as_bool().unwrap_or_else(|| v.as_i64().unwrap_or(0) != 0))
}

fn life_starts(mut spawns: Vec<i64>, ends: &[i64]) -> Vec<i64> {
    spawns.sort();
    let mut out = Vec::new();
    let mut dead = true;
    for s in spawns {
        if dead || ends.iter().any(|&e| out[out.len() - 1] <= e && e <= s) {
            out.push(s);
        }
        dead = false;
    }
    out
}

fn class_name(end: &Value, team: usize, cls: usize) -> &str {
    end.get("names")
        .and_then(|v| v.get("classes"))
        .and_then(|v| v.as_array())
        .and_then(|a| a.get(team))
        .and_then(|v| v.as_array())
        .and_then(|a| a.get(cls))
        .and_then(|v| v.as_str())
        .unwrap_or("")
}

fn hero_lives(head: &Value, rows: &[Value], end: &Value) -> Vec<(i64, i64)> {
    let u = head.get("unit").and_then(|v| v.as_i64()).unwrap_or(0);
    let end_tick = end.get("tick").and_then(|v| v.as_i64()).unwrap_or(0);
    let mut ends: Vec<i64> = Vec::new();
    let mut spawns: Vec<(i64, usize, usize)> = Vec::new();
    for r in rows {
        match row_kind(r) {
            "death" => {
                if let Some(t) = row_i64(r, 1) {
                    ends.push(t);
                }
            }
            "kill" if row_i64(r, 3) == Some(u) => {
                if let Some(t) = row_i64(r, 1) {
                    ends.push(t);
                }
            }
            "spawn" => {
                spawns.push((
                    row_i64(r, 1).unwrap_or(0),
                    row_i64(r, 2).unwrap_or(0) as usize,
                    row_i64(r, 3).unwrap_or(0) as usize,
                ));
            }
            _ => {}
        }
    }
    ends.sort();
    spawns.sort();
    let mut out = Vec::new();
    for (i, &(s, c, t)) in spawns.iter().enumerate() {
        let name = class_name(end, t, c);
        if name.contains("_hero_") {
            let nxt = if i + 1 < spawns.len() {
                spawns[i + 1].0 - 1
            } else {
                end_tick
            };
            let mut best = nxt.min(end_tick);
            for &x in &ends {
                if x >= s && x < best {
                    best = x;
                }
            }
            out.push((s, best));
        }
    }
    out
}

pub fn main_class(head: &Value, rows: &[Value], end: &Value) -> Option<usize> {
    let u = head.get("unit").and_then(|v| v.as_i64()).unwrap_or(0);
    let end_tick = end.get("tick").and_then(|v| v.as_i64()).unwrap_or(0);
    let mut ends: Vec<i64> = Vec::new();
    let mut spawns: Vec<(i64, usize, usize)> = Vec::new();
    for r in rows {
        match row_kind(r) {
            "death" => {
                if let Some(t) = row_i64(r, 1) {
                    ends.push(t);
                }
            }
            "kill" if row_i64(r, 3) == Some(u) => {
                if let Some(t) = row_i64(r, 1) {
                    ends.push(t);
                }
            }
            "spawn" => {
                spawns.push((
                    row_i64(r, 1).unwrap_or(0),
                    row_i64(r, 2).unwrap_or(0) as usize,
                    row_i64(r, 3).unwrap_or(0) as usize,
                ));
            }
            _ => {}
        }
    }
    ends.sort();
    spawns.sort();
    let mut order: Vec<usize> = Vec::new();
    let mut time: HashMap<usize, i64> = HashMap::new();
    for (i, &(s, c, t)) in spawns.iter().enumerate() {
        let nxt = if i + 1 < spawns.len() {
            spawns[i + 1].0
        } else {
            end_tick
        };
        let mut e = nxt.min(end_tick);
        for &x in &ends {
            if x >= s && x < e {
                e = x;
            }
        }
        let name = class_name(end, t, c);
        if !name.contains("_hero_") {
            if !time.contains_key(&c) {
                order.push(c);
            }
            *time.entry(c).or_insert(0) += (e - s).max(0);
        }
    }
    order.into_iter().max_by_key(|c| time[c])
}

pub fn tally(head: &Value, rows_in: &[Value], end_in: &Value, skip_heroes: bool) -> Tally {
    let mut rows: Vec<Value> = rows_in.to_vec();
    let mut end_tick = end_in.get("tick").and_then(|v| v.as_i64()).unwrap_or(0);
    if skip_heroes {
        let hero = hero_lives(head, &rows, end_in);
        if !hero.is_empty() {
            let inside = |t: i64| hero.iter().any(|&(s, e)| s <= t && t <= e);
            let cut: i64 = hero.iter().map(|&(s, e)| e - s).sum();
            end_tick -= cut;
            let mut shifted = Vec::new();
            for r in rows {
                let tick = row_i64(&r, 1).unwrap_or(0);
                if inside(tick) {
                    continue;
                }
                let before: i64 = hero
                    .iter()
                    .filter(|&&(_, e)| e < tick)
                    .map(|&(s, e)| e - s)
                    .sum();
                if let Value::Array(mut arr) = r {
                    arr[1] = Value::from(tick - before);
                    shifted.push(Value::Array(arr));
                }
            }
            for &(s, _) in &hero {
                let before: i64 = hero
                    .iter()
                    .filter(|&&(_, e2)| e2 < s)
                    .map(|&(s2, e2)| e2 - s2)
                    .sum();
                shifted.push(Value::Array(vec![
                    Value::String("cut".into()),
                    Value::from(s - before),
                ]));
            }
            shifted.sort_by_key(|r| row_i64(r, 1).unwrap_or(0));
            rows = shifted;
        }
    }

    let u = head.get("unit").and_then(|v| v.as_i64()).unwrap_or(0);
    let team = head.get("team").and_then(|v| v.as_i64()).unwrap_or(0);
    let cheats: Vec<String> = end_in
        .get("cheats")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let mut ends: Vec<i64> = Vec::new();
    let mut spawn_ticks: Vec<i64> = Vec::new();
    for r in &rows {
        match row_kind(r) {
            "death" | "cut" => {
                if let Some(t) = row_i64(r, 1) {
                    ends.push(t);
                }
            }
            "kill" if row_i64(r, 3) == Some(u) => {
                if let Some(t) = row_i64(r, 1) {
                    ends.push(t);
                }
            }
            "spawn" => {
                if let Some(t) = row_i64(r, 1) {
                    spawn_ticks.push(t);
                }
            }
            _ => {}
        }
    }
    ends.sort();
    let spawns = life_starts(spawn_ticks, &ends);
    let first = spawns
        .first()
        .copied()
        .unwrap_or_else(|| head.get("from").and_then(|v| v.as_i64()).unwrap_or(0));
    let minutes = (end_tick - first).max(0) as f64 / HZ / 60.0;
    let mut lives = Vec::with_capacity(spawns.len());
    for &s in &spawns {
        let e = ends.iter().copied().find(|&x| x >= s).unwrap_or(end_tick);
        lives.push(e - s);
    }
    let alive_ticks: i64 = lives.iter().sum();

    let mut kills = 0i64;
    let mut deaths = 0i64;
    let mut shots = 0i64;
    let mut hits = 0i64;
    let mut taken = 0.0f64;
    let mut engage: Vec<f64> = Vec::new();
    let mut seen: HashMap<(i64, i64), Vec<i64>> = HashMap::new();
    let mut hit_keys: HashSet<(i64, i64)> = HashSet::new();

    for r in &rows {
        match row_kind(r) {
            "shot" => shots += 1,
            "kill" => {
                if row_i64(r, 3) == Some(u) {
                    deaths += 1;
                } else if row_i64(r, 2) == Some(u) && row_i64(r, 4) != Some(team) {
                    kills += 1;
                }
            }
            "death" => deaths += 1,
            "seen" => {
                let tick = row_i64(r, 1).unwrap_or(0);
                let v = row_i64(r, 2).unwrap_or(0);
                let g = row_i64(r, 3).unwrap_or(0);
                seen.entry((v, g)).or_default().push(tick);
            }
            "hit" => {
                let tick = row_i64(r, 1).unwrap_or(0);
                let shooter = row_i64(r, 2).unwrap_or(-1);
                let victim = row_i64(r, 3).unwrap_or(-1);
                let gen = row_i64(r, 4).unwrap_or(0);
                let vteam = row_i64(r, 5).unwrap_or(-1);
                let dmg = row_f64(r, 6).unwrap_or(0.0);
                if victim == u {
                    taken += dmg;
                } else if shooter == u && vteam != team && hit_keys.insert((victim, tick)) {
                    hits += 1;
                    if let Some(list) = seen.get_mut(&(victim, gen)) {
                        if let Some(s) = list.iter().copied().filter(|&s| s <= tick).max() {
                            engage.push((tick - s) as f64 / HZ);
                            list.retain(|&x| x > tick);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let dropped: i64 = seen.values().map(|v| v.len() as i64).sum();

    let mut foot = 0i64;
    let mut dist = 0.0f64;
    let mut strafe = 0i64;
    let mut strafe_starts = 0i64;
    let mut crouch = 0i64;
    let mut crouch_starts = 0i64;
    let mut prone = 0i64;
    let mut prone_starts = 0i64;

    let mut prev: Option<(i64, f64, f64)> = None;
    let mut strafing_until = -10i64;
    let mut was_c = false;
    let mut was_p = false;

    for r in &rows {
        if row_kind(r) != "s" {
            continue;
        }
        let tick = row_i64(r, 1).unwrap_or(0);
        let alive = row_bool_or_int(r, 2);
        let x = row_f64(r, 3).unwrap_or(0.0);
        let z = row_f64(r, 5).unwrap_or(0.0);
        let stance = row_i64(r, 7).unwrap_or(0);
        let side = row_f64(r, 8).unwrap_or(0.0);
        let fwd = row_f64(r, 9).unwrap_or(0.0);
        let seat = row_i64(r, 12).unwrap_or(-1);
        if !alive || seat != -1 {
            prev = None;
            was_c = false;
            was_p = false;
            continue;
        }
        foot += 1;
        if let Some((pt, px, pz)) = prev {
            if tick - pt <= SAMPLE {
                let d = ((x - px).powi(2) + (z - pz).powi(2)).sqrt();
                if d < 10.0 {
                    dist += d;
                }
            }
        }
        prev = Some((tick, x, z));
        if side.abs() > 1.0 && side.abs() > fwd.abs() {
            strafe += 1;
            if tick > strafing_until + 2 * SAMPLE {
                strafe_starts += 1;
            }
            strafing_until = tick;
        }
        let c = stance == 1;
        let p = stance == 2;
        if c {
            crouch += 1;
        }
        if p {
            prone += 1;
        }
        if c && !was_c {
            crouch_starts += 1;
        }
        if p && !was_p {
            prone_starts += 1;
        }
        was_c = c;
        was_p = p;
    }

    Tally {
        kills,
        deaths,
        shots,
        hits,
        taken,
        engage,
        dropped,
        lives,
        alive_ticks,
        foot,
        dist,
        strafe,
        strafe_starts,
        crouch,
        crouch_starts,
        prone,
        prone_starts,
        minutes,
        cheats,
    }
}

pub fn profile(t: &Tally) -> Profile {
    let mins = t.minutes.max(1e-9);
    let foot = (t.foot as f64 * SAMPLE as f64 / HZ / 60.0).max(1e-9);
    let lives = t.lives.len().max(1);
    let alive_min = (t.alive_ticks as f64 / HZ / 60.0).max(1e-9);
    let n = t.engage.len();
    Profile {
        minutes: t.minutes,
        kills: t.kills,
        deaths: t.deaths,
        kd: t.kills as f64 / t.deaths.max(1) as f64,
        kills_min: t.kills as f64 / mins,
        shots: t.shots,
        hits: t.hits,
        acc: t.hits as f64 / t.shots.max(1) as f64,
        sight_hit_s: if n > 0 {
            median(t.engage.clone())
        } else {
            f64::NAN
        },
        sight_hit_n: n,
        sight_conv: n as f64 / (n as i64 + t.dropped).max(1) as f64,
        lives: t.lives.len(),
        life_s: t.alive_ticks as f64 / HZ / lives as f64,
        taken_min: t.taken / alive_min,
        dist_min: t.dist / foot,
        strafe_min: t.strafe_starts as f64 / foot,
        strafe_share: t.strafe as f64 / t.foot.max(1) as f64,
        crouch_min: t.crouch_starts as f64 / foot,
        crouch_share: t.crouch as f64 / t.foot.max(1) as f64,
        prone_min: t.prone_starts as f64 / foot,
        prone_share: t.prone as f64 / t.foot.max(1) as f64,
    }
}

fn py_val_repr(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => util::py_repr(s),
        Some(Value::Array(arr)) => {
            let items: Vec<String> = arr.iter().map(|x| py_val_repr(Some(x))).collect();
            format!("[{}]", items.join(", "))
        }
        Some(Value::Object(m)) => {
            let items: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{}: {}", util::py_repr(k), py_val_repr(Some(v))))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

fn describe(p: &str, head: &Value, end: &Value) -> String {
    let team = head.get("team").and_then(|v| v.as_i64()).unwrap_or(0);
    let w = end.get("winner").and_then(|v| v.as_i64());
    let won = match w {
        None => "-",
        Some(wt) if wt == team => "WON",
        Some(_) => "lost",
    };
    let cheat = if end
        .get("cheats")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty())
    {
        format!("  CHEATS {}", py_val_repr(end.get("cheats")))
    } else {
        String::new()
    };
    let faction = head
        .get("factions")
        .and_then(|v| v.as_array())
        .and_then(|a| a.get(team as usize))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    format!(
        "{p}: {} #{} team {team} ({faction})  map {} {} {}  difficulty {}  build {}  round {won} tickets {} ({}){cheat}",
        head.get("subject").and_then(|v| v.as_str()).unwrap_or(""),
        head.get("unit").and_then(|v| v.as_i64()).unwrap_or(0),
        head.get("map").and_then(|v| v.as_str()).unwrap_or(""),
        head.get("mission").and_then(|v| v.as_str()).unwrap_or(""),
        head.get("era").and_then(|v| v.as_str()).unwrap_or(""),
        head.get("difficulty").and_then(|v| v.as_str()).unwrap_or(""),
        head.get("build_commit").and_then(|v| v.as_str()).unwrap_or("?"),
        py_val_repr(end.get("tickets")),
        end.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
    )
}

fn json_str_escaped(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' '..='~' => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

fn py_json_f64(f: f64) -> String {
    if f.is_nan() {
        "NaN".to_string()
    } else if f.is_infinite() {
        if f.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        }
    } else {
        let s = format!("{f}");
        if !s.contains('.') && !s.contains('e') && !s.contains('E') {
            format!("{s}.0")
        } else {
            s
        }
    }
}

fn show_json_line(p: &str, head: &Value, end: &Value, mc: Option<usize>, pr: &Profile) -> String {
    let cheats: Vec<String> = end
        .get("cheats")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(json_str_escaped))
                .collect()
        })
        .unwrap_or_default();
    let mc_s = match mc {
        Some(c) => c.to_string(),
        None => "null".to_string(),
    };
    let items = vec![
        format!("\"file\": {}", json_str_escaped(p)),
        format!(
            "\"map\": {}",
            json_str_escaped(head.get("map").and_then(|v| v.as_str()).unwrap_or(""))
        ),
        format!(
            "\"difficulty\": {}",
            json_str_escaped(
                head.get("difficulty")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
            )
        ),
        format!(
            "\"subject\": {}",
            json_str_escaped(head.get("subject").and_then(|v| v.as_str()).unwrap_or(""))
        ),
        format!("\"cheats\": [{}]", cheats.join(", ")),
        format!("\"main_class\": {mc_s}"),
        format!("\"minutes\": {}", py_json_f64(pr.minutes)),
        format!("\"kills\": {}", pr.kills),
        format!("\"deaths\": {}", pr.deaths),
        format!("\"kd\": {}", py_json_f64(pr.kd)),
        format!("\"kills_min\": {}", py_json_f64(pr.kills_min)),
        format!("\"shots\": {}", pr.shots),
        format!("\"hits\": {}", pr.hits),
        format!("\"acc\": {}", py_json_f64(pr.acc)),
        format!("\"sight_hit_s\": {}", py_json_f64(pr.sight_hit_s)),
        format!("\"sight_hit_n\": {}", pr.sight_hit_n),
        format!("\"sight_conv\": {}", py_json_f64(pr.sight_conv)),
        format!("\"lives\": {}", pr.lives),
        format!("\"life_s\": {}", py_json_f64(pr.life_s)),
        format!("\"taken_min\": {}", py_json_f64(pr.taken_min)),
        format!("\"dist_min\": {}", py_json_f64(pr.dist_min)),
        format!("\"strafe_min\": {}", py_json_f64(pr.strafe_min)),
        format!("\"strafe_share\": {}", py_json_f64(pr.strafe_share)),
        format!("\"crouch_min\": {}", py_json_f64(pr.crouch_min)),
        format!("\"crouch_share\": {}", py_json_f64(pr.crouch_share)),
        format!("\"prone_min\": {}", py_json_f64(pr.prone_min)),
        format!("\"prone_share\": {}", py_json_f64(pr.prone_share)),
    ];
    format!("{{{}}}", items.join(", "))
}

pub fn show(
    logs: &[String],
    as_json: bool,
    allow_cheats: bool,
    skip_heroes: bool,
) -> Result<String> {
    let mut total: Option<Tally> = None;
    let mut out = String::new();
    for p in logs {
        let (head, rows, end) = load(Path::new(p), allow_cheats)?;
        let t = tally(&head, &rows, &end, skip_heroes);
        let pr = profile(&t);
        match &mut total {
            None => total = Some(t),
            Some(acc) => acc.add(&t),
        }
        if as_json {
            let mc = main_class(&head, &rows, &end);
            out.push_str(&show_json_line(p, &head, &end, mc, &pr));
            out.push('\n');
            continue;
        }
        out.push_str(&describe(p, &head, &end));
        out.push('\n');
        for &k in ROW_KEYS {
            out.push_str(&format!("  {k:<13} {}\n", pr.fmt_row(k)));
        }
    }
    if logs.len() > 1 && !as_json {
        if let Some(tot) = total {
            let pr = profile(&tot);
            out.push_str(&format!("sum of {} logs:\n", logs.len()));
            for &k in ROW_KEYS {
                out.push_str(&format!("  {k:<13} {}\n", pr.fmt_row(k)));
            }
        }
    }
    Ok(out)
}

fn weapon_kind(name: &str) -> &'static str {
    if name.contains("sniper") {
        return "scoped";
    }
    if [
        "rocket",
        "launcher",
        "mortar",
        "detonator",
        "grenade",
        "mine",
        "detpack",
        "emp",
    ]
    .iter()
    .any(|k| name.contains(k))
    {
        return "blast";
    }
    if name.contains("saber") {
        return "melee";
    }
    "auto"
}

fn own_motion(s: Option<&Value>) -> &'static str {
    let Some(s) = s else {
        return "?";
    };
    let side = row_f64(s, 8).unwrap_or(0.0);
    let fwd = row_f64(s, 9).unwrap_or(0.0);
    let seat = row_i64(s, 12).unwrap_or(-1);
    let stance = row_i64(s, 7).unwrap_or(0);
    if seat != -1 {
        return "vehicle";
    }
    if matches!(stance, 4..=8) {
        return "air";
    }
    if side.abs() > 2.0 {
        return "strafe";
    }
    if (side * side + fwd * fwd).sqrt() > 2.0 {
        return "move";
    }
    "still"
}

fn range_bin(r: Option<f64>) -> Option<String> {
    let r = r?;
    for &(lo, hi) in RANGES {
        if r < hi {
            return Some(if hi < 1e9 {
                format!("{lo}-{}", hi as i64)
            } else {
                format!("{lo}-")
            });
        }
    }
    None
}

type BinKey = Vec<Option<String>>;

fn py_bin_tuple_str(k: &BinKey) -> String {
    let parts: Vec<String> = k
        .iter()
        .map(|x| match x {
            Some(s) => util::py_repr(s),
            None => "None".to_string(),
        })
        .collect();
    if parts.len() == 1 {
        format!("({},)", parts[0])
    } else {
        format!("({})", parts.join(", "))
    }
}

fn shot_bins(paths: &[String]) -> Result<HashMap<BinKey, [i64; 2]>> {
    let mut tot: HashMap<BinKey, [i64; 2]> = HashMap::new();
    for path in paths {
        let (head, rows, end) = load(Path::new(path), true)?;
        let u = head.get("unit").and_then(|v| v.as_i64()).unwrap_or(0);
        let team = head.get("team").and_then(|v| v.as_i64()).unwrap_or(0);
        let wn: Vec<String> = end
            .get("names")
            .and_then(|v| v.get("weapons"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .map(|x| x.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        struct ShotRec {
            tick: i64,
            kind: &'static str,
            nearest: Option<i64>,
            rng: Option<String>,
            mot: &'static str,
            hit: i64,
        }
        let mut shots: Vec<ShotRec> = Vec::new();
        let mut last_s: Option<&Value> = None;
        for r in &rows {
            match row_kind(r) {
                "s" => last_s = Some(r),
                "shot" if r.as_array().is_some_and(|a| a.len() >= 11) => {
                    let w_idx = row_i64(r, 2);
                    let w = w_idx
                        .and_then(|i| wn.get(i as usize))
                        .map(|s| s.as_str())
                        .unwrap_or("");
                    shots.push(ShotRec {
                        tick: row_i64(r, 1).unwrap_or(0),
                        kind: weapon_kind(w),
                        nearest: row_i64(r, 8),
                        rng: range_bin(row_f64(r, 10)),
                        mot: own_motion(last_s),
                        hit: 0,
                    });
                }
                _ => {}
            }
        }
        let ts: Vec<i64> = shots.iter().map(|s| s.tick).collect();
        for r in &rows {
            if row_kind(r) != "hit" || row_i64(r, 2) != Some(u) || row_i64(r, 5) == Some(team) {
                continue;
            }
            let tick = row_i64(r, 1).unwrap_or(0);
            let victim = row_i64(r, 3);
            let idx = ts.partition_point(|&t| t <= tick);
            if idx == 0 {
                continue;
            }
            let i = idx - 1;
            let mut pick = None;
            for j in (0..=i).rev() {
                if tick - ts[j] <= BIN_WINDOW && shots[j].nearest == victim {
                    pick = Some(j);
                    break;
                }
            }
            if pick.is_none() && tick - ts[i] <= BIN_WINDOW {
                pick = Some(i);
            }
            if let Some(p) = pick {
                shots[p].hit = 1;
            }
        }
        for s in shots {
            if matches!(s.kind, "blast" | "melee") {
                continue;
            }
            let ks: [BinKey; 4] = [
                vec![Some(s.kind.into())],
                vec![Some(s.kind.into()), Some("range".into()), s.rng.clone()],
                vec![
                    Some(s.kind.into()),
                    Some("motion".into()),
                    Some(s.mot.into()),
                ],
                vec![Some(s.kind.into()), Some(s.mot.into()), s.rng.clone()],
            ];
            for key in ks {
                let e = tot.entry(key).or_insert([0, 0]);
                e[0] += 1;
                e[1] += s.hit;
            }
        }
    }
    Ok(tot)
}

pub fn bins(logs: &[String], proxy: Option<&[String]>) -> Result<String> {
    let mut sets = vec![("him", shot_bins(logs)?)];
    if let Some(p) = proxy {
        if !p.is_empty() {
            sets.push(("proxy", shot_bins(p)?));
        }
    }
    let mut keys: Vec<BinKey> = sets
        .iter()
        .flat_map(|(_, t)| t.keys().cloned())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    keys.sort_by(|a, b| {
        let a0 = a[0].as_deref().unwrap_or("");
        let b0 = b[0].as_deref().unwrap_or("");
        a0.cmp(b0)
            .then_with(|| a.len().cmp(&b.len()))
            .then_with(|| py_bin_tuple_str(a).cmp(&py_bin_tuple_str(b)))
    });
    let mut out = String::new();
    out.push_str(&format!("{:<28}", "bin"));
    for (n, _) in &sets {
        let s1 = format!("{n} shots");
        let s2 = format!("{n} hit");
        out.push_str(&format!(" {s1:>11} {s2:>9} {:>6}", "share"));
    }
    out.push('\n');
    for k in &keys {
        let label = k
            .iter()
            .map(|x| x.as_deref().unwrap_or("None"))
            .collect::<Vec<_>>()
            .join("/");
        let mut cells = String::new();
        for (_, t) in &sets {
            let [n, h] = t.get(k).copied().unwrap_or([0, 0]);
            let whole = t.get(&vec![k[0].clone()]).copied().unwrap_or([0, 0])[0];
            let hr = if n > 0 {
                format!("{:9.3}", h as f64 / n as f64)
            } else {
                format!("{:>9}", "nan")
            };
            cells.push_str(&format!(
                " {n:11} {hr} {:6.2}",
                n as f64 / whole.max(1) as f64
            ));
        }
        out.push_str(&format!("{label:<28}{cells}\n"));
    }
    Ok(out)
}

pub(super) fn gap(h: f64, p: f64) -> f64 {
    if h.is_nan() || p.is_nan() {
        return f64::NAN;
    }
    (p - h) / h.abs().max(1e-9)
}

pub(super) fn distance(hp: &Profile, pp: &Profile, fit: &[&str]) -> f64 {
    let gs: Vec<f64> = fit
        .iter()
        .map(|k| gap(hp.get_f64(k), pp.get_f64(k)).abs())
        .filter(|g| !g.is_nan())
        .collect();
    gs.iter().map(|g| g * g).sum::<f64>() / gs.len().max(1) as f64
}

pub(super) fn summed(paths: &[String], allow_cheats: bool, skip_heroes: bool) -> Result<Tally> {
    let mut total: Option<Tally> = None;
    for p in paths {
        let (head, rows, end) = load(Path::new(p), allow_cheats)?;
        let t = tally(&head, &rows, &end, skip_heroes);
        match &mut total {
            None => total = Some(t),
            Some(acc) => acc.add(&t),
        }
    }
    total.context("no logs given")
}

pub fn compare(
    human: &[String],
    proxy: &[String],
    tol: f64,
    allow_cheats: bool,
    skip_heroes: bool,
) -> Result<(String, usize)> {
    let ht = summed(human, allow_cheats, skip_heroes)?;
    let pt = summed(proxy, true, false)?;
    let hp = profile(&ht);
    let pp = profile(&pt);
    let mut out = format!(
        "{:<13} {:>9} {:>9} {:>7}\n",
        "metric", "human", "proxy", "gap"
    );
    let mut off = 0usize;
    for &k in ROW_KEYS {
        let g = gap(hp.get_f64(k), pp.get_f64(k));
        let mut mark = "";
        if FIT.contains(&k) {
            let ok = !g.is_nan() && g.abs() <= tol;
            if !ok {
                off += 1;
            }
            mark = if ok { "OK" } else { "OFF" };
        }
        let gs = if !g.is_nan() {
            format!("{:+6.0}%", 100.0 * g)
        } else {
            "      -".to_string()
        };
        out.push_str(&format!(
            "{k:<13} {:>9} {:>9} {gs} {mark}\n",
            hp.fmt_row(k),
            pp.fmt_row(k)
        ));
    }
    out.push_str(&format!(
        "fit metrics off by more than {:.0} %: {off} of {}\n",
        100.0 * tol,
        FIT.len()
    ));
    Ok((out, off))
}
