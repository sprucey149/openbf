//! Census JSON comparison helpers for version census.

use crate::version::geometry::{self, OrdF64};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FieldAtom {
    Int(i64),
    Str(String),
}

impl FieldAtom {
    fn to_json(&self) -> PyJson {
        match self {
            FieldAtom::Int(i) => PyJson::Int(*i),
            FieldAtom::Str(s) => PyJson::Str(s.clone()),
        }
    }
}

type FieldKey = Vec<FieldAtom>;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RowId {
    file: String,
    scope: Vec<i64>,
    kind: String,
    name: String,
    ordinal: i64,
}

impl RowId {
    fn from_row(row: &PyJson) -> Self {
        Self {
            file: row
                .get("file")
                .and_then(PyJson::as_str)
                .unwrap_or("")
                .to_string(),
            scope: row
                .get("scope")
                .and_then(PyJson::as_arr)
                .map(|a| a.iter().filter_map(PyJson::as_i64).collect())
                .unwrap_or_default(),
            kind: row
                .get("kind")
                .and_then(PyJson::as_str)
                .unwrap_or("")
                .to_string(),
            name: row
                .get("name")
                .and_then(PyJson::as_str)
                .unwrap_or("")
                .to_string(),
            ordinal: row.get("ordinal").and_then(PyJson::as_i64).unwrap_or(0),
        }
    }

    fn to_json(&self) -> PyJson {
        PyJson::Arr(vec![
            PyJson::Str(self.file.clone()),
            PyJson::Arr(self.scope.iter().map(|&s| PyJson::Int(s)).collect()),
            PyJson::Str(self.kind.clone()),
            PyJson::Str(self.name.clone()),
            PyJson::Int(self.ordinal),
        ])
    }
}

fn contains_nm(value: &PyJson) -> bool {
    match value {
        PyJson::Str(s) => s == "NM",
        PyJson::Obj(m) => m.values().any(contains_nm),
        PyJson::Arr(a) => a.iter().any(contains_nm),
        _ => false,
    }
}

fn row_props(row: &PyJson) -> BTreeMap<FieldKey, PyJson> {
    let mut counts: BTreeMap<i64, i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    if let Some(arr) = row.get("properties").and_then(PyJson::as_arr) {
        for item in arr {
            if let Some(pair) = item.as_arr() {
                if pair.len() >= 2 {
                    let key = pair[0].as_i64().unwrap_or(0);
                    let ord = *counts.get(&key).unwrap_or(&0);
                    counts.insert(key, ord + 1);
                    out.insert(
                        vec![FieldAtom::Int(key), FieldAtom::Int(ord)],
                        pair[1].clone(),
                    );
                }
            }
        }
    }
    out
}

fn collect_leaves(value: &PyJson, path: &mut Vec<FieldAtom>, out: &mut BTreeMap<FieldKey, PyJson>) {
    match value {
        PyJson::Obj(m) => {
            for (k, v) in m {
                path.push(FieldAtom::Str(k.clone()));
                collect_leaves(v, path, out);
                path.pop();
            }
        }
        PyJson::Arr(a) => {
            for (i, v) in a.iter().enumerate() {
                path.push(FieldAtom::Str(i.to_string()));
                collect_leaves(v, path, out);
                path.pop();
            }
        }
        PyJson::Null => {}
        leaf => {
            out.insert(path.clone(), leaf.clone());
        }
    }
}

fn row_leaves(value: &PyJson) -> BTreeMap<FieldKey, PyJson> {
    let mut out = BTreeMap::new();
    let mut path = Vec::new();
    collect_leaves(value, &mut path, &mut out);
    out
}

fn static_values(row: &PyJson) -> BTreeMap<FieldKey, PyJson> {
    let mut counts: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for call in row
        .get("static_calls")
        .and_then(PyJson::as_arr)
        .unwrap_or(&[])
    {
        let function = call
            .get("function")
            .and_then(PyJson::as_str)
            .unwrap_or("anonymous");
        let context = if function != "anonymous" {
            function.to_string()
        } else {
            let parts: Vec<String> = call
                .get("prototype")
                .and_then(PyJson::as_arr)
                .unwrap_or(&[])
                .iter()
                .filter_map(PyJson::as_i64)
                .map(|x| x.to_string())
                .collect();
            format!("prototype_{}", parts.join("_"))
        };
        let verb = call
            .get("verb")
            .and_then(PyJson::as_str)
            .unwrap_or("")
            .to_string();
        let id = (context.clone(), verb.clone());
        let ord = *counts.get(&id).unwrap_or(&0);
        counts.insert(id, ord + 1);
        let mut prefix = vec![
            FieldAtom::Str(context),
            FieldAtom::Str(verb),
            FieldAtom::Str(ord.to_string()),
        ];
        if let Some(args) = call.get("arguments") {
            collect_leaves(args, &mut prefix, &mut out);
        }
    }
    out
}

