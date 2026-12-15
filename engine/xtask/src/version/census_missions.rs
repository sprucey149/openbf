//! Mission Lua bytecode fact extraction for version census.

use super::{name_re, safe_str, safe_val};
use crate::version::py_json::{py_float_repr, PyJson};
use anyhow::{bail, Result};
use missiongen::facts::facts_from_calls;
use missiongen::lua40::{calls40, undump40, Op40, Proto40};
use missiongen::lua50_calls::{calls50_isolated, global_functions50, ProtoTree};
use missiongen::vm::{Call, Val};
use mungefs::lua50::{undump as undump50, Proto as Proto50};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub struct LuaHeader {
    pub version: String,
    pub endian: Option<u8>,
    pub sizeof_int: Option<u8>,
    pub sizeof_size_t: Option<u8>,
    pub sizeof_instr: Option<u8>,
    pub sizeof_number: Option<u8>,
    pub error: Option<&'static str>,
}

pub fn parse_lua_header(body: &[u8]) -> Option<LuaHeader> {
    if body.len() < 4 || &body[..4] != b"\x1bLua" {
        return None;
    }
    let truncated = |version: &str| LuaHeader {
        version: version.into(),
        endian: None,
        sizeof_int: None,
        sizeof_size_t: None,
        sizeof_instr: None,
        sizeof_number: None,
        error: Some("truncated header"),
    };
    if body.len() < 5 {
        return Some(truncated("unknown"));
    }
    match body[4] {
        0x40 => {
            if body.len() < 13 {
                return Some(truncated("4.0"));
            }
            let snum = body[12];
            let num_len = if snum == 4 { 4 } else { 8 };
            if body.len() < 13 + num_len {
                return Some(truncated("4.0"));
            }
            Some(LuaHeader {
                version: "4.0".into(),
                endian: Some(body[5]),
                sizeof_int: Some(body[6]),
                sizeof_size_t: Some(body[7]),
                sizeof_instr: Some(body[8]),
                sizeof_number: Some(snum),
                error: None,
            })
        }
        0x50 => {
            if body.len() < 14 {
                return Some(truncated("5.0"));
            }
            let snum = body[13];
            let num_len = if snum == 4 { 4 } else { 8 };
            if body.len() < 14 + num_len {
                return Some(truncated("5.0"));
            }
            Some(LuaHeader {
                version: "5.0".into(),
                endian: Some(body[5]),
                sizeof_int: Some(body[6]),
                sizeof_size_t: Some(body[7]),
                sizeof_instr: Some(body[8]),
                sizeof_number: Some(snum),
                error: None,
            })
        }
        ver => Some(LuaHeader {
            version: format!("0x{ver:02X}?"),
            endian: None,
            sizeof_int: None,
            sizeof_size_t: None,
            sizeof_instr: None,
            sizeof_number: None,
            error: None,
        }),
    }
}

fn val_has_unknown(val: &Val) -> bool {
    match val {
        Val::Unknown(_) | Val::Closure(_) => true,
        Val::Table(t) => t.borrow().entries.iter().any(|(_, v)| val_has_unknown(v)),
        _ => false,
    }
}

fn count_unknown_args(calls: &[Call]) -> i64 {
    calls
        .iter()
        .flat_map(|c| c.args.iter())
        .filter(|v| val_has_unknown(v))
        .count() as i64
}

fn branches40(p: &Proto40) -> bool {
    p.code.iter().any(|&ins| {
        matches!(
            Op40::from_u32(ins),
            Ok(Op40::JmpNe
                | Op40::JmpEq
                | Op40::JmpLt
                | Op40::JmpLe
                | Op40::JmpGt
                | Op40::JmpGe
                | Op40::JmpT
                | Op40::JmpF
                | Op40::JmpOnT
                | Op40::JmpOnF
                | Op40::Jmp
                | Op40::ForPrep
                | Op40::ForLoop
                | Op40::LForPrep
                | Op40::LForLoop)
        )
    })
}

