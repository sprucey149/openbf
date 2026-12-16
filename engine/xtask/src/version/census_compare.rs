//! Typed census JSON comparison helpers for version census.

use super::{CensusDoc, ContentRow, EntityRow, MissionRow, SkyRow, SourceInfo, StaticCall};
use crate::json::Value;
use crate::version::geometry::{self, GeometryCompareDoc, NumVal};
use crate::version::sky::SkyVal;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FieldAtom {
    Int(i64),
    Str(String),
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
    fn from_parts(file: &str, scope: &[i64], kind: &str, name: &str, ordinal: i64) -> Self {
        Self {
            file: file.to_string(),
            scope: scope.to_vec(),
            kind: kind.to_string(),
            name: name.to_string(),
            ordinal,
        }
    }

    fn to_value(&self) -> Value {
        Value::Arr(vec![
            Value::Str(self.file.clone()),
            Value::Arr(self.scope.iter().map(|&s| Value::Int(s)).collect()),
            Value::Str(self.kind.clone()),
            Value::Str(self.name.clone()),
            Value::Int(self.ordinal),
        ])
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RowDiff<D> {
    pub identity: Value,
    pub left: D,
    pub right: D,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityDiffSide {
    pub base: Value,
    pub properties: Vec<(i64, Value)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MissionDiffSide {
    pub facts: Value,
    pub static_calls: Option<Vec<StaticCall>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CategoryCompare<R, D> {
    pub changed: i64,
    pub compared: i64,
    pub differences: Vec<RowDiff<D>>,
    pub left_only: Vec<R>,
    pub left_only_count: i64,
    pub right_only: Vec<R>,
    pub right_only_count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityKindCounts {
    pub changed: i64,
    pub compared: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueDiff {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absolute_delta: Option<NumVal>,
    pub field: Vec<FieldAtom>,
    pub identity: Value,
    pub left: Value,
    pub right: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueSummary {
    pub changed: i64,
    pub compared: i64,
    pub differences: Vec<ValueDiff>,
    pub left_only: i64,
    pub right_only: i64,
    pub unmeasured: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyDiffSide {
    pub low_res_terrain: BTreeMap<String, SkyVal>,
    pub sky_info: BTreeMap<String, SkyVal>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyDiff {
    pub identity: (String, Vec<i64>, String, i64),
    pub left: SkyDiffSide,
    pub right: SkyDiffSide,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyCompare {
    pub changed: i64,
    pub compared: i64,
    pub differences: Vec<SkyDiff>,
    pub left_only_count: i64,
    pub right_only_count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CensusCompareDoc {
    pub content: CategoryCompare<ContentRow, ()>,
    pub entities: CategoryCompare<EntityRow, EntityDiffSide>,
    pub entity_kinds: BTreeMap<String, EntityKindCounts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<GeometryCompareDoc>,
    pub left: SourceInfo,
    pub mission_static_values: ValueSummary,
    pub mission_values: ValueSummary,
    pub missions: CategoryCompare<MissionRow, MissionDiffSide>,
    pub properties: ValueSummary,
    pub property_order_changed: i64,
    pub right: SourceInfo,
    pub schema: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skies: Option<SkyCompare>,
}

fn contains_nm(value: &Value) -> bool {
    match value {
        Value::Str(s) => s == "NM",
        Value::Obj(entries) => entries.iter().any(|(_, v)| contains_nm(v)),
        Value::Arr(a) => a.iter().any(contains_nm),
        _ => false,
    }
}

fn row_props(row: &EntityRow) -> BTreeMap<FieldKey, Value> {
    let mut counts: BTreeMap<i64, i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (key, val) in &row.properties {
        let ord = *counts.get(key).unwrap_or(&0);
        counts.insert(*key, ord + 1);
        out.insert(vec![FieldAtom::Int(*key), FieldAtom::Int(ord)], val.clone());
    }
    out
}

fn collect_leaves(value: &Value, path: &mut Vec<FieldAtom>, out: &mut BTreeMap<FieldKey, Value>) {
    match value {
        Value::Obj(entries) => {
            for (k, v) in entries {
                path.push(FieldAtom::Str(k.clone()));
                collect_leaves(v, path, out);
                path.pop();
            }
        }
        Value::Arr(a) => {
            for (i, v) in a.iter().enumerate() {
                path.push(FieldAtom::Str(i.to_string()));
                collect_leaves(v, path, out);
                path.pop();
            }
        }
        Value::Null => {}
        leaf => {
            out.insert(path.clone(), leaf.clone());
        }
    }
}

fn row_leaves(value: &Value) -> BTreeMap<FieldKey, Value> {
    let mut out = BTreeMap::new();
    let mut path = Vec::new();
    collect_leaves(value, &mut path, &mut out);
    out
}

fn static_values(row: &MissionRow) -> BTreeMap<FieldKey, Value> {
    let mut counts: BTreeMap<(String, String), i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for call in row.static_calls.as_deref().unwrap_or(&[]) {
        let context = if call.function != "anonymous" {
            call.function.clone()
        } else {
            let parts: Vec<String> = call.prototype.iter().map(|x| x.to_string()).collect();
            format!("prototype_{}", parts.join("_"))
        };
        let id = (context.clone(), call.verb.clone());
        let ord = *counts.get(&id).unwrap_or(&0);
        counts.insert(id, ord + 1);
        let mut prefix = vec![
            FieldAtom::Str(context),
            FieldAtom::Str(call.verb.clone()),
            FieldAtom::Str(ord.to_string()),
        ];
        collect_leaves(&Value::Arr(call.arguments.clone()), &mut prefix, &mut out);
    }
    out
}

fn is_prefix(root: &[FieldAtom], key: &[FieldAtom]) -> bool {
    key.len() >= root.len() && &key[..root.len()] == root
}

pub(super) type ValuePair = (Value, BTreeMap<FieldKey, Value>, BTreeMap<FieldKey, Value>);

pub(super) fn value_summary(pairs: Vec<ValuePair>) -> ValueSummary {
    let mut compared = 0i64;
    let mut changed = 0i64;
    let mut unmeasured = 0i64;
    let mut left_only = 0i64;
    let mut right_only = 0i64;
    let mut differences = Vec::new();

    for (context, a_raw, b_raw) in pairs {
        let mut unknown_roots: BTreeSet<FieldKey> = BTreeSet::new();
        for (k, v) in a_raw.iter().chain(b_raw.iter()) {
            if *v == Value::Str("NM".into()) {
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

        let filter_known = |m: BTreeMap<FieldKey, Value>| -> BTreeMap<FieldKey, Value> {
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
                let absolute_delta = match (av, bv) {
                    (Value::Int(x), Value::Int(y)) => Some(NumVal::Int((x - y).abs())),
                    (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => Some(
                        NumVal::Float((av.as_f64().unwrap() - bv.as_f64().unwrap()).abs()),
                    ),
                    _ => None,
                };
                differences.push(ValueDiff {
                    absolute_delta,
                    field: key.clone(),
                    identity: context.clone(),
                    left: av.clone(),
                    right: bv.clone(),
                });
            }
        }
    }

    ValueSummary {
        changed,
        compared,
        differences,
        left_only,
        right_only,
        unmeasured,
    }
}

pub fn compare_docs(left: &CensusDoc, right: &CensusDoc) -> Result<CensusCompareDoc> {
    if left.source.game != right.source.game {
        bail!("compare editions of the same game");
    }

    // Entities
    let ent_a: BTreeMap<RowId, &EntityRow> = left
        .entities
        .iter()
        .map(|r| {
            (
                RowId::from_parts(&r.file, &r.scope, &r.kind, &r.name, r.ordinal),
                r,
            )
        })
        .collect();
    let ent_b: BTreeMap<RowId, &EntityRow> = right
        .entities
        .iter()
        .map(|r| {
            (
                RowId::from_parts(&r.file, &r.scope, &r.kind, &r.name, r.ordinal),
                r,
            )
        })
        .collect();
    let ent_common: Vec<RowId> = ent_a
        .keys()
        .filter(|k| ent_b.contains_key(*k))
        .cloned()
        .collect();
    let mut ent_diffs = Vec::new();
    let mut ent_diff_kinds: BTreeMap<&str, i64> = BTreeMap::new();
    for key in &ent_common {
        let ax = ent_a[key];
        let bx = ent_b[key];
        if ax.base != bx.base || ax.properties != bx.properties {
            *ent_diff_kinds.entry(key.kind.as_str()).or_insert(0) += 1;
            ent_diffs.push(RowDiff {
                identity: key.to_value(),
                left: EntityDiffSide {
                    base: ax.base.clone(),
                    properties: ax.properties.clone(),
                },
                right: EntityDiffSide {
                    base: bx.base.clone(),
                    properties: bx.properties.clone(),
                },
            });
        }
    }
    let ent_lo: Vec<EntityRow> = ent_a
        .iter()
        .filter(|(k, _)| !ent_b.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let ent_ro: Vec<EntityRow> = ent_b
        .iter()
        .filter(|(k, _)| !ent_a.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let entities = CategoryCompare {
        changed: ent_diffs.len() as i64,
        compared: ent_common.len() as i64,
        differences: ent_diffs,
        left_only_count: ent_lo.len() as i64,
        left_only: ent_lo,
        right_only_count: ent_ro.len() as i64,
        right_only: ent_ro,
    };

    let prop_pairs = ent_common
        .iter()
        .map(|k| (k.to_value(), row_props(ent_a[k]), row_props(ent_b[k])))
        .collect();
    let properties = value_summary(prop_pairs);
    let property_order_changed = ent_common
        .iter()
        .filter(|k| {
            let keys_of =
                |r: &EntityRow| -> Vec<i64> { r.properties.iter().map(|(pk, _)| *pk).collect() };
            keys_of(ent_a[*k]) != keys_of(ent_b[*k])
        })
        .count() as i64;
    let kinds: BTreeSet<&str> = ent_common.iter().map(|k| k.kind.as_str()).collect();
    let mut entity_kinds = BTreeMap::new();
    for kind in kinds {
        let compared = ent_common.iter().filter(|k| k.kind == kind).count() as i64;
        let changed = *ent_diff_kinds.get(kind).unwrap_or(&0);
        entity_kinds.insert(kind.to_string(), EntityKindCounts { changed, compared });
    }

    // Missions
    let mis_a: BTreeMap<RowId, &MissionRow> = left
        .missions
        .iter()
        .map(|r| {
            (
                RowId::from_parts(&r.file, &r.scope, &r.kind, &r.name, r.ordinal),
                r,
            )
        })
        .collect();
    let mis_b: BTreeMap<RowId, &MissionRow> = right
        .missions
        .iter()
        .map(|r| {
            (
                RowId::from_parts(&r.file, &r.scope, &r.kind, &r.name, r.ordinal),
                r,
            )
        })
        .collect();
    let mis_common: Vec<RowId> = mis_a
        .keys()
        .filter(|k| mis_b.contains_key(*k))
        .cloned()
        .collect();
    let mut mis_diffs = Vec::new();
    for key in &mis_common {
        let ax = mis_a[key];
        let bx = mis_b[key];
        if ax.facts != bx.facts || ax.static_calls != bx.static_calls {
            mis_diffs.push(RowDiff {
                identity: key.to_value(),
                left: MissionDiffSide {
                    facts: ax.facts.clone(),
                    static_calls: ax.static_calls.clone(),
                },
                right: MissionDiffSide {
                    facts: bx.facts.clone(),
                    static_calls: bx.static_calls.clone(),
                },
            });
        }
    }
    let mis_lo: Vec<MissionRow> = mis_a
        .iter()
        .filter(|(k, _)| !mis_b.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let mis_ro: Vec<MissionRow> = mis_b
        .iter()
        .filter(|(k, _)| !mis_a.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let missions = CategoryCompare {
        changed: mis_diffs.len() as i64,
        compared: mis_common.len() as i64,
        differences: mis_diffs,
        left_only_count: mis_lo.len() as i64,
        left_only: mis_lo,
        right_only_count: mis_ro.len() as i64,
        right_only: mis_ro,
    };

    let static_pairs = mis_common
        .iter()
        .map(|k| {
            (
                k.to_value(),
                static_values(mis_a[k]),
                static_values(mis_b[k]),
            )
        })
        .collect();
    let mission_static_values = value_summary(static_pairs);
    let val_pairs = mis_common
        .iter()
        .filter(|k| {
            mis_a[*k].facts != Value::Str("NM".into()) && mis_b[*k].facts != Value::Str("NM".into())
        })
        .map(|k| {
            (
                k.to_value(),
                row_leaves(&mis_a[k].facts),
                row_leaves(&mis_b[k].facts),
            )
        })
        .collect();
    let mission_values = value_summary(val_pairs);

    // Content
    let cnt_a: BTreeMap<RowId, &ContentRow> = left
        .content
        .iter()
        .map(|r| {
            (
                RowId::from_parts(&r.file, &r.scope, &r.kind, &r.name, r.ordinal),
                r,
            )
        })
        .collect();
    let cnt_b: BTreeMap<RowId, &ContentRow> = right
        .content
        .iter()
        .map(|r| {
            (
                RowId::from_parts(&r.file, &r.scope, &r.kind, &r.name, r.ordinal),
                r,
            )
        })
        .collect();
    let cnt_common = cnt_a.keys().filter(|k| cnt_b.contains_key(*k)).count() as i64;
    let cnt_lo: Vec<ContentRow> = cnt_a
        .iter()
        .filter(|(k, _)| !cnt_b.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let cnt_ro: Vec<ContentRow> = cnt_b
        .iter()
        .filter(|(k, _)| !cnt_a.contains_key(*k))
        .map(|(_, v)| (*v).clone())
        .collect();
    let content = CategoryCompare {
        changed: 0,
        compared: cnt_common,
        differences: Vec::new(),
        left_only_count: cnt_lo.len() as i64,
        left_only: cnt_lo,
        right_only_count: cnt_ro.len() as i64,
        right_only: cnt_ro,
    };

    // Skies
    let skies = match (&left.skies, &right.skies) {
        (Some(ls), Some(rs)) => {
            type SkyKey = (String, Vec<i64>, String, i64);
            fn index_skies(rows: &[SkyRow]) -> BTreeMap<(String, Vec<i64>, String, i64), &SkyRow> {
                rows.iter()
                    .map(|r| {
                        (
                            (r.file.clone(), r.scope.clone(), r.name.clone(), r.ordinal),
                            r,
                        )
                    })
                    .collect()
            }
            let a = index_skies(ls);
            let b = index_skies(rs);
            let common: Vec<SkyKey> = a.keys().filter(|k| b.contains_key(*k)).cloned().collect();
            let mut diffs = Vec::new();
            for key in &common {
                let ax = a[key];
                let bx = b[key];
                if ax.sky_info != bx.sky_info || ax.low_res_terrain != bx.low_res_terrain {
                    diffs.push(SkyDiff {
                        identity: key.clone(),
                        left: SkyDiffSide {
                            low_res_terrain: ax.low_res_terrain.clone(),
                            sky_info: ax.sky_info.clone(),
                        },
                        right: SkyDiffSide {
                            low_res_terrain: bx.low_res_terrain.clone(),
                            sky_info: bx.sky_info.clone(),
                        },
                    });
                }
            }
            Some(SkyCompare {
                changed: diffs.len() as i64,
                compared: common.len() as i64,
                differences: diffs,
                left_only_count: a.keys().filter(|k| !b.contains_key(*k)).count() as i64,
                right_only_count: b.keys().filter(|k| !a.contains_key(*k)).count() as i64,
            })
        }
        _ => None,
    };

    let geometry = match (&left.geometry, &right.geometry) {
        (Some(lg), Some(rg)) => Some(geometry::compare_geometry_sections(lg, rg)),
        _ => None,
    };

    Ok(CensusCompareDoc {
        content,
        entities,
        entity_kinds,
        geometry,
        left: left.source.clone(),
        mission_static_values,
        mission_values,
        missions,
        properties,
        property_order_changed,
        right: right.source.clone(),
        schema: 1,
        skies,
    })
}