fn is_prefix(root: &[FieldAtom], key: &[FieldAtom]) -> bool {
    key.len() >= root.len() && &key[..root.len()] == root
}

pub(super) type ValuePair = (
    PyJson,
    BTreeMap<FieldKey, PyJson>,
    BTreeMap<FieldKey, PyJson>,
);

pub(super) fn value_summary(pairs: Vec<ValuePair>) -> PyJson {
    let mut compared = 0i64;
    let mut changed = 0i64;
    let mut unmeasured = 0i64;
    let mut left_only = 0i64;
    let mut right_only = 0i64;
    let mut differences = Vec::new();

    for (context, a_raw, b_raw) in pairs {
        let mut unknown_roots: BTreeSet<FieldKey> = BTreeSet::new();
        for (k, v) in a_raw.iter().chain(b_raw.iter()) {
            if *v == PyJson::Str("NM".into()) {
                unknown_roots.insert(k.clone());
            }
        }
        let minimal: Vec<FieldKey> = unknown_roots
            .iter()
            .filter(|key| {
                !unknown_roots
                    .iter()
                    .any(|other| *other != **key && is_prefix(other, key))
            })
            .cloned()
            .collect();
        unmeasured += minimal.len() as i64;

        let filter_known = |m: BTreeMap<FieldKey, PyJson>| -> BTreeMap<FieldKey, PyJson> {
            m.into_iter()
                .filter(|(k, _)| !minimal.iter().any(|root| is_prefix(root, k)))
                .collect()
        };
        let a = filter_known(a_raw);
        let b = filter_known(b_raw);
        left_only += a.keys().filter(|k| !b.contains_key(*k)).count() as i64;
        right_only += b.keys().filter(|k| !a.contains_key(*k)).count() as i64;

        for (key, av) in &a {
            let Some(bv) = b.get(key) else {
                continue;
            };
            if contains_nm(av) || contains_nm(bv) {
                unmeasured += 1;
                continue;
            }
            compared += 1;
            if av != bv {
                changed += 1;
                let mut row = BTreeMap::new();
                row.insert("identity".into(), context.clone());
                row.insert(
                    "field".into(),
                    PyJson::Arr(key.iter().map(FieldAtom::to_json).collect()),
                );
                row.insert("left".into(), av.clone());
                row.insert("right".into(), bv.clone());
                match (av, bv) {
                    (PyJson::Int(x), PyJson::Int(y)) => {
                        row.insert("absolute_delta".into(), PyJson::Int((x - y).abs()));
                    }
                    (PyJson::Int(_) | PyJson::Float(_), PyJson::Int(_) | PyJson::Float(_)) => {
                        let d = (av.as_f64().unwrap() - bv.as_f64().unwrap()).abs();
                        row.insert("absolute_delta".into(), PyJson::Float(d));
                    }
                    _ => {}
                }
                differences.push(PyJson::Obj(row));
            }
        }
    }

    PyJson::obj([
        ("compared", PyJson::Int(compared)),
        ("changed", PyJson::Int(changed)),
        ("unmeasured", PyJson::Int(unmeasured)),
        ("left_only", PyJson::Int(left_only)),
        ("right_only", PyJson::Int(right_only)),
        ("differences", PyJson::Arr(differences)),
    ])
}

