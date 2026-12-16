//! Summarise a folder of playtest session stats round JSON files.

use crate::json::{self, Style, Value};
use crate::util;
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

const PLAYER_FIELDS: &[&str] = &[
    "kills",
    "deaths",
    "score",
    "captures",
    "team_kills",
    "vehicle_kills",
    "damage_dealt",
    "damage_taken",
    "accuracy",
];
const SPLIT_FIELDS: &[&str] = &[
    "lives",
    "kills",
    "deaths",
    "team_kills",
    "damage_dealt",
    "alive_s",
];
const SAME_ROUND_S: i64 = 90;

fn opt_f64(v: Option<f64>) -> Value {
    match v {
        Some(f) => Value::Float(f),
        None => Value::Null,
    }
}

fn dumps_indent1(v: &Value) -> String {
    v.text(Style::indent(1).allow_nan())
        .expect("a session_stats Value always writes")
}

fn obj_set(entries: &mut Vec<(String, Value)>, key: &str, val: Value) {
    if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
        *slot = val;
    } else {
        entries.push((key.to_string(), val));
    }
}

#[derive(Clone, Copy, Debug)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn add_val(&mut self, v: Option<&Value>) {
        let Some(v) = v else {
            return;
        };
        if v.is_null() {
            return;
        }
        if let Some(i) = v.as_i64() {
            match self {
                Num::Int(a) => *a += i,
                Num::Float(a) => *a += i as f64,
            }
        } else if let Some(f) = v.as_f64() {
            if f == 0.0 {
                return;
            }
            let cur = self.as_f64();
            *self = Num::Float(cur + f);
        }
    }

    fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }

    fn to_val(self) -> Value {
        match self {
            Num::Int(i) => Value::Int(i),
            Num::Float(f) => Value::Float(f),
        }
    }
}

fn val_str(v: Option<&Value>, default: &str) -> String {
    v.and_then(Value::as_str).unwrap_or(default).to_string()
}

fn val_i64(v: Option<&Value>) -> Option<i64> {
    v.and_then(|x| match x {
        Value::Int(i) => Some(*i),
        Value::BigInt(s) => s.parse::<u64>().ok().map(|u| u as i64),
        _ => None,
    })
}