fn branches50(p: &Proto50) -> bool {
    // Lua 5.0 opcodes: JMP=20, EQ=21, LT=22, LE=23, TEST=24, FORLOOP=28, TFORLOOP=29, TFORPREP=30.
    p.code
        .iter()
        .any(|&ins| matches!(ins & 0x3f, 20 | 21 | 22 | 23 | 24 | 28 | 29 | 30))
}

pub(super) type ProtoMeta = (
    BTreeMap<usize, Vec<i64>>,
    BTreeMap<usize, bool>,
    BTreeMap<usize, String>,
);

pub type MissionFactsOut = (BTreeMap<String, PyJson>, i64, String, Vec<PyJson>);

pub(super) fn build_proto40_meta(root: &Proto40) -> ProtoMeta {
    let mut paths = BTreeMap::new();
    let mut br = BTreeMap::new();
    let mut direct_child_ids = Vec::new();
    fn visit(
        p: &Proto40,
        path: &[i64],
        next_id: &mut usize,
        paths: &mut BTreeMap<usize, Vec<i64>>,
        br: &mut BTreeMap<usize, bool>,
        root_children: &mut Option<&mut Vec<usize>>,
    ) {
        let id = *next_id;
        *next_id += 1;
        paths.insert(id, path.to_vec());
        br.insert(id, branches40(p));
        let is_root = path.is_empty();
        for (i, child) in p.protos.iter().enumerate() {
            if is_root {
                if let Some(rc) = root_children.as_mut() {
                    rc.push(*next_id);
                }
            }
            let mut sub = path.to_vec();
            sub.push(i as i64);
            visit(child, &sub, next_id, paths, br, &mut None);
        }
    }
    let mut next_id = 0usize;
    visit(
        root,
        &[],
        &mut next_id,
        &mut paths,
        &mut br,
        &mut Some(&mut direct_child_ids),
    );
    let mut named = BTreeMap::new();
    let mut closure: Option<usize> = None;
    for &ins in &root.code {
        let Ok(op) = Op40::from_u32(ins) else {
            continue;
        };
        let u = ((ins >> 6) & ((1 << 26) - 1)) as usize;
        let a = ((ins >> 15) & 0x1_FFFF) as usize;
        if op == Op40::Closure {
            closure = direct_child_ids.get(a).copied();
        } else if op == Op40::SetGlobal {
            if let Some(cid) = closure.take() {
                if let Some(Some(s)) = root.kstr.get(u) {
                    named.insert(cid, s.clone());
                }
            }
        }
    }
    (paths, br, named)
}

pub(super) fn build_proto50_meta(tree: &ProtoTree<'_>) -> ProtoMeta {
    let mut paths = BTreeMap::new();
    let mut br = BTreeMap::new();
    fn visit(
        tree: &ProtoTree<'_>,
        id: usize,
        path: &[i64],
        paths: &mut BTreeMap<usize, Vec<i64>>,
        br: &mut BTreeMap<usize, bool>,
    ) {
        paths.insert(id, path.to_vec());
        br.insert(id, branches50(tree.proto(id)));
        for (i, &cid) in tree.child_ids(id).iter().enumerate() {
            let mut sub = path.to_vec();
            sub.push(i as i64);
            visit(tree, cid, &sub, paths, br);
        }
    }
    visit(tree, tree.root_id(), &[], &mut paths, &mut br);
    let mut named = BTreeMap::new();
    for (name, pid) in global_functions50(tree) {
        named.insert(pid, name);
    }
    (paths, br, named)
}

const FACT_SOURCES: &[(&str, &[&str])] = &[
    ("units", &["SetUnitCount", "SetupTeams"]),
    ("tickets", &["SetReinforcementCount", "SetupTeams"]),
    ("names", &["SetTeamName", "SetupTeams"]),
    ("classes", &["AddUnitClass", "SetupTeams"]),
    ("death_regions", &["AddDeathRegion"]),
    ("attacking", &["SetAttackingTeam"]),
    ("spawn", &["SetSpawnDelay"]),
    ("cps", &["SetProperty", "SetObjectTeam"]),
    ("posts", &["CommandPost:New"]),
    ("killed", &["KillObject"]),
    ("layers", &["ReadDataFile"]),
    ("numbots", &["ScriptCB_SetNumBots"]),
    ("ai_view", &["SetAIViewMultiplier"]),
    ("ai_aggr", &["SetTeamAggressiveness"]),
    ("ai_snipe", &["AISnipeSuitabilityDist"]),
    ("ai_capture", &["AICanCaptureCP"]),
    ("ai_damage", &["SetAIDamageThreshold"]),
    ("fly", &["SetMaxPlayerFlyHeight"]),
    ("bird_count", &["SetNumBirdTypes"]),
    ("bird_types", &["SetBirdType"]),
    ("heroes", &["SetHeroClass"]),
    ("class_load_order", &["ReadDataFile"]),
    (
        "local_team_relations",
        &["SetTeamAsFriend", "SetTeamAsEnemy"],
    ),
];

