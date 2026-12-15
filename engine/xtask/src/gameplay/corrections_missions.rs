//! Mission script fact extraction and differences for gameplay corrections
//! (split from gameplay/corrections.rs).

use crate::gameplay::table;
use crate::version::census;
use crate::version::py_json::PyJson;
use anyhow::Result;
use missiongen::facts::{facts_from_calls, MissionFacts};
use missiongen::lua40::{calls40, undump40};
use missiongen::lua50_calls::{calls50, mission_calls50, ProtoTree};
use missiongen::modes::startup_mission_facts50;
use missiongen::tables::{mission_mode, MAPS};
use mungefs::lua50::undump as undump50;
use std::collections::{BTreeMap, BTreeSet, HashMap};

fn mission_scripts(raw: &[u8]) -> Result<HashMap<String, Vec<u8>>> {
    let mut scripts = HashMap::new();
    for res in census::walk_resources(raw)? {
        if &res.tag == b"scr_" {
            let mut name = None;
            let mut body = None;
            for (t, p, _) in census::iter_chunks(res.payload)? {
                if &t == b"NAME" {
                    name = Some(census::cstr(p)?.to_ascii_lowercase());
                } else if &t == b"BODY" {
                    body = Some(p.to_vec());
                }
            }
            if let (Some(n), Some(b)) = (name, body) {
                scripts.entry(n).or_insert(b);
            }
        }
    }
    Ok(scripts)
}

fn order_by_seen<V>(m: &BTreeMap<i64, V>, seen: &[i64], fmt: impl Fn(&V) -> PyJson) -> PyJson {
    let mut out = Vec::with_capacity(m.len());
    for &k in seen {
        if let Some(v) = m.get(&k) {
            out.push((k.to_string(), fmt(v)));
        }
    }
    for (k, v) in m {
        if !seen.contains(k) {
            out.push((k.to_string(), fmt(v)));
        }
    }
    PyJson::ObjOrd(out)
}

#[derive(Default)]
struct TeamOrder {
    units: Vec<i64>,
    tickets: Vec<i64>,
    names: Vec<i64>,
    classes: Vec<i64>,
    ai_aggr: Vec<i64>,
    bird_types: Vec<i64>,
    heroes: Vec<i64>,
}

fn push_unique(v: &mut Vec<i64>, k: i64) {
    if !v.contains(&k) {
        v.push(k);
    }
}