fn val_f64(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn val_bool(v: Option<&Value>) -> bool {
    v.and_then(Value::as_bool).unwrap_or(false)
}

fn key_text(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Str(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Int(n) => n.to_string(),
        Value::BigInt(s) => s.clone(),
        Value::Float(f) => crate::json::num::float_plain(*f),
        other => other.text(Style::compact().allow_nan()).unwrap_or_default(),
    }
}

pub fn load(folder: &Path) -> (Vec<Value>, Vec<String>) {
    let mut paths: Vec<_> = fs::read_dir(folder)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    paths.sort();
    let mut rounds = Vec::new();
    let mut bad = Vec::new();
    for p in paths {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        match fs::read_to_string(&p)
            .ok()
            .and_then(|t| Value::parse(&t).ok())
        {
            Some(v) => rounds.push(v),
            None => bad.push(name),
        }
    }
    (rounds, bad)
}

pub fn dedupe(mut rounds: Vec<Value>) -> Vec<Value> {
    let role_order = |r: &Value| -> u8 {
        match r.get("role").and_then(|v| v.as_str()) {
            Some("host") => 0,
            Some("single") => 1,
            Some("headless") => 2,
            Some("guest") => 3,
            _ => 9,
        }
    };
    rounds.sort_by_key(role_order);
    let mut seen: HashMap<(String, String, String, String), Vec<i64>> = HashMap::new();
    let mut out = Vec::new();
    for r in rounds {
        let role = r.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if role == "host" || role == "guest" {
            let key = (
                r.get("build_id").map(key_text).unwrap_or_default(),
                r.get("map").map(key_text).unwrap_or_default(),
                r.get("mode").map(key_text).unwrap_or_default(),
                r.get("seed").map(key_text).unwrap_or_default(),
            );
            let t = val_i64(r.get("started_unix")).unwrap_or(0);
            let list = seen.entry(key).or_default();
            if list.iter().any(|&k| (t - k).abs() <= SAME_ROUND_S) {
                continue;
            }
            list.push(t);
        }
        out.push(r);
    }
    out
}

fn mean(xs: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = xs.iter().copied().flatten().collect();
    if vals.is_empty() {
        None
    } else {
        Some(crate::json::num::fsum(vals.iter().copied()) / vals.len() as f64)
    }
}

fn margin(r: &Value) -> f64 {
    let s = r
        .get("final_score")
        .and_then(Value::as_arr)
        .map(|a| {
            [
                a.first().and_then(Value::as_f64).unwrap_or(0.0),
                a.get(1).and_then(Value::as_f64).unwrap_or(0.0),
            ]
        })
        .unwrap_or([0.0, 0.0]);
    match val_i64(r.get("humans_team")) {
        Some(0) => s[0] - s[1],
        Some(1) => s[1] - s[0],
        _ => s[0] - s[1],
    }
}

fn who_split(human: bool, team: Option<i64>) -> String {
    if human {
        "human".to_string()
    } else if let Some(t @ (0 | 1)) = team {
        format!("bot team{t}")
    } else {
        "native".to_string()
    }
}

fn class_split(rounds: &[&Value]) -> Vec<Value> {
    let mut acc: BTreeMap<(String, String), HashMap<&'static str, f64>> = BTreeMap::new();
    for r in rounds {
        let Some(cts) = r.get("class_totals").and_then(Value::as_arr) else {
            continue;
        };
        for c in cts {
            let key = (
                who_split(val_bool(c.get("human")), val_i64(c.get("team"))),
                if val_bool(c.get("hero")) {
                    "hero".to_string()
                } else {
                    "normal".to_string()
                },
            );
            let entry = acc.entry(key).or_default();
            for &f in SPLIT_FIELDS {
                *entry.entry(f).or_insert(0.0) += val_f64(c.get(f)).unwrap_or(0.0);
            }
        }
    }
    let mut out = Vec::new();
    for ((w, kind), a) in acc {
        let lives = *a.get("lives").unwrap_or(&0.0);
        let kills = *a.get("kills").unwrap_or(&0.0);
        let deaths = *a.get("deaths").unwrap_or(&0.0);
        let mut obj = vec![
            ("who".into(), Value::Str(w)),
            ("kind".into(), Value::Str(kind)),
        ];
        for &f in SPLIT_FIELDS {
            obj.push((f.into(), Value::Float(*a.get(f).unwrap_or(&0.0))));
        }
        obj.push((
            "kills_per_life".into(),
            opt_f64(if lives != 0.0 {
                Some(kills / lives)
            } else {
                None
            }),
        ));
        obj.push((
            "deaths_per_life".into(),
            opt_f64(if lives != 0.0 {
                Some(deaths / lives)
            } else {
                None
            }),
        ));
        out.push(Value::Obj(obj));
    }
    out
}

fn hero_table(rounds: &[&Value]) -> Vec<Value> {
    struct HAcc {
        side: Value,
        cls: Value,
        who: String,
        lives: i64,
        kills: i64,
        deaths: i64,
        life_s: Vec<Option<f64>>,
        damage_dealt: f64,
        damage_taken: f64,
        ends: BTreeMap<String, i64>,
    }
    let mut acc: BTreeMap<(String, String, String), HAcc> = BTreeMap::new();
    for r in rounds {
        let tick_hz = val_f64(r.get("tick_hz"))
            .filter(|&x| x != 0.0)
            .unwrap_or(1.0);
        let Some(lives) = r
            .get("heroes")
            .and_then(|v| v.get("lives"))
            .and_then(Value::as_arr)
        else {
            continue;
        };
        for h in lives {
            let side_raw = h.get("side").unwrap_or(&Value::Null);
            let cls_raw = h.get("class").unwrap_or(&Value::Null);
            let w = if val_bool(h.get("human")) {
                "human".to_string()
            } else {
                "bot".to_string()
            };
            let key = (key_text(side_raw), key_text(cls_raw), w.clone());
            let a = acc.entry(key).or_insert_with(|| HAcc {
                side: side_raw.clone(),
                cls: cls_raw.clone(),
                who: w,
                lives: 0,
                kills: 0,
                deaths: 0,
                life_s: Vec::new(),
                damage_dealt: 0.0,
                damage_taken: 0.0,
                ends: BTreeMap::new(),
            });
            a.lives += 1;
            a.kills += val_i64(h.get("kills")).unwrap_or(0);
            let end = val_str(h.get("end"), "?");
            if !matches!(end.as_str(), "despawned" | "removed" | "round_end") {
                a.deaths += 1;
            }
            *a.ends.entry(end).or_insert(0) += 1;
            let st = val_f64(h.get("spawn_tick")).unwrap_or(0.0);
            let et = val_f64(h.get("end_tick")).unwrap_or(0.0);
            a.life_s.push(Some((et - st) / tick_hz));
            a.damage_dealt += val_f64(h.get("damage_dealt")).unwrap_or(0.0);
            a.damage_taken += val_f64(h.get("damage_taken")).unwrap_or(0.0);
        }
    }
    let mut out = Vec::new();
    for (_, a) in acc {
        let ends_obj: Vec<(String, Value)> = a
            .ends
            .into_iter()
            .map(|(k, v)| (k, Value::Int(v)))
            .collect();
        out.push(Value::Obj(vec![
            ("side".into(), a.side),
            ("class".into(), a.cls),
            ("who".into(), Value::Str(a.who)),
            ("lives".into(), Value::Int(a.lives)),
            ("kills".into(), Value::Int(a.kills)),
            ("deaths".into(), Value::Int(a.deaths)),
            (
                "kills_per_life".into(),
                Value::Float(a.kills as f64 / a.lives as f64),
            ),
            ("mean_life_s".into(), opt_f64(mean(&a.life_s))),
            ("damage_dealt".into(), Value::Float(a.damage_dealt)),
            ("damage_taken".into(), Value::Float(a.damage_taken)),
            ("ends".into(), Value::Obj(ends_obj)),
        ]));
    }
    out
}

pub fn summarise(rounds: &[Value]) -> Vec<Value> {
    let mut groups: BTreeMap<(String, String, String, String), Vec<&Value>> = BTreeMap::new();
    for r in rounds {
        let key = (
            val_str(r.get("map"), "?"),
            val_str(r.get("mode"), "?"),
            val_str(r.get("era"), "?"),
            val_str(r.get("tier"), "?"),
        );
        groups.entry(key).or_default().push(r);
    }
    let mut out = Vec::new();
    for ((m, mode, era, tier), rs) in groups {
        let with_humans: Vec<&Value> = rs
            .iter()
            .copied()
            .filter(|r| {
                r.get("humans")
                    .and_then(Value::as_arr)
                    .is_some_and(|a| !a.is_empty())
            })
            .collect();
        let one_side: Vec<Option<f64>> = with_humans
            .iter()
            .filter(|r| r.get("humans_won").is_some_and(|v| !v.is_null()))
            .map(|r| {
                Some(if val_bool(r.get("humans_won")) {
                    1.0
                } else {
                    0.0
                })
            })
            .collect();
        let decided: Vec<Option<f64>> = rs
            .iter()
            .filter(|r| matches!(val_i64(r.get("winner_team")), Some(0..=2)))
            .map(|r| {
                Some(if val_i64(r.get("winner_team")) == Some(0) {
                    1.0
                } else {
                    0.0
                })
            })
            .collect();
        let margins: Vec<Option<f64>> = rs.iter().map(|r| Some(margin(r))).collect();
        let score_kinds: Vec<Value> = rs
            .iter()
            .map(|r| val_str(r.get("score_kind"), "?"))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(Value::Str)
            .collect();
        let durations: Vec<Option<f64>> = rs.iter().map(|r| val_f64(r.get("duration_s"))).collect();
        let mut by: BTreeMap<String, i64> = BTreeMap::new();
        for r in &rs {
            *by.entry(val_str(r.get("decided_by"), "?")).or_insert(0) += 1;
        }
        let by_obj: Vec<(String, Value)> =
            by.into_iter().map(|(k, v)| (k, Value::Int(v))).collect();

        let mut row = vec![
            ("map".into(), Value::Str(m)),
            ("mode".into(), Value::Str(mode)),
            ("era".into(), Value::Str(era)),
            ("tier".into(), Value::Str(tier)),
            ("rounds".into(), Value::Int(rs.len() as i64)),
            ("with_humans".into(), Value::Int(with_humans.len() as i64)),
            ("human_win_rate".into(), opt_f64(mean(&one_side))),
            ("team0_win_rate".into(), opt_f64(mean(&decided))),
            ("mean_margin".into(), opt_f64(mean(&margins))),
            ("score_kinds".into(), Value::Arr(score_kinds)),
            ("mean_duration_s".into(), opt_f64(mean(&durations))),
            ("decided_by".into(), Value::Obj(by_obj)),
        ];

        let every: Vec<&Value> = rs
            .iter()
            .flat_map(|r| {
                r.get("players")
                    .and_then(Value::as_arr)
                    .into_iter()
                    .flatten()
            })
            .collect();
        for kind in ["human", "bot", "native"] {
            let ps: Vec<&Value> = every
                .iter()
                .copied()
                .filter(|p| {
                    let h = val_bool(p.get("human"));
                    let t = val_i64(p.get("team"));
                    match kind {
                        "human" => h,
                        "bot" => !h && matches!(t, Some(0 | 1)),
                        _ => !h && !matches!(t, Some(0 | 1)),
                    }
                })
                .collect();
            let mut kobj = vec![("players".into(), Value::Int(ps.len() as i64))];
            for &f in PLAYER_FIELDS {
                let vals: Vec<Option<f64>> = ps.iter().map(|p| val_f64(p.get(f))).collect();
                kobj.push((f.into(), opt_f64(mean(&vals))));
            }
            row.push((kind.into(), Value::Obj(kobj)));
        }
        row.push(("class_split".into(), Value::Arr(class_split(&rs))));
        row.push(("heroes".into(), Value::Arr(hero_table(&rs))));
        out.push(Value::Obj(row));
    }
    out
}

fn kind_s3(p: &Value) -> &'static str {
    if val_bool(p.get("human")) {
        "human"
    } else {
        "bot"
    }
}

