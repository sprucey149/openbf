//! Mission facts folding, gameplay reference overlay, and BF2 mode extractors
//! (world events, Space Assault, CTF, Hunt) ported from scripts/gen_missions.py
//! and scripts/gameplay_missions.py.

use crate::census::is_unknown;
use crate::tables::normalize_faction;
use crate::vm::{Call, TableKey, Val};
use anyhow::{bail, Result};
use serde_json::Value;
use std::collections::BTreeMap;

/// Class roster entry: (class_name, min_count, optional_max_count).
pub type ClassEntry = (String, i64, Option<i64>);

/// Folded mission facts extracted from Lua calls or overlaid from a correction table.
#[derive(Debug, Clone, Default)]
pub struct MissionFacts {
    pub units: BTreeMap<i64, i64>,
    pub tickets: BTreeMap<i64, i64>,
    pub names: BTreeMap<i64, String>,
    pub classes: BTreeMap<i64, Vec<ClassEntry>>,
    pub death_regions: Vec<String>,
    pub attacking: Option<i64>,
    pub spawn: Option<(f64, f64)>,
    pub cps: Vec<(String, i64)>,
    pub posts: Vec<String>,
    pub killed: Vec<String>,
    pub layers: Vec<String>,
    pub numbots: Option<i64>,
    pub vo_bleed: Vec<(i64, i64, String, bool)>,
    pub vo_low: Vec<(i64, i64, String, f64, bool)>,
    pub vo_oob: Vec<(i64, String)>,
    pub mus_amb: Vec<(i64, f64, String, i64, bool)>,
    pub mus_vic: Vec<(i64, String)>,
    pub mus_def: Vec<(i64, String)>,
    pub sound: Vec<(String, String)>,
    pub shots: Vec<[f64; 7]>,
    pub ai_view: Option<f64>,
    pub ai_aggr: BTreeMap<i64, f64>,
    pub ai_snipe: Option<f64>,
    /// Insertion-ordered map of (cp_name, team) -> allow_capture.
    pub ai_capture: Vec<((String, i64), bool)>,
    pub ai_damage: Vec<(String, f64)>,
    pub fly: Option<f64>,
    pub fly_ai_max: Option<f64>,
    pub fly_ai_min: Option<f64>,
    pub fly_min: Option<f64>,
    pub ground_flyer_map: bool,
    pub landing_regions: Vec<String>,
    pub particle_lod_bias: Option<f64>,
    pub bird_count: usize,
    pub bird_types: BTreeMap<usize, (f64, String)>,
    pub heroes: BTreeMap<i64, String>,
    pub class_load_order: Vec<(String, String)>,
    pub local_team_relations: Vec<(i64, i64, bool)>,
    pub objectives: Vec<(i64, String)>,
    pub allow_ai_spawn: BTreeMap<i64, bool>,
    pub class_whitelist: BTreeMap<i64, Vec<String>>,
}

fn set_ai_capture(list: &mut Vec<((String, i64), bool)>, key: (String, i64), val: bool) {
    if let Some((_, slot)) = list.iter_mut().find(|(k, _)| k == &key) {
        *slot = val;
    } else {
        list.push((key, val));
    }
}

fn parse_sound_rdf(arg: &str) -> Option<(String, String)> {
    // Matches `(?i)sound\\(\w+)\.lvl;(\w+)$` where \w is ASCII word chars.
    let lower = arg.to_ascii_lowercase();
    let rest = lower.strip_prefix("sound\\")?;
    let (lvl_part, sub) = rest.split_once(';')?;
    let lvl = lvl_part.strip_suffix(".lvl")?;
    let is_word =
        |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if is_word(lvl) && is_word(sub) {
        Some((lvl.to_owned(), sub.to_owned()))
    } else {
        None
    }
}