pub fn compare(left: &PyJson, right: &PyJson) -> Result<PyJson> {
    let lg = left
        .get("source")
        .and_then(|s| s.get("game"))
        .and_then(PyJson::as_str);
    let rg = right
        .get("source")
        .and_then(|s| s.get("game"))
        .and_then(PyJson::as_str);
    if lg != rg {
        bail!("compare editions of the same game");
    }
    let mut result = BTreeMap::new();
    result.insert("schema".into(), PyJson::Int(1));
    result.insert(
        "left".into(),
        left.get("source").cloned().unwrap_or(PyJson::Null),
    );
    result.insert(
        "right".into(),
        right.get("source").cloned().unwrap_or(PyJson::Null),
    );

    let specs: &[(&str, &[&str])] = &[
        ("entities", &["base", "properties"]),
        ("missions", &["facts", "static_calls"]),
        ("content", &[]),
    ];

    for &(category, values) in specs {
        let mut a: BTreeMap<RowId, &PyJson> = BTreeMap::new();
        for r in left.get(category).and_then(PyJson::as_arr).unwrap_or(&[]) {
            a.insert(RowId::from_row(r), r);
        }
        let mut b: BTreeMap<RowId, &PyJson> = BTreeMap::new();
        for r in right.get(category).and_then(PyJson::as_arr).unwrap_or(&[]) {
            b.insert(RowId::from_row(r), r);
        }
        let common: Vec<RowId> = a.keys().filter(|k| b.contains_key(*k)).cloned().collect();
        let mut diffs = Vec::new();
        for key in &common {
            let ax = a[key];
            let bx = b[key];
            let differs = values.iter().any(|&v| {
                ax.get(v).cloned().unwrap_or(PyJson::Null)
                    != bx.get(v).cloned().unwrap_or(PyJson::Null)
            });
            if differs {
                let mut lo = BTreeMap::new();
                let mut ro = BTreeMap::new();
                for &v in values {
                    lo.insert(v.to_string(), ax.get(v).cloned().unwrap_or(PyJson::Null));
                    ro.insert(v.to_string(), bx.get(v).cloned().unwrap_or(PyJson::Null));
                }
                diffs.push(PyJson::obj([
                    ("identity", key.to_json()),
                    ("left", PyJson::Obj(lo)),
                    ("right", PyJson::Obj(ro)),
                ]));
            }
        }
        let left_only: Vec<PyJson> = a
            .iter()
            .filter(|(k, _)| !b.contains_key(*k))
            .map(|(_, v)| (*v).clone())
            .collect();
        let right_only: Vec<PyJson> = b
            .iter()
            .filter(|(k, _)| !a.contains_key(*k))
            .map(|(_, v)| (*v).clone())
            .collect();
        let lo_cnt = left_only.len() as i64;
        let ro_cnt = right_only.len() as i64;

        result.insert(
            category.to_string(),
            PyJson::obj([
                ("compared", PyJson::Int(common.len() as i64)),
                ("changed", PyJson::Int(diffs.len() as i64)),
                ("left_only", PyJson::Arr(left_only)),
                ("right_only", PyJson::Arr(right_only)),
                ("left_only_count", PyJson::Int(lo_cnt)),
                ("right_only_count", PyJson::Int(ro_cnt)),
                ("differences", PyJson::Arr(diffs.clone())),
            ]),
        );

        if category == "entities" {
            let prop_pairs = common
                .iter()
                .map(|k| (k.to_json(), row_props(a[k]), row_props(b[k])))
                .collect();
            result.insert("properties".into(), value_summary(prop_pairs));
            let order_changed = common
                .iter()
                .filter(|k| {
                    let keys_of = |r: &PyJson| -> Vec<i64> {
                        r.get("properties")
                            .and_then(PyJson::as_arr)
                            .unwrap_or(&[])
                            .iter()
                            .filter_map(|p| p.as_arr()?.first()?.as_i64())
                            .collect()
                    };
                    keys_of(a[*k]) != keys_of(b[*k])
                })
                .count() as i64;
            result.insert("property_order_changed".into(), PyJson::Int(order_changed));
            let kinds: BTreeSet<&str> = common.iter().map(|k| k.kind.as_str()).collect();
            let mut ek = BTreeMap::new();
            for kind in kinds {
                let cmp_c = common.iter().filter(|k| k.kind == kind).count() as i64;
                let chg_c = diffs
                    .iter()
                    .filter(|d| {
                        d.get("identity")
                            .and_then(PyJson::as_arr)
                            .and_then(|arr| arr.get(2))
                            .and_then(PyJson::as_str)
                            == Some(kind)
                    })
                    .count() as i64;
                ek.insert(
                    kind.to_string(),
                    PyJson::obj([
                        ("compared", PyJson::Int(cmp_c)),
                        ("changed", PyJson::Int(chg_c)),
                    ]),
                );
            }
            result.insert("entity_kinds".into(), PyJson::Obj(ek));
        }

        if category == "missions" {
            let static_pairs = common
                .iter()
                .map(|k| (k.to_json(), static_values(a[k]), static_values(b[k])))
                .collect();
            result.insert("mission_static_values".into(), value_summary(static_pairs));
            let val_pairs = common
                .iter()
                .filter(|k| {
                    a[*k].get("facts") != Some(&PyJson::Str("NM".into()))
                        && b[*k].get("facts") != Some(&PyJson::Str("NM".into()))
                })
                .map(|k| {
                    (
                        k.to_json(),
                        row_leaves(a[k].get("facts").unwrap_or(&PyJson::Null)),
                        row_leaves(b[k].get("facts").unwrap_or(&PyJson::Null)),
                    )
                })
                .collect();
            result.insert("mission_values".into(), value_summary(val_pairs));
        }
    }

    if let (Some(ls), Some(rs)) = (left.get("skies"), right.get("skies")) {
        type SkyKey = (String, Vec<i64>, String, i64);
        fn index_skies(arr: &PyJson) -> BTreeMap<(String, Vec<i64>, String, i64), &PyJson> {
            let mut m = BTreeMap::new();
            for r in arr.as_arr().unwrap_or(&[]) {
                let key = (
                    r.get("file")
                        .and_then(PyJson::as_str)
                        .unwrap_or("")
                        .to_string(),
                    r.get("scope")
                        .and_then(PyJson::as_arr)
                        .map(|a| a.iter().filter_map(PyJson::as_i64).collect())
                        .unwrap_or_default(),
                    r.get("name")
                        .and_then(PyJson::as_str)
                        .unwrap_or("")
                        .to_string(),
                    r.get("ordinal").and_then(PyJson::as_i64).unwrap_or(0),
                );
                m.insert(key, r);
            }
            m
        }
        let a = index_skies(ls);
        let b = index_skies(rs);
        let common: Vec<SkyKey> = a.keys().filter(|k| b.contains_key(*k)).cloned().collect();
        let mut diffs = Vec::new();
        for key in &common {
            let ax = a[key];
            let bx = b[key];
            let differs = ["sky_info", "low_res_terrain"]
                .iter()
                .any(|&f| ax.get(f) != bx.get(f));
            if differs {
                let key_json = PyJson::Arr(vec![
                    PyJson::Str(key.0.clone()),
                    PyJson::Arr(key.1.iter().map(|&s| PyJson::Int(s)).collect()),
                    PyJson::Str(key.2.clone()),
                    PyJson::Int(key.3),
                ]);
                diffs.push(PyJson::obj([
                    ("identity", key_json),
                    (
                        "left",
                        PyJson::obj([
                            (
                                "sky_info",
                                ax.get("sky_info").cloned().unwrap_or(PyJson::Null),
                            ),
                            (
                                "low_res_terrain",
                                ax.get("low_res_terrain").cloned().unwrap_or(PyJson::Null),
                            ),
                        ]),
                    ),
                    (
                        "right",
                        PyJson::obj([
                            (
                                "sky_info",
                                bx.get("sky_info").cloned().unwrap_or(PyJson::Null),
                            ),
                            (
                                "low_res_terrain",
                                bx.get("low_res_terrain").cloned().unwrap_or(PyJson::Null),
                            ),
                        ]),
                    ),
                ]));
            }
        }
        result.insert(
            "skies".into(),
            PyJson::obj([
                ("compared", PyJson::Int(common.len() as i64)),
                ("changed", PyJson::Int(diffs.len() as i64)),
                (
                    "left_only_count",
                    PyJson::Int(a.keys().filter(|k| !b.contains_key(*k)).count() as i64),
                ),
                (
                    "right_only_count",
                    PyJson::Int(b.keys().filter(|k| !a.contains_key(*k)).count() as i64),
                ),
                ("differences", PyJson::Arr(diffs)),
            ]),
        );
    }

    if let (Some(lg), Some(rg)) = (left.get("geometry"), right.get("geometry")) {
        result.insert("geometry".into(), geometry::compare_geometry(lg, rg));
    }

    let _ = OrdF64(0.0);
    Ok(PyJson::Obj(result))
}