fn ratio(a: f64, b: f64) -> Option<f64> {
    if b != 0.0 {
        Some(a / b)
    } else {
        None
    }
}

struct OrdMap {
    keys: Vec<String>,
    vals: HashMap<String, Num>,
}

impl OrdMap {
    fn new() -> Self {
        Self {
            keys: Vec::new(),
            vals: HashMap::new(),
        }
    }

    fn add_val(&mut self, k: &str, v: Option<&Value>) {
        if !self.vals.contains_key(k) {
            self.keys.push(k.to_string());
            self.vals.insert(k.to_string(), Num::Int(0));
        }
        self.vals.get_mut(k).unwrap().add_val(v);
    }

    fn add_int(&mut self, k: &str, n: i64) {
        if !self.vals.contains_key(k) {
            self.keys.push(k.to_string());
            self.vals.insert(k.to_string(), Num::Int(0));
        }
        match self.vals.get_mut(k).unwrap() {
            Num::Int(a) => *a += n,
            Num::Float(a) => *a += n as f64,
        }
    }

    fn get_f64(&self, k: &str) -> f64 {
        self.vals.get(k).map(|n| n.as_f64()).unwrap_or(0.0)
    }

    fn get_num(&self, k: &str) -> Num {
        self.vals.get(k).copied().unwrap_or(Num::Int(0))
    }

    fn write_into(&self, obj: &mut Vec<(String, Value)>) {
        for k in &self.keys {
            obj_set(obj, k, self.vals[k].to_val());
        }
    }
}

