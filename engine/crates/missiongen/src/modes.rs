//! BF2 mode-specific mission extractors (Space Assault, CTF, Hunt, world events)
//! split out of facts.rs to keep module sizes well below 1,500 lines.

use crate::build::{CtfFacts, CtfFlag, SpaceFacts, SpaceObjective, SpaceScripted, SpaceSystem};
use crate::facts::{facts_from_calls, MissionFacts};
use crate::lua50_calls::{
    callback_protos50, calls50, frigate_turrets50, kill_callbacks50, startup_trace50, ProtoTree,
    ANIMATION_VERBS, ARC_VERBS, BARRIER_VERBS, DEATH_REGION_VERBS,
};
use crate::ron_fmt::fmtf;
use crate::vm::{Call, Val};
use anyhow::{anyhow, bail, Result};
use std::collections::{BTreeMap, BTreeSet};

/// Filter deferred callback calls for ground CTF scripts.
pub fn ground_ctf_facts50(calls: &[Call], mission: &ProtoTree<'_>) -> Result<MissionFacts> {
    let callbacks = callback_protos50(mission);
    let filtered: Vec<Call> = calls
        .iter()
        .filter(|c| {
            !callbacks.contains(&c.proto_id)
                || !matches!(
                    c.name.as_str(),
                    "KillObject"
                        | "SetProperty"
                        | "SetObjectTeam"
                        | "AddDeathRegion"
                        | "RemoveRegion"
                )
        })
        .cloned()
        .collect();
    facts_from_calls(&filtered)
}

/// Filter deferred callback calls for Space scripts.
pub fn startup_mission_facts50(
    calls: &[Call],
    mission: &ProtoTree<'_>,
    common: Option<&ProtoTree<'_>>,
) -> Result<MissionFacts> {
    let mut callbacks = callback_protos50(mission);
    if let Some(c) = common {
        callbacks.extend(callback_protos50(c));
    }
    let filtered: Vec<Call> = calls
        .iter()
        .filter(|c| {
            !callbacks.contains(&c.proto_id)
                || !matches!(
                    c.name.as_str(),
                    "KillObject" | "SetProperty" | "SetObjectTeam"
                )
        })
        .cloned()
        .collect();
    facts_from_calls(&filtered)
}