fn collect_team_order(calls: &[missiongen::vm::Call]) -> TeamOrder {
    let mut ord = TeamOrder::default();
    for c in calls {
        let a = &c.args;
        match c.name.as_str() {
            "SetHeroClass" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    push_unique(&mut ord.heroes, t);
                }
            }
            "SetBirdType" if a.len() >= 3 => {
                if let Some(idx) = a[0].as_int() {
                    if idx >= 0 {
                        push_unique(&mut ord.bird_types, idx);
                    }
                }
            }
            "SetTeamName" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    if t != 0 {
                        push_unique(&mut ord.names, t);
                    }
                }
            }
            "SetUnitCount" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    if t != 0 {
                        push_unique(&mut ord.units, t);
                    }
                }
            }
            "SetReinforcementCount" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    if t != 0 {
                        push_unique(&mut ord.tickets, t);
                    }
                }
            }
            "AddUnitClass" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    if t != 0 {
                        push_unique(&mut ord.classes, t);
                    }
                }
            }
            "SetTeamAggressiveness" if a.len() >= 2 => {
                if let Some(t) = a[0].as_int() {
                    push_unique(&mut ord.ai_aggr, t);
                }
            }
            "SetupTeams" if !a.is_empty() => {
                if let missiongen::vm::Val::Table(tbl) = &a[0] {
                    for (_, v) in &tbl.borrow().entries {
                        if let missiongen::vm::Val::Table(sub) = v {
                            let team = sub.borrow().entries.iter().find_map(|(k, tv)| match k {
                                missiongen::vm::TableKey::Str(s) if s == "team" => tv.as_int(),
                                _ => None,
                            });
                            if let Some(t) = team {
                                if t != 0 {
                                    push_unique(&mut ord.names, t);
                                    push_unique(&mut ord.units, t);
                                    push_unique(&mut ord.tickets, t);
                                    push_unique(&mut ord.classes, t);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    ord
}

fn mission_facts_to_pyjson(f: &MissionFacts, ord: &TeamOrder) -> Vec<(String, PyJson)> {
    let classes = order_by_seen(&f.classes, &ord.classes, |rows| {
        PyJson::Arr(
            rows.iter()
                .map(|(name, mn, mx)| {
                    PyJson::Arr(vec![
                        PyJson::Str(name.clone()),
                        PyJson::Int(*mn),
                        match mx {
                            Some(v) => PyJson::Int(*v),
                            None => PyJson::Null,
                        },
                    ])
                })
                .collect(),
        )
    });
    let str_list = |v: &[String]| PyJson::Arr(v.iter().cloned().map(PyJson::Str).collect());
    let opt_i = |v: Option<i64>| match v {
        Some(n) => PyJson::Int(n),
        None => PyJson::Null,
    };
    let opt_f = |v: Option<f64>| match v {
        Some(n) => PyJson::Float(n),
        None => PyJson::Null,
    };
    let spawn = match f.spawn {
        Some((a, b)) => PyJson::Arr(vec![PyJson::Float(a), PyJson::Float(b)]),
        None => PyJson::Null,
    };
    let cps = PyJson::Arr(
        f.cps
            .iter()
            .map(|(n, t)| PyJson::Arr(vec![PyJson::Str(n.clone()), PyJson::Int(*t)]))
            .collect(),
    );
    let vo_bleed = PyJson::Arr(
        f.vo_bleed
            .iter()
            .map(|(t, a, s, b)| {
                PyJson::Arr(vec![
                    PyJson::Int(*t),
                    PyJson::Int(*a),
                    PyJson::Str(s.clone()),
                    PyJson::Bool(*b),
                ])
            })
            .collect(),
    );
    let vo_low = PyJson::Arr(
        f.vo_low
            .iter()
            .map(|(t, a, s, x, b)| {
                PyJson::Arr(vec![
                    PyJson::Int(*t),
                    PyJson::Int(*a),
                    PyJson::Str(s.clone()),
                    PyJson::Float(*x),
                    PyJson::Bool(*b),
                ])
            })
            .collect(),
    );
    let vo_oob = PyJson::Arr(
        f.vo_oob
            .iter()
            .map(|(t, s)| PyJson::Arr(vec![PyJson::Int(*t), PyJson::Str(s.clone())]))
            .collect(),
    );
    let mus_amb = PyJson::Arr(
        f.mus_amb
            .iter()
            .map(|(t, x, s, a, b)| {
                PyJson::Arr(vec![
                    PyJson::Int(*t),
                    PyJson::Float(*x),
                    PyJson::Str(s.clone()),
                    PyJson::Int(*a),
                    PyJson::Bool(*b),
                ])
            })
            .collect(),
    );
    let mus_pair = |v: &[(i64, String)]| {
        PyJson::Arr(
            v.iter()
                .map(|(t, s)| PyJson::Arr(vec![PyJson::Int(*t), PyJson::Str(s.clone())]))
                .collect(),
        )
    };
    let sound = PyJson::Arr(
        f.sound
            .iter()
            .map(|(a, b)| PyJson::Arr(vec![PyJson::Str(a.clone()), PyJson::Str(b.clone())]))
            .collect(),
    );
    let shots = PyJson::Arr(
        f.shots
            .iter()
            .map(|arr| PyJson::Arr(arr.iter().map(|&v| PyJson::Float(v)).collect()))
            .collect(),
    );
    let ai_capture = PyJson::ObjOrd(
        f.ai_capture
            .iter()
            .map(|((cp, team), v)| (format!("{cp}/{team}"), PyJson::Bool(*v)))
            .collect(),
    );
    let ai_damage = PyJson::Arr(
        f.ai_damage
            .iter()
            .map(|(n, v)| PyJson::Arr(vec![PyJson::Str(n.clone()), PyJson::Float(*v)]))
            .collect(),
    );
    let bird_types_i64: BTreeMap<i64, (f64, String)> = f
        .bird_types
        .iter()
        .map(|(&k, v)| (k as i64, v.clone()))
        .collect();
    let bird_types = order_by_seen(&bird_types_i64, &ord.bird_types, |(sz, n)| {
        PyJson::Arr(vec![PyJson::Float(*sz), PyJson::Str(n.clone())])
    });
    let class_load_order = PyJson::Arr(
        f.class_load_order
            .iter()
            .map(|(a, b)| PyJson::Arr(vec![PyJson::Str(a.clone()), PyJson::Str(b.clone())]))
            .collect(),
    );
    let local_team_relations = PyJson::Arr(
        f.local_team_relations
            .iter()
            .map(|(a, b, c)| PyJson::Arr(vec![PyJson::Int(*a), PyJson::Int(*b), PyJson::Bool(*c)]))
            .collect(),
    );
    let objectives = PyJson::Arr(
        f.objectives
            .iter()
            .map(|(t, s)| PyJson::Arr(vec![PyJson::Int(*t), PyJson::Str(s.clone())]))
            .collect(),
    );
    let mut out = vec![
        (
            "units".into(),
            order_by_seen(&f.units, &ord.units, |&v| PyJson::Int(v)),
        ),
        (
            "tickets".into(),
            order_by_seen(&f.tickets, &ord.tickets, |&v| PyJson::Int(v)),
        ),
        (
            "names".into(),
            order_by_seen(&f.names, &ord.names, |v| PyJson::Str(v.clone())),
        ),
        ("classes".into(), classes),
        ("death_regions".into(), str_list(&f.death_regions)),
        ("attacking".into(), opt_i(f.attacking)),
        ("spawn".into(), spawn),
        ("cps".into(), cps),
        ("posts".into(), str_list(&f.posts)),
        ("killed".into(), str_list(&f.killed)),
        ("layers".into(), str_list(&f.layers)),
        ("numbots".into(), opt_i(f.numbots)),
        ("vo_bleed".into(), vo_bleed),
        ("vo_low".into(), vo_low),
        ("vo_oob".into(), vo_oob),
        ("mus_amb".into(), mus_amb),
        ("mus_vic".into(), mus_pair(&f.mus_vic)),
        ("mus_def".into(), mus_pair(&f.mus_def)),
        ("sound".into(), sound),
        ("shots".into(), shots),
        ("ai_view".into(), opt_f(f.ai_view)),
        (
            "ai_aggr".into(),
            order_by_seen(&f.ai_aggr, &ord.ai_aggr, |&v| PyJson::Float(v)),
        ),
        ("ai_snipe".into(), opt_f(f.ai_snipe)),
        ("ai_capture".into(), ai_capture),
        ("ai_damage".into(), ai_damage),
        ("fly".into(), opt_f(f.fly)),
        ("fly_ai_max".into(), opt_f(f.fly_ai_max)),
        ("fly_ai_min".into(), opt_f(f.fly_ai_min)),
        ("fly_min".into(), opt_f(f.fly_min)),
        ("ground_flyer_map".into(), PyJson::Bool(f.ground_flyer_map)),
        ("particle_lod_bias".into(), opt_f(f.particle_lod_bias)),
        ("bird_count".into(), PyJson::Int(f.bird_count as i64)),
        ("bird_types".into(), bird_types),
        (
            "heroes".into(),
            order_by_seen(&f.heroes, &ord.heroes, |v| PyJson::Str(v.clone())),
        ),
        ("class_load_order".into(), class_load_order),
        ("local_team_relations".into(), local_team_relations),
        ("objectives".into(), objectives),
    ];
    if !f.landing_regions.is_empty() {
        out.push(("landing_regions".into(), str_list(&f.landing_regions)));
    }
    if !f.allow_ai_spawn.is_empty() {
        out.push((
            "allow_ai_spawn".into(),
            PyJson::ObjOrd(
                f.allow_ai_spawn
                    .iter()
                    .map(|(k, v)| (k.to_string(), PyJson::Bool(*v)))
                    .collect(),
            ),
        ));
    }
    if !f.class_whitelist.is_empty() {
        out.push((
            "class_whitelist".into(),
            PyJson::ObjOrd(
                f.class_whitelist
                    .iter()
                    .map(|(k, v)| (k.to_string(), str_list(v)))
                    .collect(),
            ),
        ));
    }
    out
}

fn script_facts(
    scripts: &HashMap<String, Vec<u8>>,
    name: &str,
    game: &str,
) -> Result<Vec<(String, PyJson)>> {
    let body = &scripts[name];
    let (facts, ord) = if game == "bf1" {
        let proto = undump40(body)?;
        let calls = calls40(&proto)?;
        let ord = collect_team_order(&calls);
        (facts_from_calls(&calls)?, ord)
    } else {
        let proto = undump50(body)?;
        let tree = ProtoTree::build(&proto, 0);
        let mode = mission_mode(name);
        if matches!(mode, "ass" | "1flag") {
            let shared_name = match name.rsplit_once('_') {
                Some((prefix, _)) => format!("{prefix}_cmn"),
                None => format!("{name}_cmn"),
            };
            let common_proto = match scripts.get(&shared_name) {
                Some(cb) => Some(undump50(cb)?),
                None => None,
            };
            let common_tree = common_proto.as_ref().map(|p| ProtoTree::build(p, 1));
            let calls = mission_calls50(&tree, common_tree.as_ref());
            let ord = collect_team_order(&calls);
            (
                startup_mission_facts50(&calls, &tree, common_tree.as_ref())?,
                ord,
            )
        } else {
            let mut globs = BTreeMap::new();
            let mut seq = Vec::new();
            calls50(&tree, tree.root_id(), &mut globs, &[], true, &mut seq);
            let ord = collect_team_order(&seq);
            (facts_from_calls(&seq)?, ord)
        }
    };
    Ok(mission_facts_to_pyjson(&facts, &ord))
}

pub fn mission_differences(
    rows: &mut [PyJson],
    reference_lvl: &[u8],
    donor_lvl: &[u8],
    game: &str,
) -> Result<i64> {
    let mut supported: BTreeSet<String> = BTreeSet::new();
    for entry in MAPS {
        if entry.game == game {
            for &(_, _, script) in entry.eras {
                supported.insert(script.to_owned());
            }
        }
    }
    let reference = mission_scripts(reference_lvl)?;
    let donor = mission_scripts(donor_lvl)?;
    let mut added = 0i64;
    for row in rows {
        let name = row
            .get("name")
            .and_then(PyJson::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !reference.contains_key(&name) {
            continue;
        }
        let is_facts_obj = matches!(row.get("facts"), Some(PyJson::Obj(_) | PyJson::ObjOrd(_)));
        if !is_facts_obj {
            continue;
        }
        let target = script_facts(&reference, &name, game)?;
        let theirs: HashMap<String, PyJson> = if donor.contains_key(&name) {
            script_facts(&donor, &name, game)?.into_iter().collect()
        } else {
            HashMap::new()
        };
        let PyJson::ObjOrd(row_entries) = row else {
            continue;
        };
        let Some((_, facts_val)) = row_entries.iter_mut().find(|(k, _)| k == "facts") else {
            continue;
        };
        let PyJson::ObjOrd(facts_entries) = facts_val else {
            continue;
        };
        for (field, value) in target {
            let required = supported.contains(&name)
                && matches!(field.as_str(), "units" | "tickets" | "names" | "classes")
                && table::count_nm(&value) == 0
                && value.get("1").is_some()
                && value.get("2").is_some();
            let differs_from_donor = theirs.get(&field).unwrap_or(&PyJson::Null) != &value;
            let existing_val = facts_entries
                .iter()
                .find(|(k, _)| k == &field)
                .map(|(_, v)| v)
                .unwrap_or(&PyJson::Null);
            if (required || differs_from_donor) && existing_val != &value {
                if let Some((_, slot)) = facts_entries.iter_mut().find(|(k, _)| k == &field) {
                    *slot = value;
                } else {
                    facts_entries.push((field, value));
                }
                added += 1;
            }
        }
    }
    Ok(added)
}