fn sub_num(a: Num, b: Num) -> Value {
    match (a, b) {
        (Num::Int(x), Num::Int(y)) => Value::Int(x - y),
        _ => Value::Float(a.as_f64() - b.as_f64()),
    }
}

fn weapon_rows(table: BTreeMap<(String, String, String), (Value, OrdMap)>) -> Vec<Value> {
    let mut rows = Vec::new();
    for ((_, name, k), (side_v, a)) in table {
        let hits = a.get_f64("hits");
        let shots = a.get_f64("shots");
        let multi = a.get_f64("multi_hit") != 0.0 || hits > shots;
        let mut obj = vec![
            ("side".into(), side_v),
            ("weapon".into(), Value::Str(name)),
            ("who".into(), Value::Str(k)),
        ];
        a.write_into(&mut obj);
        obj_set(&mut obj, "multi_hit", Value::Bool(multi));
        obj_set(
            &mut obj,
            "accuracy",
            if multi {
                Value::Null
            } else {
                opt_f64(ratio(hits, shots))
            },
        );
        obj_set(
            &mut obj,
            "kills_per_user",
            opt_f64(ratio(a.get_f64("kills"), a.get_f64("users"))),
        );
        rows.push(Value::Obj(obj));
    }
    rows
}

pub fn tuning(rounds: &[Value], no_heroes: bool) -> Value {
    let mut weapons: BTreeMap<(String, String, String), (Value, OrdMap)> = BTreeMap::new();
    let mut hero_weapons: BTreeMap<(String, String, String), (Value, OrdMap)> = BTreeMap::new();
    let mut classes: BTreeMap<(String, String, String), (Value, OrdMap, bool)> = BTreeMap::new();
    let mut factions: BTreeMap<(String, String), (Value, OrdMap)> = BTreeMap::new();
    let mut vehicles: BTreeMap<String, OrdMap> = BTreeMap::new();
    let mut causes: BTreeMap<(String, String), OrdMap> = BTreeMap::new();
    let mut versus: BTreeMap<String, OrdMap> = BTreeMap::new();
    let mut medals: BTreeMap<String, OrdMap> = BTreeMap::new();
    let mut awards: BTreeMap<String, (Value, OrdMap)> = BTreeMap::new();
    let mut round_awards: BTreeMap<(String, String), OrdMap> = BTreeMap::new();

    let schema3: Vec<&Value> = rounds
        .iter()
        .filter(|r| val_i64(r.get("schema")).unwrap_or(0) >= 3)
        .collect();

    for r in &schema3 {
        let players = r.get("players").and_then(Value::as_arr).unwrap_or(&[]);
        let mut units: HashMap<i64, &Value> = HashMap::new();
        for p in players {
            if let Some(u) = val_i64(p.get("unit")) {
                units.insert(u, p);
            }
        }
        let winner = val_i64(r.get("winner_team"));
        let mut played: HashSet<((String, String), i64)> = HashSet::new();

        for p in players {
            let side_raw = p.get("side").unwrap_or(&Value::Null);
            let side_v = side_raw.clone();
            let side_k = key_text(side_raw);
            let k = kind_s3(p).to_string();

            let fold_weapons =
                |target: &mut BTreeMap<(String, String, String), (Value, OrdMap)>,
                 rows_val: Option<&Value>| {
                    if let Some(map) = rows_val.and_then(Value::as_obj) {
                        for (name, w) in map {
                            let entry = target
                                .entry((side_k.clone(), name.clone(), k.clone()))
                                .or_insert_with(|| (side_v.clone(), OrdMap::new()));
                            let a = &mut entry.1;
                            a.add_int("users", 1);
                            a.add_val("shots", w.get("shots"));
                            a.add_val("throws", w.get("throws"));
                            a.add_val("hits", w.get("hits"));
                            a.add_val("kills", w.get("kills"));
                            a.add_val("team_kills", w.get("team_kills"));
                            a.add_val("damage_dealt", w.get("damage_dealt"));
                            a.add_val("vehicle_damage_dealt", w.get("vehicle_damage_dealt"));
                            a.add_val("est_hits", w.get("estimated_hits"));
                            a.add_val("est_kills", w.get("estimated_kills"));
                            a.add_int("multi_hit", i64::from(val_bool(w.get("multi_hit"))));
                        }
                    }
                };
            fold_weapons(&mut weapons, p.get("weapons"));
            fold_weapons(&mut hero_weapons, p.get("hero_weapons"));

            if let Some(bc) = p.get("by_class").and_then(Value::as_obj) {
                for (cls, c) in bc {
                    let is_hero = val_bool(c.get("hero"));
                    if no_heroes && is_hero {
                        continue;
                    }
                    let entry = classes
                        .entry((side_k.clone(), cls.clone(), k.clone()))
                        .or_insert_with(|| (side_v.clone(), OrdMap::new(), false));
                    let a = &mut entry.1;
                    a.add_val("lives", c.get("lives"));
                    a.add_val("kills", c.get("kills"));
                    a.add_val("deaths", c.get("deaths"));
                    a.add_val("team_kills", c.get("team_kills"));
                    a.add_val("damage_dealt", c.get("damage_dealt"));
                    a.add_val("alive_s", c.get("alive_s"));
                    entry.2 = is_hero;
                }
            }

            if let Some(team @ (0 | 1)) = val_i64(p.get("team")) {
                let fkey = (side_k.clone(), k.clone());
                let entry = factions
                    .entry(fkey.clone())
                    .or_insert_with(|| (side_v.clone(), OrdMap::new()));
                let a = &mut entry.1;
                a.add_int("players", 1);
                a.add_val("kills", p.get("kills"));
                a.add_val("deaths", p.get("deaths"));
                a.add_val("score", p.get("score"));
                a.add_val("hero_kills", p.get("hero_kills"));
                a.add_val("hero_deaths", p.get("hero_deaths"));
                a.add_val("hero_score", p.get("hero_score"));
                a.add_val("time_s", p.get("time_s"));
                a.add_val("hero_time_s", p.get("hero_time_s"));
                played.insert((fkey, team));
            }

            if let Some(vehs) = p.get("vehicles").and_then(Value::as_obj) {
                for (vc, v) in vehs {
                    let a = vehicles.entry(vc.clone()).or_insert_with(OrdMap::new);
                    a.add_int("riders", 1);
                    a.add_val("time_s", v.get("time_s"));
                    a.add_val("kills", v.get("kills"));
                    a.add_val("deaths", v.get("deaths"));
                    a.add_val("damage_dealt", v.get("damage_dealt"));
                    a.add_val("vehicle_damage_dealt", v.get("vehicle_damage_dealt"));
                }
            }
            if let Some(vd) = p.get("vehicles_destroyed").and_then(Value::as_obj) {
                for (vc, n) in vd {
                    let a = vehicles.entry(vc.clone()).or_insert_with(OrdMap::new);
                    a.add_val("destroyed", Some(n));
                }
            }
            if let Some(db) = p.get("deaths_by").and_then(Value::as_obj) {
                for (cause, n) in db {
                    if no_heroes && cause == "enemy_hero" {
                        continue;
                    }
                    let a = causes
                        .entry((k.clone(), cause.clone()))
                        .or_insert_with(OrdMap::new);
                    a.add_val("deaths", Some(n));
                }
            }
            {
                let a = versus.entry(k.clone()).or_insert_with(OrdMap::new);
                a.add_val("kills_of_humans", p.get("kills_of_humans"));
                a.add_val("kills_of_bots", p.get("kills_of_bots"));
                a.add_val("deaths_to_humans", p.get("deaths_to_humans"));
                a.add_val("deaths_to_bots", p.get("deaths_to_bots"));
            }
            if let Some(ms) = p.get("medals_earned").and_then(Value::as_obj) {
                for (m, n) in ms {
                    let a = medals.entry(m.clone()).or_insert_with(OrdMap::new);
                    a.add_val("earned", Some(n));
                }
            }
            if let Some(aa) = p.get("awards_activated").and_then(Value::as_arr) {
                for item in aa {
                    let av_raw = item.get("award").unwrap_or(&Value::Null);
                    let ak = key_text(av_raw);
                    let entry = awards
                        .entry(ak)
                        .or_insert_with(|| (av_raw.clone(), OrdMap::new()));
                    entry.1.add_int("activated", 1);
                }
            }
        }

        for (fkey, team) in played {
            if let Some(entry) = factions.get_mut(&fkey) {
                entry.1.add_int("rounds", 1);
                entry.1.add_int("won", i64::from(winner == Some(team)));
            }
        }
        if let Some(raws) = r.get("round_award_winners").and_then(Value::as_obj) {
            for (name, wnr) in raws {
                let who_str = val_i64(wnr.get("unit"))
                    .and_then(|u| units.get(&u).copied())
                    .map(kind_s3)
                    .unwrap_or("bot")
                    .to_string();
                let a = round_awards
                    .entry((name.clone(), who_str))
                    .or_insert_with(OrdMap::new);
                a.add_int("won", 1);
            }
        }
    }

    let mut class_rows = Vec::new();
    for ((_, cls, k), (side_v, a, is_hero)) in classes {
        let mut obj = vec![
            ("side".into(), side_v),
            ("class".into(), Value::Str(cls)),
            ("who".into(), Value::Str(k)),
        ];
        a.write_into(&mut obj);
        obj_set(&mut obj, "hero", Value::Bool(is_hero));
        obj_set(
            &mut obj,
            "kills_per_life",
            opt_f64(ratio(a.get_f64("kills"), a.get_f64("lives"))),
        );
        obj_set(
            &mut obj,
            "kills_per_min",
            opt_f64(ratio(a.get_f64("kills"), a.get_f64("alive_s") / 60.0)),
        );
        class_rows.push(Value::Obj(obj));
    }

    let mut frows = Vec::new();
    for ((_, k), (side_v, a)) in factions {
        let mut obj = vec![("side".into(), side_v), ("who".into(), Value::Str(k))];
        a.write_into(&mut obj);
        obj_set(
            &mut obj,
            "win_rate",
            opt_f64(ratio(a.get_f64("won"), a.get_f64("rounds"))),
        );
        if no_heroes {
            obj_set(
                &mut obj,
                "kills",
                sub_num(a.get_num("kills"), a.get_num("hero_kills")),
            );
            obj_set(
                &mut obj,
                "deaths",
                sub_num(a.get_num("deaths"), a.get_num("hero_deaths")),
            );
            obj_set(
                &mut obj,
                "score",
                sub_num(a.get_num("score"), a.get_num("hero_score")),
            );
            obj_set(
                &mut obj,
                "time_s",
                sub_num(a.get_num("time_s"), a.get_num("hero_time_s")),
            );
        }
        let kills = obj
            .iter()
            .find(|(k, _)| k == "kills")
            .and_then(|(_, v)| v.as_f64())
            .unwrap_or(0.0);
        let deaths = obj
            .iter()
            .find(|(k, _)| k == "deaths")
            .and_then(|(_, v)| v.as_f64())
            .unwrap_or(0.0);
        obj_set(&mut obj, "kd", opt_f64(ratio(kills, deaths)));
        frows.push(Value::Obj(obj));
    }

    let mut vrows = Vec::new();
    for (vc, a) in vehicles {
        let mut obj = vec![("vehicle".into(), Value::Str(vc))];
        a.write_into(&mut obj);
        obj_set(
            &mut obj,
            "kills_per_min",
            opt_f64(ratio(a.get_f64("kills"), a.get_f64("time_s") / 60.0)),
        );
        vrows.push(Value::Obj(obj));
    }

    let mut drows = Vec::new();
    for ((k, cause), a) in causes {
        let mut obj = vec![
            ("who".into(), Value::Str(k)),
            ("cause".into(), Value::Str(cause)),
        ];
        a.write_into(&mut obj);
        drows.push(Value::Obj(obj));
    }

    let mut vsrows = Vec::new();
    for (k, a) in versus {
        let mut obj = vec![("who".into(), Value::Str(k))];
        a.write_into(&mut obj);
        vsrows.push(Value::Obj(obj));
    }

    let mut mrows = Vec::new();
    for (m, a) in medals {
        let mut obj = vec![("medal".into(), Value::Str(m))];
        a.write_into(&mut obj);
        mrows.push(Value::Obj(obj));
    }

    let mut arows = Vec::new();
    for (_, (av, a)) in awards {
        let mut obj = vec![("award".into(), av)];
        a.write_into(&mut obj);
        arows.push(Value::Obj(obj));
    }

    let mut rarows = Vec::new();
    for ((n, k), a) in round_awards {
        let mut obj = vec![
            ("award".into(), Value::Str(n)),
            ("who".into(), Value::Str(k)),
        ];
        a.write_into(&mut obj);
        rarows.push(Value::Obj(obj));
    }

    Value::Obj(vec![
        ("rounds".into(), Value::Int(schema3.len() as i64)),
        ("weapons".into(), Value::Arr(weapon_rows(weapons))),
        (
            "hero_weapons".into(),
            Value::Arr(if no_heroes {
                Vec::new()
            } else {
                weapon_rows(hero_weapons)
            }),
        ),
        ("classes".into(), Value::Arr(class_rows)),
        ("factions".into(), Value::Arr(frows)),
        ("vehicles".into(), Value::Arr(vrows)),
        ("deaths_by".into(), Value::Arr(drows)),
        ("versus".into(), Value::Arr(vsrows)),
        ("medals_earned".into(), Value::Arr(mrows)),
        ("awards_activated".into(), Value::Arr(arows)),
        ("round_awards".into(), Value::Arr(rarows)),
    ])
}