/// Extract every world sublevel named in ReadDataFile calls (ground CTF).
pub fn map_sublevels50(calls: &[Call]) -> Vec<String> {
    let mut out = Vec::new();
    for c in calls {
        if c.name == "ReadDataFile" && c.args.len() >= 2 {
            if let Some(first) = c.args[0].as_str() {
                let lower = first.to_ascii_lowercase();
                if lower.ends_with(".lvl")
                    && first.contains('\\')
                    && !lower.contains("side")
                    && !lower.contains("sound")
                {
                    for v in &c.args[1..] {
                        if let Some(s) = v.as_str() {
                            if !out.iter().any(|existing| existing == s) {
                                out.push(s.to_owned());
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Validate ObjectiveTDM names teams 1 and 2 for BF2 Hunt missions.
pub fn hunt_facts(calls: &[Call]) -> Result<bool> {
    for c in calls {
        if c.name == "ObjectiveTDM:New" && c.args.len() > 1 {
            if let Some(tbl) = c.args[1].as_table() {
                let t = tbl.borrow();
                let att = t.get_str("teamATT").and_then(Val::as_int);
                let def = t.get_str("teamDEF").and_then(Val::as_int);
                let mut set = BTreeSet::new();
                if let Some(v) = att {
                    set.insert(v);
                }
                if let Some(v) = def {
                    set.insert(v);
                }
                if set.len() == 2 && set.contains(&1) && set.contains(&2) {
                    return Ok(true);
                }
                bail!("unsupported Hunt teams: {att:?}, {def:?}");
            }
        }
    }
    bail!("Hunt mission has no complete ObjectiveTDM declaration");
}

/// Extract ObjectiveOneFlagCTF parameters.
pub fn ctf_facts50(tree: &ProtoTree<'_>, hide_default: bool) -> Option<CtfFacts> {
    for c in startup_trace50(tree) {
        if c.name.starts_with("ObjectiveOneFlagCTF:New") && c.args.len() > 1 {
            if let Some(tbl) = c.args[1].as_table() {
                let t = tbl.borrow();
                let str_or = |k: &str, def: &str| -> String {
                    t.get_str(k).and_then(Val::as_str).unwrap_or(def).to_owned()
                };
                let opt_str = |k: &str| -> Option<String> {
                    t.get_str(k).map(|v| match v {
                        Val::Str(s) => s.clone(),
                        other => format!("{other}"),
                    })
                };
                let hide_cps = t
                    .get_str("hideCPs")
                    .map(Val::truthy)
                    .unwrap_or(hide_default);
                return Some(CtfFacts {
                    two_flag: false,
                    flag: str_or("flag", "cmn_flag"),
                    home_region: str_or("homeRegion", "home_1flag"),
                    capture_region_att: str_or("captureRegionATT", "Team1capture"),
                    capture_region_def: str_or("captureRegionDEF", "Team2capture"),
                    cap_region_dummy_att: opt_str("capRegionDummyObjectATT"),
                    cap_region_dummy_def: opt_str("capRegionDummyObjectDEF"),
                    hide_cps,
                    score_limit: 5,
                    score_limit_sides: None,
                    goal_weights: None,
                    timed_death_regions: Vec::new(),
                    flags: Vec::new(),
                });
            }
        }
    }
    None
}

/// Extract ObjectiveCTF (two-flag) parameters.
pub fn ctf2_facts50(calls: &[Call]) -> Option<CtfFacts> {
    let new_call = calls.iter().find(|c| {
        c.name == "ObjectiveCTF:New" && c.args.len() > 1 && c.args[1].as_table().is_some()
    })?;
    let mut geometry: BTreeMap<(String, String), String> = BTreeMap::new();
    for c in calls {
        if c.name == "SetProperty" && c.args.len() >= 3 {
            if let (Some(obj), Some(prop), Some(val)) =
                (c.args[0].as_str(), c.args[1].as_str(), c.args[2].as_str())
            {
                let pl = prop.to_ascii_lowercase();
                if pl == "geometryname" || pl == "carriedgeometryname" {
                    geometry.insert((obj.to_ascii_lowercase(), pl), val.to_owned());
                }
            }
        }
    }
    let mut flags = Vec::new();
    for c in calls {
        if c.name.ends_with(":AddFlag") && c.args.len() > 1 {
            if let Some(tbl) = c.args[1].as_table() {
                let t = tbl.borrow();
                let name = t.get_str("name").and_then(Val::as_str).unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let nl = name.to_ascii_lowercase();
                flags.push(CtfFlag {
                    name: name.to_owned(),
                    home_region: t
                        .get_str("homeRegion")
                        .and_then(Val::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    capture_region: t
                        .get_str("captureRegion")
                        .and_then(Val::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    geometry: geometry
                        .get(&(nl.clone(), "geometryname".to_owned()))
                        .cloned(),
                    carried_geometry: geometry
                        .get(&(nl, "carriedgeometryname".to_owned()))
                        .cloned(),
                });
            }
        }
    }
    if flags.len() < 2 {
        return None;
    }
    let t = new_call.args[1].as_table()?.borrow();
    let hide_cps = t.get_str("hideCPs").map(Val::truthy).unwrap_or(false);
    let cap_att = if flags[1].capture_region.is_empty() {
        flags[0].home_region.clone()
    } else {
        flags[1].capture_region.clone()
    };
    let cap_def = if flags[0].capture_region.is_empty() {
        flags[1].home_region.clone()
    } else {
        flags[0].capture_region.clone()
    };
    Some(CtfFacts {
        two_flag: true,
        flag: flags[0].name.clone(),
        home_region: flags[0].home_region.clone(),
        capture_region_att: cap_att,
        capture_region_def: cap_def,
        cap_region_dummy_att: None,
        cap_region_dummy_def: None,
        hide_cps,
        score_limit: 5,
        score_limit_sides: None,
        goal_weights: None,
        timed_death_regions: Vec::new(),
        flags,
    })
}

fn world_action50(c: &Call) -> Option<String> {
    let name = c.args.first().and_then(Val::as_str)?;
    if ANIMATION_VERBS.contains(&c.name.as_str()) {
        return Some(format!("{}(\"{name}\")", c.name));
    }
    if c.name == ARC_VERBS[0] || c.name == ARC_VERBS[1] {
        let flag = if c.name == ARC_VERBS[0] {
            "true"
        } else {
            "false"
        };
        return Some(format!("Arc(\"{name}\", {flag})"));
    }
    if c.name == BARRIER_VERBS[0] || c.name == BARRIER_VERBS[1] {
        let flag = if c.name == BARRIER_VERBS[0] {
            "true"
        } else {
            "false"
        };
        return Some(format!("Barrier(\"{name}\", {flag})"));
    }
    if c.name == "ScriptCB_SndPlaySound" {
        return Some(format!("Sound(\"{name}\")"));
    }
    if c.name == DEATH_REGION_VERBS[0] || c.name == DEATH_REGION_VERBS[1] {
        let flag = if c.name == DEATH_REGION_VERBS[0] {
            "true"
        } else {
            "false"
        };
        return Some(format!("DeathRegion(\"{name}\", {flag})"));
    }
    if c.name == "ShowMessageText" {
        let team = c
            .args
            .get(1)
            .and_then(Val::as_f64)
            .map(|v| v as i64)
            .unwrap_or(0);
        return Some(format!("Message(\"{name}\", {team})"));
    }
    if c.name == "SetProperty" && c.args.len() == 3 {
        if let (Some(key), Some(val)) = (c.args[1].as_str(), c.args[2].as_f64()) {
            return Some(format!(
                "SetProperty(\"{name}\", \"{key}\", \"{}\")",
                fmtf(val)
            ));
        }
    }
    None
}

fn ai_goals50(tree: &ProtoTree<'_>, mode: &str) -> Vec<String> {
    let mut globs = BTreeMap::new();
    let mut seq = Vec::new();
    calls50(tree, tree.root_id(), &mut globs, &[], true, &mut seq);
    let mut goals: Vec<(i64, String, f64, String)> = Vec::new();
    for c in seq {
        if c.name != "AddAIGoal" || c.args.len() < 3 {
            continue;
        }
        let (Some(team), Some(kind), Some(weight)) =
            (c.args[0].as_f64(), c.args[1].as_str(), c.args[2].as_f64())
        else {
            continue;
        };
        let target = if c.args.len() > 3 {
            match c.args[3].as_str() {
                Some(s) => s.to_owned(),
                None => continue,
            }
        } else {
            String::new()
        };
        goals.push((team as i64, kind.to_owned(), weight, target));
    }
    if !goals
        .iter()
        .any(|(_, k, _, _)| k.eq_ignore_ascii_case("destroy") || k.eq_ignore_ascii_case("defend"))
    {
        return Vec::new();
    }
    let mut all = Vec::new();
    if mode == "con" {
        all.push((1, "Conquest".to_owned(), 100.0, String::new()));
        all.push((2, "Conquest".to_owned(), 100.0, String::new()));
    }
    all.extend(goals);
    all.into_iter()
        .map(|(t, k, w, o)| format!("AiGoal({t}, \"{k}\", {}, \"{o}\")", fmtf(w)))
        .collect()
}

pub type WorldEvents = (
    Vec<String>,
    Vec<(String, Vec<String>)>,
    Vec<(String, Vec<String>)>,
);

/// Extract BF2 ground mission object kill/respawn callbacks and startup actions.
pub fn world_events50(tree: &ProtoTree<'_>, mode: &str) -> Option<WorldEvents> {
    let translate = |cb_id: usize| -> Option<Vec<String>> {
        let mut globs = BTreeMap::new();
        let mut seq = Vec::new();
        calls50(tree, cb_id, &mut globs, &[], false, &mut seq);
        let mut actions = Vec::with_capacity(seq.len());
        for c in &seq {
            actions.push(world_action50(c)?);
        }
        Some(actions)
    };

    let kills = kill_callbacks50(tree, "OnObjectKillName");
    let mut destroyed = Vec::new();
    let mut objects = Vec::new();
    for (name, cb) in &kills {
        let Some(actions) = translate(*cb) else {
            eprintln!("  world events: {name} kill handler not modelled, left out");
            continue;
        };
        if actions.is_empty() {
            continue;
        }
        destroyed.push((name.clone(), actions));
        objects.push(name.to_ascii_lowercase());
    }
    if destroyed.is_empty() {
        return None;
    }

    let respawns = kill_callbacks50(tree, "OnObjectRespawnName");
    let mut respawned = Vec::new();
    for (name, cb) in &respawns {
        if objects.iter().any(|o| o == &name.to_ascii_lowercase()) {
            if let Some(actions) = translate(*cb) {
                respawned.push((name.clone(), actions));
            }
        }
    }

    let mut anims = BTreeSet::new();
    for (_, cb) in kills.iter().chain(respawns.iter()) {
        let mut globs = BTreeMap::new();
        let mut seq = Vec::new();
        calls50(tree, *cb, &mut globs, &[], false, &mut seq);
        for c in seq {
            if ANIMATION_VERBS.contains(&c.name.as_str()) {
                if let Some(s) = c.args.first().and_then(Val::as_str) {
                    anims.insert(s.to_ascii_lowercase());
                }
            }
        }
    }

    let mut start = Vec::new();
    for c in startup_trace50(tree) {
        let Some(first) = c.args.first().and_then(Val::as_str) else {
            continue;
        };
        let health = c.name == "SetProperty"
            && c.args.len() == 3
            && objects.iter().any(|o| o == &first.to_ascii_lowercase())
            && c.args[1].as_str().is_some_and(|k| {
                k.eq_ignore_ascii_case("maxhealth") || k.eq_ignore_ascii_case("curhealth")
            });
        let anim = ANIMATION_VERBS.contains(&c.name.as_str())
            && anims.contains(&first.to_ascii_lowercase());
        if health || anim {
            if let Some(act) = world_action50(&c) {
                start.push(act);
            }
        }
    }
    start.extend(ai_goals50(tree, mode));
    Some((start, destroyed, respawned))
}

/// Parsed Space Assault templates from objectivespaceassault.luac and linkedshields.luac.
pub struct SpaceTemplates {
    pub template: Val,
    pub internal_pts: f64,
    pub max_shield: f64,
    pub add_shield: f64,
}

pub fn load_space_templates(
    osa_proto: &mungefs::lua50::Proto,
    linked_proto: &mungefs::lua50::Proto,
    donor_shields: bool,
) -> Result<SpaceTemplates> {
    let osa_tree = ProtoTree::build(osa_proto, 0);
    let mut globs = BTreeMap::new();
    let mut seq = Vec::new();
    calls50(
        &osa_tree,
        osa_tree.root_id(),
        &mut globs,
        &[],
        false,
        &mut seq,
    );
    let template = globs
        .get("gSpaceAssaultSystems_template")
        .cloned()
        .ok_or_else(|| anyhow!("objectivespaceassault missing gSpaceAssaultSystems_template"))?;
    let internal_pts = osa_proto
        .protos
        .get(3)
        .and_then(|p| {
            p.constants.iter().find_map(|k| match k {
                mungefs::lua50::LuaConst::Num(n) => Some(*n),
                _ => None,
            })
        })
        .ok_or_else(|| anyhow!("objectivespaceassault missing internal points constant"))?;

    let linked_tree = ProtoTree::build(linked_proto, 0);
    let mut lglobs = BTreeMap::new();
    let mut lseq = Vec::new();
    calls50(
        &linked_tree,
        linked_tree.root_id(),
        &mut lglobs,
        &[],
        false,
        &mut lseq,
    );
    let shield_tbl = lglobs
        .get("LinkedShields")
        .and_then(Val::as_table)
        .ok_or_else(|| anyhow!("linkedshields missing LinkedShields table"))?
        .borrow();
    let max_shield = shield_tbl
        .get_str("maxShield")
        .and_then(Val::as_f64)
        .unwrap_or(0.0);
    let mut add_shield = shield_tbl
        .get_str("addShield")
        .and_then(Val::as_f64)
        .unwrap_or(0.0);
    if donor_shields {
        // PS2 default is 1,000; PC and Xbox author 10,000.
        add_shield = 1000.0;
    }
    Ok(SpaceTemplates {
        template,
        internal_pts,
        max_shield,
        add_shield,
    })
}

fn val_str_list(v: &Val) -> Vec<String> {
    v.tbl_list()
        .into_iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

pub fn space_facts50(
    calls: &[Call],
    chunks: &[&ProtoTree<'_>],
    templates: &SpaceTemplates,
) -> Result<SpaceFacts> {
    let tmpl_tbl = templates
        .template
        .as_table()
        .ok_or_else(|| anyhow!("space template is not a table"))?;
    let mut out = SpaceFacts::default();

    for c in calls {
        let a = &c.args;
        if c.name.ends_with(":SetupAllCriticalSystems") && a.len() >= 3 {
            if let (Some(side_name), Some(spec_tbl)) = (a[1].as_str(), a[2].as_table()) {
                let tmpl = tmpl_tbl.borrow();
                let Some(points_tbl) = tmpl.get_str(side_name).and_then(Val::as_table) else {
                    bail!("unknown space side template: {side_name}");
                };
                let points = points_tbl.borrow();
                let spec = spec_tbl.borrow();
                let mut side = SpaceObjective {
                    side: side_name.to_owned(),
                    attacker: a.get(3).is_some_and(Val::truthy),
                    text: points
                        .get_str("objTxt")
                        .and_then(Val::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    fighters: points
                        .get_str("fighterTxt")
                        .and_then(Val::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    win_vo: points
                        .get_str("winVO")
                        .and_then(Val::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    lose_vo: points
                        .get_str("loseVO")
                        .and_then(Val::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    systems: Vec::new(),
                };
                for kind in [
                    "engines",
                    "lifesupport",
                    "bridge",
                    "comm",
                    "sensors",
                    "frigates",
                ] {
                    if let Some(kind_val) = spec.get_str(kind) {
                        if let Some(entry_tbl) = points.get_str(kind).and_then(Val::as_table) {
                            let entry = entry_tbl.borrow();
                            let pts =
                                entry.get_str("pts").and_then(Val::as_f64).unwrap_or(0.0) as i64;
                            let names = val_str_list(kind_val);
                            for name in &names {
                                out.critical.push((name.clone(), kind.to_owned(), pts));
                            }
                            side.systems.push(SpaceSystem {
                                kind: kind.to_owned(),
                                names,
                                text: entry
                                    .get_str("objTxt")
                                    .and_then(Val::as_str)
                                    .unwrap_or("")
                                    .to_owned(),
                                att_vo: entry
                                    .get_str("attVO")
                                    .and_then(Val::as_str)
                                    .unwrap_or("")
                                    .to_owned(),
                                def_vo: entry
                                    .get_str("defVO")
                                    .and_then(Val::as_str)
                                    .unwrap_or("")
                                    .to_owned(),
                                u: entry.get_str("u").and_then(Val::as_f64).unwrap_or(-1.0),
                                v: entry.get_str("v").and_then(Val::as_f64).unwrap_or(-1.0),
                            });
                        }
                    }
                }
                out.objectives.push(side);
                if let Some(int_val) = spec.get_str("internalSys") {
                    for name in val_str_list(int_val) {
                        out.critical.push((
                            name,
                            "internalSys".to_owned(),
                            templates.internal_pts as i64,
                        ));
                    }
                }
            }
        } else if c.name == "LinkedShields:New" && a.len() >= 2 {
            if let Some(tbl) = a[1].as_table() {
                let t = tbl.borrow();
                let objs = t.get_str("objs").map(val_str_list).unwrap_or_default();
                let mx = t
                    .get_str("maxShield")
                    .and_then(Val::as_f64)
                    .unwrap_or(templates.max_shield);
                let add = t
                    .get_str("addShield")
                    .and_then(Val::as_f64)
                    .unwrap_or(templates.add_shield);
                let ctrl = t
                    .get_str("controllerObject")
                    .and_then(Val::as_str)
                    .unwrap_or("")
                    .to_owned();
                out.shields.push((objs, mx, add, ctrl));
            }
        } else if c.name == "LinkedDestroyables:New" && a.len() >= 2 {
            if let Some(tbl) = a[1].as_table() {
                let t = tbl.borrow();
                if let Some(sets_val) = t.get_str("objectSets") {
                    let sets: Vec<Vec<String>> =
                        sets_val.tbl_list().iter().map(val_str_list).collect();
                    out.destroyables.push(sets);
                }
            }
        } else if c.name == "LinkedTurrets:New" && a.len() >= 2 {
            if let Some(tbl) = a[1].as_table() {
                let t = tbl.borrow();
                let team = t.get_str("team").and_then(Val::as_f64).unwrap_or(0.0) as i64;
                let mainframe = t
                    .get_str("mainframe")
                    .and_then(Val::as_str)
                    .unwrap_or("")
                    .to_owned();
                let turrets = t.get_str("turrets").map(val_str_list).unwrap_or_default();
                out.turrets.push((team, mainframe, turrets));
            }
        }
    }

    for tree in chunks {
        out.frigate_turrets.extend(frigate_turrets50(tree));
    }

    let mut groups: Vec<(usize, Vec<&Call>)> = Vec::new();
    for c in calls {
        if !matches!(
            c.name.as_str(),
            "ShowMessageText" | "BroadcastVoiceOver" | "EnableLockOn"
        ) {
            continue;
        }
        if groups.last().map(|g| g.0) != Some(c.proto_id) {
            groups.push((c.proto_id, Vec::new()));
        }
        groups.last_mut().unwrap().1.push(c);
    }

    let mut seen: BTreeMap<(usize, bool), usize> = BTreeMap::new();
    for (_, group) in groups {
        let texts: Vec<(String, i64)> = group
            .iter()
            .filter_map(|c| {
                if c.name == "ShowMessageText" && c.args.len() > 1 {
                    Some((
                        c.args[0].as_str()?.to_owned(),
                        c.args[1].as_f64()? as i64 - 1,
                    ))
                } else {
                    None
                }
            })
            .collect();
        let kind = if let Some((first_txt, _)) = texts.first() {
            if first_txt.contains(".shields.") {
                Some(0usize)
            } else if first_txt.contains(".mainframe.") {
                Some(1usize)
            } else {
                None
            }
        } else {
            None
        };
        let Some(kind) = kind else {
            continue;
        };
        let up = texts[0].0.ends_with(".up");
        let index = *seen.get(&(kind, up)).unwrap_or(&0);
        seen.insert((kind, up), index + 1);
        let vos: Vec<(String, i64)> = group
            .iter()
            .filter_map(|c| {
                if c.name == "BroadcastVoiceOver" && c.args.len() > 1 {
                    Some((
                        c.args[0].as_str()?.to_owned(),
                        c.args[1].as_f64()? as i64 - 1,
                    ))
                } else {
                    None
                }
            })
            .collect();
        let has_lock = group.iter().any(|c| c.name == "EnableLockOn");
        out.scripted.push(SpaceScripted {
            kind,
            index,
            up,
            texts,
            vos,
        });
        if kind == 0 && !up && has_lock {
            out.lock_shields.push(index);
        }
    }

    Ok(out)
}

pub fn space_links50(
    calls: &[Call],
    chunks: &[&ProtoTree<'_>],
    templates: &SpaceTemplates,
) -> Result<Option<SpaceFacts>> {
    let facts = space_facts50(calls, chunks, templates)?;
    if facts.turrets.is_empty() {
        return Ok(None);
    }
    Ok(Some(SpaceFacts {
        turrets: facts.turrets,
        scripted: facts.scripted.into_iter().filter(|e| e.kind == 1).collect(),
        links_only: true,
        ..SpaceFacts::default()
    }))
}