pub(super) fn mission_facts_from_parsed(
    version: String,
    calls: &[Call],
    root_id: usize,
    proto_paths: &BTreeMap<usize, Vec<i64>>,
    proto_branches: &BTreeMap<usize, bool>,
    named: &BTreeMap<usize, String>,
) -> Result<MissionFactsOut> {
    let verbs: BTreeSet<&str> = FACT_SOURCES
        .iter()
        .flat_map(|(_, vs)| vs.iter().copied())
        .collect();
    let root_branches = *proto_branches.get(&root_id).unwrap_or(&false);

    let mut declarations = Vec::new();
    let mut linear = Vec::new();
    let mut ambiguous: BTreeSet<String> = BTreeSet::new();

    for call in calls {
        if !verbs.contains(call.name.as_str()) {
            continue;
        }
        let has_branches = *proto_branches.get(&call.proto_id).unwrap_or(&false);
        let function = named
            .get(&call.proto_id)
            .map(String::as_str)
            .unwrap_or("anonymous");
        let path_arr = proto_paths
            .get(&call.proto_id)
            .map(|p| p.iter().map(|&x| PyJson::Int(x)).collect())
            .unwrap_or_default();
        declarations.push(PyJson::obj([
            ("prototype", PyJson::Arr(path_arr)),
            ("function", PyJson::Str(function.to_string())),
            ("verb", PyJson::Str(call.name.clone())),
            (
                "arguments",
                PyJson::Arr(call.args.iter().map(safe_val).collect()),
            ),
            (
                "control_flow",
                PyJson::Str(if has_branches { "NM" } else { "linear" }.into()),
            ),
        ]));
        if function == "ScriptInit" || function == "ScriptPostLoad" {
            if has_branches || root_branches || function != "ScriptInit" {
                ambiguous.insert(call.name.clone());
            } else {
                linear.push(call.clone());
            }
        }
    }

    let facts = facts_from_calls(&linear)?;

    // Preserve omission instead of helper defaults (version_census.py lines 331-345).
    let mut raw_classes: BTreeMap<String, Vec<PyJson>> = BTreeMap::new();
    let mut raw_bird_count: Option<PyJson> = None;
    for call in &linear {
        let args = &call.args;
        if call.name == "AddUnitClass" && args.len() >= 2 {
            if let (Some(team), Some(cls_name)) = (args[0].as_f64(), args[1].as_str()) {
                let team_key = (team as i64).to_string();
                let min_v = args
                    .get(2)
                    .map(safe_val)
                    .unwrap_or_else(|| PyJson::Str("NM".into()));
                let max_v = args.get(3).map(safe_val).unwrap_or(PyJson::Null);
                raw_classes
                    .entry(team_key)
                    .or_default()
                    .push(PyJson::Arr(vec![safe_str(cls_name), min_v, max_v]));
            }
        } else if call.name == "SetupTeams" {
            if let Some(tbl) = args.first().and_then(Val::as_table) {
                for (_, side_val) in &tbl.borrow().entries {
                    let Some(side_tbl) = side_val.as_table() else {
                        continue;
                    };
                    let side_ref = side_tbl.borrow();
                    let Some(team) = side_ref.get_str("team").and_then(Val::as_f64) else {
                        continue;
                    };
                    let team_key = (team as i64).to_string();
                    for (_, val) in &side_ref.entries {
                        let Some(entry_tbl) = val.as_table() else {
                            continue;
                        };
                        let entry_ref = entry_tbl.borrow();
                        let Some(cls_name) = entry_ref.get_num(1.0).and_then(Val::as_str) else {
                            continue;
                        };
                        let min_v = entry_ref
                            .get_num(2.0)
                            .map(safe_val)
                            .unwrap_or_else(|| PyJson::Str("NM".into()));
                        let max_v = entry_ref.get_num(3.0).map(safe_val).unwrap_or(PyJson::Null);
                        raw_classes
                            .entry(team_key.clone())
                            .or_default()
                            .push(PyJson::Arr(vec![safe_str(cls_name), min_v, max_v]));
                    }
                }
            }
        } else if call.name == "SetNumBirdTypes" {
            if let Some(arg0) = args.first() {
                raw_bird_count = Some(safe_val(arg0));
            }
        }
    }

    let fact_json = |key: &str| -> PyJson {
        match key {
            "units" => PyJson::Obj(
                facts
                    .units
                    .iter()
                    .map(|(k, v)| (k.to_string(), PyJson::Int(*v)))
                    .collect(),
            ),
            "tickets" => PyJson::Obj(
                facts
                    .tickets
                    .iter()
                    .map(|(k, v)| (k.to_string(), PyJson::Int(*v)))
                    .collect(),
            ),
            "names" => PyJson::Obj(
                facts
                    .names
                    .iter()
                    .map(|(k, v)| (k.to_string(), safe_str(v)))
                    .collect(),
            ),
            "classes" => PyJson::Obj(
                raw_classes
                    .iter()
                    .map(|(k, v)| (k.clone(), PyJson::Arr(v.clone())))
                    .collect(),
            ),
            "death_regions" => {
                PyJson::Arr(facts.death_regions.iter().map(|s| safe_str(s)).collect())
            }
            "attacking" => facts.attacking.map(PyJson::Int).unwrap_or(PyJson::Null),
            "spawn" => facts
                .spawn
                .map(|(a, b)| PyJson::Arr(vec![PyJson::Float(a), PyJson::Float(b)]))
                .unwrap_or(PyJson::Null),
            "cps" => PyJson::Arr(
                facts
                    .cps
                    .iter()
                    .map(|(cp, t)| PyJson::Arr(vec![safe_str(cp), PyJson::Int(*t)]))
                    .collect(),
            ),
            "posts" => PyJson::Arr(facts.posts.iter().map(|s| safe_str(s)).collect()),
            "killed" => PyJson::Arr(facts.killed.iter().map(|s| safe_str(s)).collect()),
            "layers" => PyJson::Arr(facts.layers.iter().map(|s| safe_str(s)).collect()),
            "numbots" => facts.numbots.map(PyJson::Int).unwrap_or(PyJson::Null),
            "ai_view" => facts
                .ai_view
                .map(|v| {
                    if v.is_finite() {
                        PyJson::Float(v)
                    } else {
                        PyJson::Str("NM".into())
                    }
                })
                .unwrap_or(PyJson::Null),
            "ai_aggr" => PyJson::Obj(
                facts
                    .ai_aggr
                    .iter()
                    .map(|(k, &v)| {
                        (
                            k.to_string(),
                            if v.is_finite() {
                                PyJson::Float(v)
                            } else {
                                PyJson::Str("NM".into())
                            },
                        )
                    })
                    .collect(),
            ),
            "ai_snipe" => facts
                .ai_snipe
                .map(|v| {
                    if v.is_finite() {
                        PyJson::Float(v)
                    } else {
                        PyJson::Str("NM".into())
                    }
                })
                .unwrap_or(PyJson::Null),
            "ai_capture" => {
                let mut m = BTreeMap::new();
                for ((cp, team), allow) in &facts.ai_capture {
                    let cp_s = match safe_str(cp) {
                        PyJson::Str(s) => s,
                        PyJson::Int(i) => i.to_string(),
                        PyJson::Float(f) => py_float_repr(f),
                        _ => "NM".into(),
                    };
                    let key_s = format!("{cp_s}/{team}");
                    if name_re().is_match(&key_s) {
                        m.insert(key_s, PyJson::Bool(*allow));
                    }
                }
                PyJson::Obj(m)
            }
            "ai_damage" => PyJson::Arr(
                facts
                    .ai_damage
                    .iter()
                    .map(|(n, v)| {
                        PyJson::Arr(vec![
                            safe_str(n),
                            if v.is_finite() {
                                PyJson::Float(*v)
                            } else {
                                PyJson::Str("NM".into())
                            },
                        ])
                    })
                    .collect(),
            ),
            "fly" => facts
                .fly
                .map(|v| {
                    if v.is_finite() {
                        PyJson::Float(v)
                    } else {
                        PyJson::Str("NM".into())
                    }
                })
                .unwrap_or(PyJson::Null),
            "bird_count" => raw_bird_count
                .clone()
                .unwrap_or(PyJson::Int(facts.bird_count as i64)),
            "bird_types" => PyJson::Obj(
                facts
                    .bird_types
                    .iter()
                    .map(|(k, (n, s))| {
                        (
                            k.to_string(),
                            PyJson::Arr(vec![
                                if n.is_finite() {
                                    PyJson::Float(*n)
                                } else {
                                    PyJson::Str("NM".into())
                                },
                                safe_str(s),
                            ]),
                        )
                    })
                    .collect(),
            ),
            "heroes" => PyJson::Obj(
                facts
                    .heroes
                    .iter()
                    .map(|(k, v)| (k.to_string(), safe_str(v)))
                    .collect(),
            ),
            "class_load_order" => PyJson::Arr(
                facts
                    .class_load_order
                    .iter()
                    .map(|(s, c)| PyJson::Arr(vec![safe_str(s), safe_str(c)]))
                    .collect(),
            ),
            "local_team_relations" => PyJson::Arr(
                facts
                    .local_team_relations
                    .iter()
                    .map(|(s, t, f)| {
                        PyJson::Arr(vec![PyJson::Int(*s), PyJson::Int(*t), PyJson::Bool(*f)])
                    })
                    .collect(),
            ),
            _ => PyJson::Null,
        }
    };

    let mut measured = BTreeMap::new();
    for &(key, wanted) in FACT_SOURCES {
        let relevant: Vec<&Call> = linear
            .iter()
            .filter(|c| wanted.contains(&c.name.as_str()))
            .collect();
        if wanted.iter().any(|w| ambiguous.contains(*w)) {
            measured.insert(key.to_string(), PyJson::Str("NM".into()));
        } else if !relevant.is_empty() {
            let has_unk = relevant.iter().any(|c| c.args.iter().any(val_has_unknown));
            measured.insert(
                key.to_string(),
                if has_unk {
                    PyJson::Str("NM".into())
                } else {
                    fact_json(key)
                },
            );
        }
    }

    Ok((measured, count_unknown_args(calls), version, declarations))
}

pub fn mission_facts(body: &[u8]) -> Result<MissionFactsOut> {
    let Some(header) = parse_lua_header(body) else {
        bail!("unsupported Lua header");
    };
    if header.error.is_some()
        || header.endian != Some(1)
        || header.sizeof_int != Some(4)
        || header.sizeof_size_t != Some(4)
        || header.sizeof_instr != Some(4)
        || header.sizeof_number != Some(4)
    {
        bail!("unsupported Lua header");
    }
    if header.version == "4.0" {
        let proto = undump40(body)?;
        let calls = calls40(&proto)?;
        let (paths, br, named) = build_proto40_meta(&proto);
        mission_facts_from_parsed("4.0".into(), &calls, 0, &paths, &br, &named)
    } else if header.version == "5.0" {
        let proto = undump50(body)?;
        let tree = ProtoTree::build(&proto, 0);
        let mut globs = BTreeMap::new();
        let mut calls = Vec::new();
        calls50_isolated(&tree, tree.root_id(), &mut globs, &[], true, &mut calls);
        let (paths, br, named) = build_proto50_meta(&tree);
        mission_facts_from_parsed("5.0".into(), &calls, tree.root_id(), &paths, &br, &named)
    } else {
        bail!("unsupported Lua version");
    }
}