fn fmt_val(v: Option<&Value>, digits: usize) -> String {
    match v {
        None | Some(Value::Null) => "-".to_string(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.to_string(),
        Some(Value::Int(i)) => i.to_string(),
        Some(Value::BigInt(s)) => s.clone(),
        Some(Value::Float(f)) => format!("{f:.*}", digits),
        Some(Value::Str(s)) => s.clone(),
        Some(other) => dumps_indent1(other),
    }
}

fn dict_repr(entries: &[(String, Value)]) -> String {
    let items: Vec<String> = entries
        .iter()
        .map(|(k, v)| format!("{}: {}", util::quote_repr(k), fmt_val(Some(v), 2)))
        .collect();
    format!("{{{}}}", items.join(", "))
}

fn format_table(rows: &[Value]) -> String {
    let mut out = String::new();
    for r in rows {
        let sk: Vec<&str> = r
            .get("score_kinds")
            .and_then(Value::as_arr)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let db = match r.get("decided_by") {
            Some(Value::Obj(entries)) => dict_repr(entries),
            _ => "{}".to_string(),
        };
        out.push_str(&format!(
            "{}  {}  {}  {}: {} rounds ({} with humans), score {}, decided {db}\n",
            r.get("map").and_then(Value::as_str).unwrap_or("?"),
            r.get("mode").and_then(Value::as_str).unwrap_or("?"),
            r.get("era").and_then(Value::as_str).unwrap_or("?"),
            r.get("tier").and_then(Value::as_str).unwrap_or("?"),
            r.get("rounds").and_then(Value::as_i64).unwrap_or(0),
            r.get("with_humans").and_then(Value::as_i64).unwrap_or(0),
            sk.join("/")
        ));
        out.push_str(&format!(
            "  humans won {}  team0 won {}  margin {}  duration {} s\n",
            fmt_val(r.get("human_win_rate"), 2),
            fmt_val(r.get("team0_win_rate"), 2),
            fmt_val(r.get("mean_margin"), 1),
            fmt_val(r.get("mean_duration_s"), 0)
        ));
        for kind in ["human", "bot", "native"] {
            let Some(k) = r.get(kind) else {
                continue;
            };
            let n = k.get("players").and_then(Value::as_i64).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let fields: Vec<String> = PLAYER_FIELDS
                .iter()
                .map(|&f| format!("{f} {}", fmt_val(k.get(f), 2)))
                .collect();
            out.push_str(&format!("  {kind:<5} n={n:<4} {}\n", fields.join("  ")));
        }
        if let Some(cs) = r.get("class_split").and_then(Value::as_arr) {
            if !cs.is_empty() {
                out.push_str("  per class kind (schema 2):\n");
                for c in cs {
                    let lives = format!(
                        "{:.0}",
                        c.get("lives").and_then(Value::as_f64).unwrap_or(0.0)
                    );
                    let kills = format!(
                        "{:.0}",
                        c.get("kills").and_then(Value::as_f64).unwrap_or(0.0)
                    );
                    let deaths = format!(
                        "{:.0}",
                        c.get("deaths").and_then(Value::as_f64).unwrap_or(0.0)
                    );
                    out.push_str(&format!(
                        "    {:<10} {:<6} lives {lives:<5} kills {kills:<5} deaths {deaths:<5} k/life {}  d/life {}  dealt {}\n",
                        c.get("who").and_then(Value::as_str).unwrap_or(""),
                        c.get("kind").and_then(Value::as_str).unwrap_or(""),
                        fmt_val(c.get("kills_per_life"), 2),
                        fmt_val(c.get("deaths_per_life"), 2),
                        fmt_val(c.get("damage_dealt"), 0)
                    ));
                }
            }
        }
        if let Some(hs) = r.get("heroes").and_then(Value::as_arr) {
            if !hs.is_empty() {
                out.push_str("  heroes:\n");
                for h in hs {
                    let ends: Vec<String> = match h.get("ends") {
                        Some(Value::Obj(entries)) => entries
                            .iter()
                            .map(|(k, v)| format!("{k} {}", fmt_val(Some(v), 2)))
                            .collect(),
                        _ => Vec::new(),
                    };
                    out.push_str(&format!(
                        "    {} {} {:<5} lives {} kills {} deaths {} k/life {} life {} s  dealt {} taken {}  ends: {}\n",
                        key_text(h.get("side").unwrap_or(&Value::Null)),
                        key_text(h.get("class").unwrap_or(&Value::Null)),
                        h.get("who").and_then(Value::as_str).unwrap_or(""),
                        h.get("lives").and_then(Value::as_i64).unwrap_or(0),
                        h.get("kills").and_then(Value::as_i64).unwrap_or(0),
                        h.get("deaths").and_then(Value::as_i64).unwrap_or(0),
                        fmt_val(h.get("kills_per_life"), 2),
                        fmt_val(h.get("mean_life_s"), 0),
                        fmt_val(h.get("damage_dealt"), 0),
                        fmt_val(h.get("damage_taken"), 0),
                        ends.join(" ")
                    ));
                }
            }
        }
    }
    out
}

fn format_tuning(t: &Value, top: usize) -> String {
    let rounds = t.get("rounds").and_then(Value::as_i64).unwrap_or(0);
    if rounds == 0 {
        return String::new();
    }
    let mut out = format!("\ntuning tables over {rounds} schema-3 rounds (all groups):\n");
    let mut emit = |title: &str, rows: &[Value], cols: &[&str]| {
        if rows.is_empty() {
            return;
        }
        out.push_str(&format!("  {title}:\n"));
        let slice = if top > 0 && top < rows.len() {
            &rows[..top]
        } else {
            rows
        };
        for r in slice {
            let parts: Vec<String> = cols
                .iter()
                .map(|&c| format!("{c} {}", fmt_val(r.get(c), 2)))
                .collect();
            out.push_str("    ");
            out.push_str(&parts.join("  "));
            out.push('\n');
        }
    };
    let by_kills = |key: &str| -> Vec<Value> {
        let mut v = t
            .get(key)
            .and_then(Value::as_arr)
            .map(|a| a.to_vec())
            .unwrap_or_default();
        v.sort_by(|a, b| {
            let ka = a.get("kills").and_then(Value::as_f64).unwrap_or(0.0);
            let kb = b.get("kills").and_then(Value::as_f64).unwrap_or(0.0);
            kb.total_cmp(&ka)
        });
        v
    };
    let arr = |key: &str| -> &[Value] { t.get(key).and_then(Value::as_arr).unwrap_or(&[]) };
    let wcols = &[
        "side",
        "weapon",
        "who",
        "users",
        "shots",
        "throws",
        "hits",
        "accuracy",
        "kills",
        "team_kills",
        "damage_dealt",
        "vehicle_damage_dealt",
        "kills_per_user",
        "est_hits",
        "est_kills",
    ];
    emit("weapons (most kills first)", &by_kills("weapons"), wcols);
    emit("hero weapons", &by_kills("hero_weapons"), wcols);
    emit(
        "classes",
        arr("classes"),
        &[
            "side",
            "class",
            "who",
            "hero",
            "lives",
            "kills",
            "deaths",
            "kills_per_life",
            "kills_per_min",
        ],
    );
    emit(
        "factions",
        arr("factions"),
        &[
            "side", "who", "players", "rounds", "won", "win_rate", "kills", "deaths", "kd", "score",
        ],
    );
    emit(
        "vehicles",
        arr("vehicles"),
        &[
            "vehicle",
            "riders",
            "time_s",
            "kills",
            "deaths",
            "destroyed",
            "kills_per_min",
        ],
    );
    emit(
        "deaths by cause",
        arr("deaths_by"),
        &["who", "cause", "deaths"],
    );
    emit(
        "bots and humans",
        arr("versus"),
        &[
            "who",
            "kills_of_humans",
            "kills_of_bots",
            "deaths_to_humans",
            "deaths_to_bots",
        ],
    );
    emit("medals earned", arr("medals_earned"), &["medal", "earned"]);
    emit(
        "awards activated",
        arr("awards_activated"),
        &["award", "activated"],
    );
    emit(
        "end-of-round awards won",
        arr("round_awards"),
        &["award", "who", "won"],
    );
    out
}

fn format_hero_lives(rounds: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for r in rounds {
        let hz = val_f64(r.get("tick_hz"))
            .filter(|&x| x != 0.0)
            .unwrap_or(1.0);
        let Some(lives) = r
            .get("heroes")
            .and_then(|v| v.get("lives"))
            .and_then(Value::as_arr)
        else {
            continue;
        };
        for h in lives {
            let mut killer = String::new();
            if let Some(by) = h
                .get("killed_by")
                .filter(|v| v.as_obj().is_some_and(|o| !o.is_empty()))
            {
                let who = if val_bool(by.get("human")) {
                    "human"
                } else {
                    "bot"
                };
                let cls = val_str(by.get("class"), "?");
                killer = format!(" by {who} {cls}");
                if val_bool(by.get("hero")) {
                    killer.push_str(" (hero)");
                }
            }
            let tick_s = |k: &str| -> String {
                match val_f64(h.get(k)) {
                    Some(v) => format!("{:.0}", v / hz),
                    None => "-".to_string(),
                }
            };
            let dealt_s = match val_f64(h.get("damage_dealt")) {
                Some(v) => format!("{v:.0}"),
                None => "-".to_string(),
            };
            let taken_s = match val_f64(h.get("damage_taken")) {
                Some(v) => format!("{v:.0}"),
                None => "-".to_string(),
            };
            out.push(format!(
                "{} {} {} {} {} unit {}: unlocked {} s offered {} s accepted {} s, {}-{} s, kills {} dealt {dealt_s} taken {taken_s}, {}{killer}",
                val_str(r.get("map"), "?"),
                val_str(r.get("started_utc"), ""),
                key_text(h.get("side").unwrap_or(&Value::Null)),
                key_text(h.get("class").unwrap_or(&Value::Null)),
                if val_bool(h.get("human")) { "human" } else { "bot" },
                key_text(h.get("unit").unwrap_or(&Value::Null)),
                tick_s("unlocked_tick"),
                tick_s("offered_tick"),
                tick_s("accepted_tick"),
                tick_s("spawn_tick"),
                tick_s("end_tick"),
                key_text(h.get("kills").unwrap_or(&Value::Null)),
                key_text(h.get("end").unwrap_or(&Value::Null)),
            ));
        }
    }
    out
}

pub struct RunResult {
    pub stdout: String,
    pub bad: Vec<String>,
}

pub fn run_summary(
    dir: &Path,
    as_json: bool,
    include_unfinished: bool,
    hero_lives: bool,
    no_heroes: bool,
    include_headless: bool,
    top: usize,
) -> RunResult {
    let (mut rounds, bad) = load(dir);
    if !include_unfinished {
        rounds.retain(|r| r.get("reason").and_then(|v| v.as_str()) == Some("outcome"));
    }
    if !include_headless {
        rounds.retain(|r| r.get("role").and_then(|v| v.as_str()) != Some("headless"));
    }
    rounds = dedupe(rounds);
    let rows = summarise(&rounds);
    let tables = tuning(&rounds, no_heroes);
    let mut stdout = String::new();
    if as_json {
        #[derive(Serialize)]
        struct SessionStatsRoot<'a> {
            groups: &'a [Value],
            tuning: &'a Value,
        }
        let root = SessionStatsRoot {
            groups: &rows,
            tuning: &tables,
        };
        stdout.push_str(
            &json::to_string(&root, Style::indent(1).allow_nan())
                .expect("session_stats root always writes"),
        );
        stdout.push('\n');
    } else {
        if rows.is_empty() {
            stdout.push_str(&format!(
                "no rounds in {}{}\n",
                dir.display(),
                if include_unfinished {
                    ""
                } else {
                    " (try --include-unfinished)"
                }
            ));
        }
        stdout.push_str(&format_table(&rows));
        stdout.push_str(&format_tuning(&tables, top));
        if hero_lives {
            for line in format_hero_lives(&rounds) {
                stdout.push_str(&line);
                stdout.push('\n');
            }
        }
    }
    RunResult { stdout, bad }
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = util::Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!(
            "usage: cargo xtask fidelity session-stats DIR [--json] [--include-unfinished] [--hero-lives] [--no-heroes] [--include-headless] [--top N]"
        );
        return Ok(0);
    }
    let as_json = a.flag("--json");
    let include_unfinished = a.flag("--include-unfinished");
    let hero_lives = a.flag("--hero-lives");
    let no_heroes = a.flag("--no-heroes");
    let include_headless = a.flag("--include-headless");
    let top = a.int("--top")?.unwrap_or(0).max(0) as usize;
    let pos = a.positional(1, "DIR")?;
    let res = run_summary(
        Path::new(&pos[0]),
        as_json,
        include_unfinished,
        hero_lives,
        no_heroes,
        include_headless,
        top,
    );
    print!("{}", res.stdout);
    for name in res.bad {
        eprintln!("skipped unreadable {name}");
    }
    Ok(0)
}