/// Fold a reconstructed call sequence into MissionFacts (gen_missions.facts_from_calls).
pub fn facts_from_calls(seq: &[Call]) -> Result<MissionFacts> {
    let mut d = MissionFacts::default();

    for c in seq {
        let a = &c.args;
        match c.name.as_str() {
            "SetHeroClass" if a.len() >= 2 => {
                if let (Some(t), Some(name)) = (a[0].as_int(), a[1].as_str()) {
                    d.heroes.insert(t, name.to_owned());
                }
            }
            "SetNumBirdTypes" if !a.is_empty() => {
                if let Some(n) = a[0].as_int() {
                    d.bird_count = n.clamp(0, 3) as usize;
                }
            }
            "SetBirdType" if a.len() >= 3 => {
                if let (Some(idx), Some(size), Some(name)) =
                    (a[0].as_int(), a[1].as_f64(), a[2].as_str())
                {
                    if idx >= 0 {
                        d.bird_types.insert(idx as usize, (size, name.to_owned()));
                    }
                }
            }
            "SetTeamName" if a.len() >= 2 => {
                if let (Some(t), Some(name)) = (a[0].as_int(), a[1].as_str()) {
                    if t != 0 {
                        d.names.insert(t, normalize_faction(name));
                    }
                }
            }
            "SetUnitCount" if a.len() >= 2 => {
                if let (Some(t), Some(n)) = (a[0].as_int(), a[1].as_int()) {
                    if t != 0 {
                        d.units.insert(t, n);
                    }
                }
            }
            "SetTeamAsFriend" | "SetTeamAsEnemy" if a.len() >= 2 => {
                if let (Some(src), Some(tgt)) = (a[0].as_int(), a[1].as_int()) {
                    if (1..256).contains(&src) && (1..256).contains(&tgt) && src.max(tgt) >= 3 {
                        d.local_team_relations
                            .push((src, tgt, c.name == "SetTeamAsFriend"));
                    }
                }
            }
            "SetReinforcementCount" if a.len() >= 2 => {
                if let (Some(t), Some(n)) = (a[0].as_int(), a[1].as_int()) {
                    if t != 0 {
                        d.tickets.insert(t, n);
                    }
                }
            }
            "AddUnitClass" if a.len() >= 2 => {
                if let (Some(t), Some(cls)) = (a[0].as_int(), a[1].as_str()) {
                    if t != 0 {
                        let n = a.get(2).and_then(Val::as_int).unwrap_or(1);
                        let mx = a.get(3).and_then(Val::as_int);
                        d.classes
                            .entry(t)
                            .or_default()
                            .push((cls.to_owned(), n, mx));
                    }
                }
            }
            "SetupTeams" if !a.is_empty() => {
                if let Some(root_tbl) = a[0].as_table() {
                    for (key, side_val) in root_tbl.borrow().iter() {
                        let Some(side_tbl) = side_val.as_table() else {
                            continue;
                        };
                        let side = side_tbl.borrow();
                        let Some(t) = side.get_str("team").and_then(Val::as_int) else {
                            continue;
                        };
                        if t == 0 {
                            continue;
                        }
                        let key_str = match key {
                            TableKey::Str(s) => s.clone(),
                            TableKey::Num(n) => format!("{n}"),
                        };
                        d.names.insert(t, normalize_faction(&key_str));
                        if let Some(u) = side.get_str("units").and_then(Val::as_int) {
                            d.units.insert(t, u);
                        }
                        if let Some(rf) = side.get_str("reinforcements").and_then(Val::as_int) {
                            d.tickets.insert(t, rf);
                        }
                        for (slot, ent) in side.iter() {
                            if let TableKey::Str(s) = slot {
                                if s.trim().eq_ignore_ascii_case("hero") {
                                    continue;
                                }
                            }
                            if let Some(ent_tbl) = ent.as_table() {
                                let ent_ref = ent_tbl.borrow();
                                if let Some(cls) = ent_ref.get_num(1.0).and_then(Val::as_str) {
                                    let mn =
                                        ent_ref.get_num(2.0).and_then(Val::as_int).unwrap_or(1);
                                    let mx = ent_ref.get_num(3.0).and_then(Val::as_int);
                                    d.classes
                                        .entry(t)
                                        .or_default()
                                        .push((cls.to_owned(), mn, mx));
                                }
                            }
                        }
                    }
                }
            }
            "SetSpawnDelay" if a.len() >= 2 => {
                if let (Some(x), Some(y)) = (a[0].as_f64(), a[1].as_f64()) {
                    d.spawn = Some((x, y));
                }
            }
            "SetAttackingTeam" if !a.is_empty() => {
                d.attacking = a[0].as_int();
            }
            "AddDeathRegion" if !a.is_empty() => {
                if let Some(s) = a[0].as_str() {
                    d.death_regions.push(s.to_owned());
                }
            }
            "SetMaxPlayerFlyHeight" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.fly = Some(v);
                }
            }
            "SetMinPlayerFlyHeight" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.fly_min = Some(v);
                }
            }
            "SetMaxFlyHeight" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.fly_ai_max = Some(v);
                }
            }
            "SetMinFlyHeight" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.fly_ai_min = Some(v);
                }
            }
            "AddLandingRegion" if !a.is_empty() => {
                if let Some(s) = a[0].as_str() {
                    d.landing_regions.push(s.to_owned());
                }
            }
            "SetGroundFlyerMap" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.ground_flyer_map = v != 0.0;
                }
            }
            "SetParticleLODBias" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.particle_lod_bias = Some(v);
                }
            }
            "ScriptCB_SetNumBots" if !a.is_empty() => {
                if let Some(n) = a[0].as_int() {
                    d.numbots = Some(n);
                }
            }
            "SetProperty" if a.len() >= 3 => {
                if let (Some(obj), Some(prop)) = (a[0].as_str(), a[1].as_str()) {
                    if prop.eq_ignore_ascii_case("team") {
                        let t = match &a[2] {
                            Val::Str(s) => s.trim().parse::<i64>().ok(),
                            other => other.as_int(),
                        };
                        if let Some(t) = t {
                            d.cps.push((obj.to_owned(), t));
                        }
                    }
                }
            }
            "SetObjectTeam" if a.len() >= 2 => {
                if let (Some(obj), Some(t)) = (a[0].as_str(), a[1].as_int()) {
                    d.cps.push((obj.to_owned(), t));
                }
            }
            "CommandPost:New" if a.len() >= 2 => {
                if let Some(tbl) = a[1].as_table() {
                    if let Some(name) = tbl.borrow().get_str("name").and_then(Val::as_str) {
                        d.posts.push(name.to_owned());
                    }
                }
            }
            "KillObject" if !a.is_empty() => {
                if let Some(s) = a[0].as_str() {
                    d.killed.push(s.to_owned());
                }
            }
            "SetAIViewMultiplier" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.ai_view = Some(v);
                }
            }
            "SetTeamAggressiveness" if a.len() >= 2 => {
                if let (Some(t), Some(v)) = (a[0].as_int(), a[1].as_f64()) {
                    if t != 0 {
                        d.ai_aggr.insert(t, v);
                    }
                }
            }
            "AISnipeSuitabilityDist" if !a.is_empty() => {
                if let Some(v) = a[0].as_f64() {
                    d.ai_snipe = Some(v);
                }
            }
            "AICanCaptureCP" if a.len() >= 3 => {
                if let (Some(cp), Some(t), Some(allow)) =
                    (a[0].as_str(), a[1].as_int(), a[2].as_bool())
                {
                    if t != 0 {
                        set_ai_capture(&mut d.ai_capture, (cp.to_owned(), t), allow);
                    }
                }
            }
            "SetAIDamageThreshold" if a.len() >= 2 => {
                if let (Some(name), Some(v)) = (a[0].as_str(), a[1].as_f64()) {
                    d.ai_damage.push((name.to_owned(), v));
                }
            }
            "SetBleedingVoiceOver" if a.len() >= 3 => {
                if let (Some(l), Some(t), Some(line)) =
                    (a[0].as_int(), a[1].as_int(), a[2].as_str())
                {
                    if l != 0 && t != 0 {
                        let flag = a.get(3).is_some_and(Val::truthy);
                        d.vo_bleed.push((l, t, line.to_owned(), flag));
                    }
                }
            }
            "SetLowReinforcementsVoiceOver" if a.len() >= 4 => {
                if let (Some(l), Some(t), Some(line), Some(x)) =
                    (a[0].as_int(), a[1].as_int(), a[2].as_str(), a[3].as_f64())
                {
                    if l != 0 && t != 0 {
                        let flag = a.get(4).is_some_and(Val::truthy);
                        d.vo_low.push((l, t, line.to_owned(), x, flag));
                    }
                }
            }
            "SetOutOfBoundsVoiceOver" if a.len() >= 2 => {
                if let (Some(t), Some(line)) = (a[0].as_int(), a[1].as_str()) {
                    if t != 0 {
                        d.vo_oob.push((t, line.to_owned()));
                    }
                }
            }
            "AddMissionObjective" if a.len() >= 3 => {
                if let (Some(t), Some(key)) = (a[0].as_int(), a[2].as_str()) {
                    if t != 0 {
                        d.objectives.push((t, key.to_owned()));
                    }
                }
            }
            "SetAmbientMusic" if a.len() >= 4 => {
                if let (Some(t), Some(x), Some(name), Some(st)) =
                    (a[0].as_int(), a[1].as_f64(), a[2].as_str(), a[3].as_int())
                {
                    if t != 0 {
                        let flag = a.get(4).is_some_and(Val::truthy);
                        d.mus_amb.push((t, x, name.to_owned(), st, flag));
                    }
                }
            }
            "SetVictoryMusic" | "SetDefeatMusic" if a.len() >= 2 => {
                if let (Some(t), Some(name)) = (a[0].as_int(), a[1].as_str()) {
                    if t != 0 {
                        if c.name == "SetVictoryMusic" {
                            d.mus_vic.push((t, name.to_owned()));
                        } else {
                            d.mus_def.push((t, name.to_owned()));
                        }
                    }
                }
            }
            "AddCameraShot" if a.len() >= 7 => {
                if d.shots.len() < 16 {
                    let nums: Option<Vec<f64>> = a[..7].iter().map(Val::as_f64).collect();
                    if let Some(v) = nums {
                        d.shots.push([v[0], v[1], v[2], v[3], v[4], v[5], v[6]]);
                    }
                }
            }
            "ReadDataFile" if !a.is_empty() => {
                if let Some(first) = a[0].as_str() {
                    let lower = first.to_ascii_lowercase();
                    if lower.starts_with("side\\") {
                        let filename = first.rsplit('\\').next().unwrap_or(first);
                        if !filename.to_ascii_lowercase().ends_with(".lvl") {
                            bail!("unsupported SIDE filename: {first:?}");
                        }
                        let side = &filename[..filename.len() - 4];
                        for v in &a[1..] {
                            if let Some(req) = v.as_str() {
                                d.class_load_order.push((side.to_owned(), req.to_owned()));
                            }
                        }
                    } else if let Some(pair) = parse_sound_rdf(first) {
                        d.sound.push(pair);
                    } else if a.len() >= 2
                        && lower.ends_with(".lvl")
                        && first.contains('\\')
                        && !lower.contains("side")
                        && !lower.contains("sound")
                    {
                        if let Some(layer) = a[1].as_str() {
                            d.layers.push(layer.to_owned());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    Ok(d)
}

fn json_i64(val: &Value) -> Option<i64> {
    if let Some(i) = val.as_i64() {
        Some(i)
    } else {
        val.as_f64()
            .filter(|n| n.is_finite() && n.fract() == 0.0)
            .map(|n| n as i64)
    }
}

/// Overlay canonical PS2 facts from a correction JSON record onto `base`,
/// matching gameplay_missions.overlay.
pub fn overlay_facts(
    base: &MissionFacts,
    target: &Value,
    require_complete: bool,
    context: &str,
    skip_killed: bool,
) -> Result<MissionFacts> {
    let Some(map) = target.as_object() else {
        bail!("{context}: PS2 mission declarations are unmeasured");
    };
    if require_complete {
        for field in ["units", "tickets", "names", "classes"] {
            let Some(val) = map.get(field) else {
                bail!(
                    "{context}: canonical {field} is unmeasured; a PS2 mission source is still required"
                );
            };
            if is_unknown(val) {
                bail!(
                    "{context}: canonical {field} is unmeasured; a PS2 mission source is still required"
                );
            }
            let Some(obj) = val.as_object() else {
                bail!("{context}: canonical {field} omits a playable team");
            };
            if !obj.contains_key("1") || !obj.contains_key("2") {
                bail!("{context}: canonical {field} omits a playable team");
            }
        }
    }

    let mut out = base.clone();
    for (field, val) in map {
        if skip_killed && field == "killed" {
            continue;
        }
        if is_unknown(val) {
            continue;
        }
        match field.as_str() {
            "units" => {
                out.units.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        if let (Ok(t), Some(n)) = (k.parse::<i64>(), json_i64(v)) {
                            out.units.insert(t, n);
                        }
                    }
                }
            }
            "tickets" => {
                out.tickets.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        if let (Ok(t), Some(n)) = (k.parse::<i64>(), json_i64(v)) {
                            out.tickets.insert(t, n);
                        }
                    }
                }
            }
            "names" => {
                out.names.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        if let (Ok(t), Some(s)) = (k.parse::<i64>(), v.as_str()) {
                            out.names.insert(t, s.to_owned());
                        }
                    }
                }
            }
            "classes" => {
                out.classes.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        let Ok(t) = k.parse::<i64>() else {
                            continue;
                        };
                        let mut rows = Vec::new();
                        if let Some(arr) = v.as_array() {
                            for row in arr {
                                if let Some(items) = row.as_array() {
                                    let name = items
                                        .first()
                                        .and_then(Value::as_str)
                                        .unwrap_or_default()
                                        .to_owned();
                                    let mn = items.get(1).and_then(json_i64).unwrap_or(1);
                                    let mx = items.get(2).and_then(json_i64);
                                    rows.push((name, mn, mx));
                                }
                            }
                        }
                        out.classes.insert(t, rows);
                    }
                }
            }
            "heroes" => {
                out.heroes.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        if let (Ok(t), Some(s)) = (k.parse::<i64>(), v.as_str()) {
                            out.heroes.insert(t, s.to_owned());
                        }
                    }
                }
            }
            "ai_aggr" => {
                out.ai_aggr.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        if let (Ok(t), Some(n)) = (k.parse::<i64>(), v.as_f64()) {
                            out.ai_aggr.insert(t, n);
                        }
                    }
                }
            }
            "bird_types" => {
                out.bird_types.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        let Ok(idx) = k.parse::<usize>() else {
                            continue;
                        };
                        if let Some(arr) = v.as_array() {
                            if arr.len() >= 2 {
                                if let (Some(sz), Some(name)) = (arr[0].as_f64(), arr[1].as_str()) {
                                    out.bird_types.insert(idx, (sz, name.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            "bird_count" => {
                let Some(n) = val.as_f64() else {
                    bail!("{context}: invalid canonical bird count");
                };
                if n < 0.0 || n.fract() != 0.0 {
                    bail!("{context}: invalid canonical bird count");
                }
                out.bird_count = n as usize;
            }
            "ai_capture" => {
                out.ai_capture.clear();
                if let Some(obj) = val.as_object() {
                    for (k, v) in obj {
                        if let (Some((cp, ts)), Some(b)) = (k.rsplit_once('/'), v.as_bool()) {
                            if let Ok(t) = ts.parse::<i64>() {
                                set_ai_capture(&mut out.ai_capture, (cp.to_owned(), t), b);
                            }
                        }
                    }
                }
            }
            "ai_damage" => {
                out.ai_damage.clear();
                if let Some(arr) = val.as_array() {
                    for item in arr {
                        if let Some(pair) = item.as_array() {
                            if pair.len() >= 2 {
                                if let (Some(n), Some(v)) = (pair[0].as_str(), pair[1].as_f64()) {
                                    out.ai_damage.push((n.to_owned(), v));
                                }
                            }
                        }
                    }
                }
            }
            "ai_snipe" => out.ai_snipe = val.as_f64(),
            "ai_view" => out.ai_view = val.as_f64(),
            "attacking" => out.attacking = json_i64(val),
            "class_load_order" => {
                out.class_load_order.clear();
                if let Some(arr) = val.as_array() {
                    for item in arr {
                        if let Some(pair) = item.as_array() {
                            if pair.len() >= 2 {
                                if let (Some(s), Some(r)) = (pair[0].as_str(), pair[1].as_str()) {
                                    out.class_load_order.push((s.to_owned(), r.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            "cps" => {
                out.cps.clear();
                if let Some(arr) = val.as_array() {
                    for item in arr {
                        if let Some(pair) = item.as_array() {
                            if pair.len() >= 2 {
                                if let (Some(n), Some(t)) = (pair[0].as_str(), json_i64(&pair[1])) {
                                    out.cps.push((n.to_owned(), t));
                                }
                            }
                        }
                    }
                }
            }
            "death_regions" => {
                out.death_regions = json_str_vec(val);
            }
            "posts" => {
                out.posts = json_str_vec(val);
            }
            "killed" => {
                out.killed = json_str_vec(val);
            }
            "layers" => {
                out.layers = json_str_vec(val);
            }
            "landing_regions" => {
                out.landing_regions = json_str_vec(val);
            }
            "fly" => out.fly = val.as_f64(),
            "fly_min" => out.fly_min = val.as_f64(),
            "fly_ai_max" => out.fly_ai_max = val.as_f64(),
            "fly_ai_min" => out.fly_ai_min = val.as_f64(),
            "ground_flyer_map" => {
                if let Some(b) = val.as_bool() {
                    out.ground_flyer_map = b;
                }
            }
            "particle_lod_bias" => out.particle_lod_bias = val.as_f64(),
            "numbots" => out.numbots = json_i64(val),
            "spawn" => {
                out.spawn = val.as_array().and_then(|arr| {
                    if arr.len() >= 2 {
                        Some((arr[0].as_f64()?, arr[1].as_f64()?))
                    } else {
                        None
                    }
                });
            }
            "shots" => {
                out.shots.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(nums) = row.as_array() {
                            if nums.len() >= 7 {
                                let vals: Option<Vec<f64>> =
                                    nums[..7].iter().map(Value::as_f64).collect();
                                if let Some(v) = vals {
                                    out.shots.push([v[0], v[1], v[2], v[3], v[4], v[5], v[6]]);
                                }
                            }
                        }
                    }
                }
            }
            "local_team_relations" => {
                out.local_team_relations.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 3 {
                                if let (Some(s), Some(t), Some(f)) =
                                    (json_i64(&items[0]), json_i64(&items[1]), items[2].as_bool())
                                {
                                    out.local_team_relations.push((s, t, f));
                                }
                            }
                        }
                    }
                }
            }
            "vo_bleed" => {
                out.vo_bleed.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 4 {
                                if let (Some(l), Some(t), Some(n), Some(f)) = (
                                    json_i64(&items[0]),
                                    json_i64(&items[1]),
                                    items[2].as_str(),
                                    items[3].as_bool(),
                                ) {
                                    out.vo_bleed.push((l, t, n.to_owned(), f));
                                }
                            }
                        }
                    }
                }
            }
            "vo_low" => {
                out.vo_low.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 5 {
                                if let (Some(l), Some(t), Some(n), Some(x), Some(f)) = (
                                    json_i64(&items[0]),
                                    json_i64(&items[1]),
                                    items[2].as_str(),
                                    items[3].as_f64(),
                                    items[4].as_bool(),
                                ) {
                                    out.vo_low.push((l, t, n.to_owned(), x, f));
                                }
                            }
                        }
                    }
                }
            }
            "vo_oob" => {
                out.vo_oob.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 2 {
                                if let (Some(t), Some(n)) = (json_i64(&items[0]), items[1].as_str())
                                {
                                    out.vo_oob.push((t, n.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            "mus_amb" => {
                out.mus_amb.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 5 {
                                if let (Some(t), Some(x), Some(n), Some(st), Some(f)) = (
                                    json_i64(&items[0]),
                                    items[1].as_f64(),
                                    items[2].as_str(),
                                    json_i64(&items[3]),
                                    items[4].as_bool(),
                                ) {
                                    out.mus_amb.push((t, x, n.to_owned(), st, f));
                                }
                            }
                        }
                    }
                }
            }
            "mus_vic" => {
                out.mus_vic.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 2 {
                                if let (Some(t), Some(n)) = (json_i64(&items[0]), items[1].as_str())
                                {
                                    out.mus_vic.push((t, n.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            "mus_def" => {
                out.mus_def.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 2 {
                                if let (Some(t), Some(n)) = (json_i64(&items[0]), items[1].as_str())
                                {
                                    out.mus_def.push((t, n.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            "sound" => {
                out.sound.clear();
                if let Some(arr) = val.as_array() {
                    for row in arr {
                        if let Some(items) = row.as_array() {
                            if items.len() >= 2 {
                                if let (Some(a), Some(b)) = (items[0].as_str(), items[1].as_str()) {
                                    out.sound.push((a.to_owned(), b.to_owned()));
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn json_str_vec(val: &Value) -> Vec<String> {
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}
