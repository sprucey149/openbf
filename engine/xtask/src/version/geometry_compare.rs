//! Typed geometry census comparison and unit tests.

use super::*;
use crate::json::num::fsum_unguarded;
use crate::json::Value;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyAtom {
    Str(String),
    Int(i64),
    Scope(Vec<i64>),
    Floats(Vec<OrdF64>),
}

impl KeyAtom {
    pub fn to_value(&self) -> Value {
        match self {
            KeyAtom::Str(s) => Value::Str(s.clone()),
            KeyAtom::Int(i) => Value::Int(*i),
            KeyAtom::Scope(v) => Value::Arr(v.iter().map(|&x| Value::Int(x)).collect()),
            KeyAtom::Floats(v) => Value::Arr(v.iter().map(|x| Value::Float(x.0)).collect()),
        }
    }
}

pub type GeomKey = Vec<KeyAtom>;

pub fn key_to_value(key: &GeomKey) -> Value {
    Value::Arr(key.iter().map(KeyAtom::to_value).collect())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeomDiff {
    pub fields: Vec<String>,
    pub identity: Value,
    pub left: BTreeMap<String, Value>,
    pub right: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollisionChanges {
    pub bounds_changed: i64,
    pub different_vertices: i64,
    pub largest_bounds_moves: Vec<(String, String, f64)>,
    pub order_only: i64,
    pub same_vertices_other_polygons: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldKindCounts {
    pub changed: i64,
    pub compared: i64,
    pub left_only: i64,
    pub right_only: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeomCategoryCompare {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_kind: Option<BTreeMap<String, WorldKindCounts>>,
    pub changed: i64,
    pub compared: i64,
    pub differences: Vec<GeomDiff>,
    pub field_changes: BTreeMap<String, i64>,
    pub left_only: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_nodes: Option<Vec<(Value, Value)>>,
    pub right_only: Vec<Value>,
    // 'N' (78) sorts before 'c' (99) in ASCII code-point order.
    #[serde(
        default,
        rename = "root_motion_NM",
        skip_serializing_if = "Option::is_none"
    )]
    pub root_motion_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_motion_changed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_motion_compared: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_changes: Option<CollisionChanges>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeometryCompareDoc {
    pub animations: GeomCategoryCompare,
    pub collision: GeomCategoryCompare,
    pub primitives: GeomCategoryCompare,
    pub routes: GeomCategoryCompare,
    pub terrain: GeomCategoryCompare,
    pub world: GeomCategoryCompare,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CountOrNm {
    Count(i64),
    Nm(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightSampleCompare {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_10cm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_1cm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_1m: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_1mm: Option<i64>,
    pub changed: CountOrNm,
    pub compared: CountOrNm,
    pub identity: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_grid_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_only: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_abs_metres: Option<NumVal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_abs_metres: Option<NumVal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_grid_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_only: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rms_metres: Option<NumVal>,
}

fn value_of<T: Serialize>(v: &T) -> Value {
    let text = json::to_string(v, Style::compact()).expect("typed value serializes");
    Value::parse(&text).expect("typed value parses")
}

fn index_by<T>(rows: &[T], mut base_key: impl FnMut(&T) -> GeomKey) -> BTreeMap<GeomKey, &T> {
    let mut counts: BTreeMap<GeomKey, i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for row in rows {
        let mut base = base_key(row);
        let idx = *counts.get(&base).unwrap_or(&0);
        counts.insert(base.clone(), idx + 1);
        base.push(KeyAtom::Int(idx));
        out.insert(base, row);
    }
    out
}

pub fn index_collision(rows: &[CollisionRow]) -> BTreeMap<GeomKey, &CollisionRow> {
    index_by(rows, |r| {
        vec![
            KeyAtom::Str(r.file.clone().unwrap_or_default()),
            KeyAtom::Scope(r.scope.clone().unwrap_or_default()),
            KeyAtom::Str(r.name.clone()),
            KeyAtom::Str(r.node.clone()),
        ]
    })
}

pub fn index_terrain(rows: &[TerrainRow]) -> BTreeMap<GeomKey, &TerrainRow> {
    index_by(rows, |r| {
        vec![
            KeyAtom::Str(r.file.clone().unwrap_or_default()),
            KeyAtom::Scope(r.scope.clone().unwrap_or_default()),
            KeyAtom::Str(r.name.clone()),
        ]
    })
}

fn index_primitives(rows: &[PrimitiveRow]) -> BTreeMap<GeomKey, &PrimitiveRow> {
    index_by(rows, |r| {
        vec![
            KeyAtom::Str(r.file.clone().unwrap_or_default()),
            KeyAtom::Scope(r.scope.clone().unwrap_or_default()),
            KeyAtom::Str(r.model.clone()),
            KeyAtom::Str(r.name.clone()),
        ]
    })
}

fn index_world(rows: &[WorldRow]) -> BTreeMap<GeomKey, &WorldRow> {
    index_by(rows, |r| {
        let mut key = vec![
            KeyAtom::Str(r.file.clone().unwrap_or_default()),
            KeyAtom::Scope(r.scope.clone().unwrap_or_default()),
            KeyAtom::Str(r.world.clone()),
            KeyAtom::Str(r.kind.clone()),
            KeyAtom::Str(r.name.clone()),
        ];
        if r.name.is_empty() {
            key.push(KeyAtom::Str(r.class.clone()));
            key.push(KeyAtom::Floats(
                r.transform.iter().copied().map(OrdF64).collect(),
            ));
        } else {
            key.push(KeyAtom::Str(String::new()));
            key.push(KeyAtom::Floats(Vec::new()));
        }
        key
    })
}

pub fn index_routes(rows: &[RouteRow]) -> BTreeMap<GeomKey, &RouteRow> {
    index_by(rows, |r| {
        vec![
            KeyAtom::Str(r.file.clone().unwrap_or_default()),
            KeyAtom::Scope(r.scope.clone().unwrap_or_default()),
            KeyAtom::Str(r.name.clone()),
        ]
    })
}

fn index_animations(rows: &[AnimationRow]) -> BTreeMap<GeomKey, &AnimationRow> {
    index_by(rows, |r| {
        vec![
            KeyAtom::Str(r.file.clone().unwrap_or_default()),
            KeyAtom::Scope(r.scope.clone().unwrap_or_default()),
            KeyAtom::Str(r.bank.clone()),
            KeyAtom::Int(r.name_crc),
        ]
    })
}

pub type PairedCollisions<T> = (
    BTreeMap<GeomKey, T>,
    BTreeMap<GeomKey, T>,
    Vec<(GeomKey, GeomKey)>,
);

pub fn pair_collision_indexes<T: Clone>(
    left: &BTreeMap<GeomKey, T>,
    right: &BTreeMap<GeomKey, T>,
) -> PairedCollisions<T> {
    let a = left.clone();
    let mut b = right.clone();
    let mut groups: BTreeMap<GeomKey, [Vec<GeomKey>; 2]> = BTreeMap::new();
    for key in a.keys() {
        if !b.contains_key(key) {
            groups.entry(key[..3].to_vec()).or_default()[0].push(key.clone());
        }
    }
    for key in b.keys() {
        if !a.contains_key(key) {
            groups.entry(key[..3].to_vec()).or_default()[1].push(key.clone());
        }
    }
    let mut renamed = Vec::new();
    for [aa, bb] in groups.into_values() {
        if aa.len() == 1 && bb.len() == 1 {
            let x = aa[0].clone();
            let y = bb[0].clone();
            if let Some(val) = b.remove(&y) {
                b.insert(x.clone(), val);
                renamed.push((x, y));
            }
        }
    }
    renamed.sort();
    (a, b, renamed)
}

pub fn collision_changes(
    a: &BTreeMap<GeomKey, &CollisionRow>,
    b: &BTreeMap<GeomKey, &CollisionRow>,
    keys: &[GeomKey],
) -> CollisionChanges {
    let mut order_only = 0i64;
    let mut same_verts = 0i64;
    let mut diff_verts = 0i64;
    let mut moves: Vec<(String, String, f64)> = Vec::new();
    for key in keys {
        let x = a[key];
        let y = b[key];
        if x.positions_sha256 == y.positions_sha256 && x.topology_sha256 == y.topology_sha256 {
            continue;
        }
        if x.surface_sha256 == y.surface_sha256 {
            order_only += 1;
        } else if x.vertex_set_sha256 == y.vertex_set_sha256 {
            same_verts += 1;
        } else {
            diff_verts += 1;
        }
        let delta = x
            .bounds
            .iter()
            .zip(y.bounds.iter())
            .map(|(u, v)| (u - v).abs())
            .fold(0.0f64, f64::max);
        if delta != 0.0 {
            let file = match &key[0] {
                KeyAtom::Str(s) => s.clone(),
                _ => String::new(),
            };
            moves.push((file, x.name.clone(), delta));
        }
    }
    let bounds_changed = moves.len() as i64;
    moves.sort_by(|l, r| {
        (-l.2)
            .total_cmp(&(-r.2))
            .then_with(|| l.0.cmp(&r.0))
            .then_with(|| l.1.cmp(&r.1))
    });
    moves.truncate(10);
    CollisionChanges {
        bounds_changed,
        different_vertices: diff_verts,
        largest_bounds_moves: moves,
        order_only,
        same_vertices_other_polygons: same_verts,
    }
}

type FieldGetter<T> = (&'static str, fn(&T) -> Value);

fn compare_category<T>(
    a: &BTreeMap<GeomKey, &T>,
    b: &BTreeMap<GeomKey, &T>,
    fields: &[FieldGetter<T>],
) -> (Vec<GeomKey>, GeomCategoryCompare) {
    let keys: Vec<GeomKey> = a.keys().filter(|k| b.contains_key(*k)).cloned().collect();
    let mut differences = Vec::new();
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for key in &keys {
        let ax = a[key];
        let bx = b[key];
        let mut changed_names = Vec::new();
        let mut lo = BTreeMap::new();
        let mut ro = BTreeMap::new();
        for &(fname, get) in fields {
            let av = get(ax);
            let bv = get(bx);
            if av != bv {
                changed_names.push(fname.to_string());
                *counts.entry(fname.to_string()).or_insert(0) += 1;
                lo.insert(fname.to_string(), av);
                ro.insert(fname.to_string(), bv);
            }
        }
        if !changed_names.is_empty() {
            differences.push(GeomDiff {
                fields: changed_names,
                identity: key_to_value(key),
                left: lo,
                right: ro,
            });
        }
    }
    let left_only: Vec<Value> = a
        .keys()
        .filter(|k| !b.contains_key(*k))
        .map(key_to_value)
        .collect();
    let right_only: Vec<Value> = b
        .keys()
        .filter(|k| !a.contains_key(*k))
        .map(key_to_value)
        .collect();
    let cat = GeomCategoryCompare {
        by_kind: None,
        changed: differences.len() as i64,
        compared: keys.len() as i64,
        differences,
        field_changes: counts,
        left_only,
        renamed_nodes: None,
        right_only,
        root_motion_nm: None,
        root_motion_changed: None,
        root_motion_compared: None,
        surface_changes: None,
    };
    (keys, cat)
}

pub fn compare_geometry_sections(
    left: &GeometrySection,
    right: &GeometrySection,
) -> GeometryCompareDoc {
    // Collision
    let (ca, cb, renamed) = pair_collision_indexes(
        &index_collision(&left.collision),
        &index_collision(&right.collision),
    );
    let coll_fields: &[FieldGetter<CollisionRow>] = &[
        ("vertices", |r| Value::Int(r.vertices)),
        ("polygons", |r| Value::Int(r.polygons)),
        ("fan_triangles", |r| Value::Int(r.fan_triangles)),
        ("bounds", |r| value_of(&r.bounds)),
        ("positions_sha256", |r| {
            Value::Str(r.positions_sha256.clone())
        }),
        ("topology_sha256", |r| Value::Str(r.topology_sha256.clone())),
        ("surface_sha256", |r| Value::Str(r.surface_sha256.clone())),
        ("vertex_set_sha256", |r| {
            Value::Str(r.vertex_set_sha256.clone())
        }),
    ];
    let (ckeys, mut collision) = compare_category(&ca, &cb, coll_fields);
    collision.surface_changes = Some(collision_changes(&ca, &cb, &ckeys));
    collision.renamed_nodes = Some(
        renamed
            .into_iter()
            .map(|(x, y)| (key_to_value(&x), key_to_value(&y)))
            .collect(),
    );

    // Primitives
    let pa = index_primitives(&left.primitives);
    let pb = index_primitives(&right.primitives);
    let prim_fields: &[FieldGetter<PrimitiveRow>] = &[
        ("parent", |r| Value::Str(r.parent.clone())),
        ("transform", |r| value_of(&r.transform)),
        ("kind", |r| Value::Int(r.kind)),
        ("dimensions", |r| value_of(&r.dimensions)),
        ("mask", |r| Value::Int(r.mask)),
    ];
    let (_, primitives) = compare_category(&pa, &pb, prim_fields);

    // World
    let wa = index_world(&left.world);
    let wb = index_world(&right.world);
    let world_fields: &[FieldGetter<WorldRow>] = &[
        ("class", |r| Value::Str(r.class.clone())),
        ("transform", |r| value_of(&r.transform)),
        ("properties", |r| value_of(&r.properties)),
        ("size", |r| {
            r.size.as_ref().map(value_of).unwrap_or(Value::Null)
        }),
        ("flags", |r| r.flags.map(Value::Int).unwrap_or(Value::Null)),
    ];
    let (wkeys, mut world) = compare_category(&wa, &wb, world_fields);
    let mut by_kind = BTreeMap::new();
    for kind in ["inst", "regn", "Hint", "BARR"] {
        let compared = wkeys.iter().filter(|k| wa[*k].kind == kind).count() as i64;
        let changed = wkeys
            .iter()
            .filter(|k| {
                wa[*k].kind == kind
                    && world_fields
                        .iter()
                        .any(|(_, get)| get(wa[*k]) != get(wb[*k]))
            })
            .count() as i64;
        let left_only = wa
            .iter()
            .filter(|(k, v)| !wb.contains_key(*k) && v.kind == kind)
            .count() as i64;
        let right_only = wb
            .iter()
            .filter(|(k, v)| !wa.contains_key(*k) && v.kind == kind)
            .count() as i64;
        by_kind.insert(
            kind.to_string(),
            WorldKindCounts {
                changed,
                compared,
                left_only,
                right_only,
            },
        );
    }
    world.by_kind = Some(by_kind);

    // Routes
    let ra = index_routes(&left.routes);
    let rb = index_routes(&right.routes);
    let route_fields: &[FieldGetter<RouteRow>] = &[("sha256", |r| Value::Str(r.sha256.clone()))];
    let (_, routes) = compare_category(&ra, &rb, route_fields);

    // Terrain
    let ta = index_terrain(&left.terrain);
    let tb = index_terrain(&right.terrain);
    let terrain_fields: &[FieldGetter<TerrainRow>] = &[
        ("heightfield", |r| Value::Int(r.heightfield)),
        ("grid_size", |r| {
            r.grid_size.map(Value::Int).unwrap_or(Value::Null)
        }),
        ("grid_unit", |r| {
            r.grid_unit.map(Value::Float).unwrap_or(Value::Null)
        }),
        ("height_scale", |r| {
            r.height_scale.map(Value::Float).unwrap_or(Value::Null)
        }),
        ("samples", |r| {
            r.samples.map(Value::Int).unwrap_or(Value::Null)
        }),
        ("heights_sha256", |r| {
            r.heights_sha256
                .clone()
                .map(Value::Str)
                .unwrap_or(Value::Null)
        }),
        ("cutters", |r| {
            r.cutters.map(Value::Int).unwrap_or(Value::Null)
        }),
        ("cutters_sha256", |r| {
            r.cutters_sha256
                .clone()
                .map(Value::Str)
                .unwrap_or(Value::Null)
        }),
    ];
    let (_, terrain) = compare_category(&ta, &tb, terrain_fields);

    // Animations
    let aa = index_animations(&left.animations);
    let ab = index_animations(&right.animations);
    let anim_fields: &[FieldGetter<AnimationRow>] = &[
        ("frames", |r| Value::Int(r.frames)),
        ("bones", |r| Value::Int(r.bones)),
        ("roots", |r| value_of(&r.roots)),
    ];
    let (akeys, mut animations) = compare_category(&aa, &ab, anim_fields);
    fn motion(row: &AnimationRow) -> Vec<&AnimRoot> {
        row.roots.iter().filter(|r| r.name == "DummyRoot").collect()
    }
    let root_keys: Vec<&GeomKey> = akeys
        .iter()
        .filter(|k| !motion(aa[*k]).is_empty() && !motion(ab[*k]).is_empty())
        .collect();
    let rm_changed = root_keys
        .iter()
        .filter(|k| motion(aa[**k]) != motion(ab[**k]))
        .count() as i64;
    animations.root_motion_compared = Some(root_keys.len() as i64);
    animations.root_motion_changed = Some(rm_changed);
    animations.root_motion_nm = Some((akeys.len() - root_keys.len()) as i64);

    GeometryCompareDoc {
        animations,
        collision,
        primitives,
        routes,
        terrain,
        world,
    }
}

pub fn compare_height_rows(left: &[TerrainRow], right: &[TerrainRow]) -> Vec<HeightSampleCompare> {
    let a = index_terrain(left);
    let b = index_terrain(right);
    let mut out = Vec::new();
    for key in a.keys().filter(|k| b.contains_key(*k)) {
        let x = a[key];
        let y = b[key];
        let identity = key_to_value(key);
        if x.heightfield == 0 || y.heightfield == 0 {
            out.push(HeightSampleCompare {
                above_10cm: None,
                above_1cm: None,
                above_1m: None,
                above_1mm: None,
                changed: CountOrNm::Count(0),
                compared: CountOrNm::Count(0),
                identity,
                left_grid_size: None,
                left_only: Some(x.samples.unwrap_or(0)),
                max_abs_metres: None,
                mean_abs_metres: None,
                reason: None,
                right_grid_size: None,
                right_only: Some(y.samples.unwrap_or(0)),
                rms_metres: None,
            });
        } else if x.grid_unit != y.grid_unit {
            out.push(HeightSampleCompare {
                above_10cm: None,
                above_1cm: None,
                above_1m: None,
                above_1mm: None,
                changed: CountOrNm::Nm("NM".into()),
                compared: CountOrNm::Nm("NM".into()),
                identity,
                left_grid_size: None,
                left_only: None,
                max_abs_metres: None,
                mean_abs_metres: None,
                reason: Some("different_grid_spacing".into()),
                right_grid_size: None,
                right_only: None,
                rms_metres: None,
            });
        } else {
            let n = x.grid_size.unwrap_or(0);
            let m = y.grid_size.unwrap_or(0);
            let offset = (m - n).div_euclid(2);
            let xs = x.samples_data.as_deref().unwrap_or(&[]);
            let ys = y.samples_data.as_deref().unwrap_or(&[]);
            let mut diffs = Vec::new();
            for z in 0..n {
                for i in 0..n {
                    let j = i + offset;
                    let k = z + offset;
                    if (0..m).contains(&j) && (0..m).contains(&k) {
                        let xv = xs[(z * n + i) as usize];
                        let yv = ys[(k * m + j) as usize];
                        diffs.push((xv - yv).abs());
                    }
                }
            }
            let compared = diffs.len() as i64;
            let changed = diffs.iter().filter(|&&v| v != 0.0).count() as i64;
            let max_abs = diffs.iter().copied().fold(0.0f64, f64::max);
            let mean_abs = if diffs.is_empty() {
                0.0
            } else {
                fsum_unguarded(diffs.iter().copied()) / diffs.len() as f64
            };
            let rms = if diffs.is_empty() {
                0.0
            } else {
                (fsum_unguarded(diffs.iter().map(|&v| v * v)) / diffs.len() as f64).sqrt()
            };
            let num = |v: f64| {
                if diffs.is_empty() {
                    NumVal::Int(0)
                } else {
                    NumVal::Float(v)
                }
            };
            out.push(HeightSampleCompare {
                above_10cm: Some(diffs.iter().filter(|&&v| v > 0.1).count() as i64),
                above_1cm: Some(diffs.iter().filter(|&&v| v > 0.01).count() as i64),
                above_1m: Some(diffs.iter().filter(|&&v| v > 1.0).count() as i64),
                above_1mm: Some(diffs.iter().filter(|&&v| v > 0.001).count() as i64),
                changed: CountOrNm::Count(changed),
                compared: CountOrNm::Count(compared),
                identity,
                left_grid_size: Some(n),
                left_only: Some(n * n - compared),
                max_abs_metres: Some(num(max_abs)),
                mean_abs_metres: Some(num(mean_abs)),
                reason: None,
                right_grid_size: Some(m),
                right_only: Some(m * m - compared),
                rms_metres: Some(num(rms)),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], p: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + p.len() + 3);
        out.extend_from_slice(tag);
        out.extend_from_slice(&(p.len() as u32).to_le_bytes());
        out.extend_from_slice(p);
        let pad = (4 - (p.len() % 4)) % 4;
        out.resize(out.len() + pad, 0);
        out
    }

    #[test]
    fn collision_detects_shape_change_with_equal_counts_and_bounds() {
        let mesh = |mid: f32| -> Vec<u8> {
            let mut info = Vec::new();
            for v in [4u32, 0, 1, 4] {
                info.extend_from_slice(&v.to_le_bytes());
            }
            for f in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
                info.extend_from_slice(&f.to_le_bytes());
            }
            let mut posi = Vec::new();
            for f in [
                0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, mid, 1.0, 1.0, 0.0, 1.0, 0.0,
            ] {
                posi.extend_from_slice(&f.to_le_bytes());
            }
            let mut leaf = vec![4u8, 0, 0, 0, 0, 0, 0];
            for idx in [0u16, 1, 2, 3] {
                leaf.extend_from_slice(&idx.to_le_bytes());
            }
            let mut out = Vec::new();
            out.extend(chunk(b"NAME", b"wall\0"));
            out.extend(chunk(b"NODE", b"root\0"));
            out.extend(chunk(b"INFO", &info));
            out.extend(chunk(b"POSI", &posi));
            out.extend(chunk(b"TREE", &chunk(b"LEAF", &leaf)));
            out
        };
        let a = &parse_collision(&mesh(1.0)).unwrap()[0];
        let b = &parse_collision(&mesh(0.75)).unwrap()[0];
        assert_eq!(a.fan_triangles, 2);
        assert_eq!(a.bounds, b.bounds);
        assert_ne!(a.positions_sha256, b.positions_sha256);
    }

    #[test]
    fn surface_digest_ignores_ordering_but_sees_shape_and_winding() {
        let (a, b, c, d) = (
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        );
        let base = surface_digest(&[a, b, c, d], &[vec![0, 1, 2], vec![0, 2, 3]]);
        let renumbered = surface_digest(&[d, c, b, a], &[vec![3, 0, 1], vec![1, 2, 3]]);
        assert_eq!(
            base,
            surface_digest(&[a, b, c, d], &[vec![0, 2, 3], vec![1, 2, 0]])
        );
        assert_ne!(
            base,
            surface_digest(&[a, b, c, d], &[vec![2, 1, 0], vec![0, 2, 3]])
        );
        assert_ne!(
            base,
            surface_digest(&[a, b, [1.0, 1.0, 0.5], d], &[vec![0, 1, 2], vec![0, 2, 3]])
        );
        assert_eq!(
            renumbered,
            surface_digest(&[d, c, b, a], &[vec![1, 2, 3], vec![3, 0, 1]])
        );
    }

    #[test]
    fn renamed_collision_nodes_pair_only_within_unique_mesh_scope() {
        let mk = |scope: i64, node: &str| -> GeomKey {
            vec![
                KeyAtom::Str("a.lvl".into()),
                KeyAtom::Scope(vec![scope]),
                KeyAtom::Str("wall".into()),
                KeyAtom::Str(node.into()),
                KeyAtom::Int(0),
            ]
        };
        let key = mk(1, "ps2_node");
        let renamed = mk(1, "pc_node");
        let left = BTreeMap::from([(key.clone(), 1)]);
        let right = BTreeMap::from([(renamed.clone(), 2)]);
        let (a, b, pairs) = pair_collision_indexes(&left, &right);
        assert_eq!(a, BTreeMap::from([(key.clone(), 1)]));
        assert_eq!(b, BTreeMap::from([(key.clone(), 2)]));
        assert_eq!(pairs, vec![(key.clone(), renamed.clone())]);

        let wrong_scope = mk(2, "pc_node");
        assert!(
            pair_collision_indexes(&left, &BTreeMap::from([(wrong_scope, 2)]))
                .2
                .is_empty()
        );

        let ambiguous = mk(1, "pc_other");
        assert!(pair_collision_indexes(
            &left,
            &BTreeMap::from([(renamed.clone(), 2), (ambiguous, 3)])
        )
        .2
        .is_empty());
        assert!(
            pair_collision_indexes(&left, &BTreeMap::from([(key, 2), (renamed, 3)]))
                .2
                .is_empty()
        );
    }

    #[test]
    fn collision_changes_split_by_what_differs() {
        let row = |n: &str, pos: &str, surf: &str, verts: &str, bounds: [f64; 2]| CollisionRow {
            bounds: bounds.to_vec(),
            fan_triangles: 0,
            file: None,
            name: n.into(),
            node: String::new(),
            ordinal: None,
            polygons: 0,
            positions_sha256: pos.into(),
            scope: None,
            surface_sha256: surf.into(),
            topology_sha256: "t".into(),
            vertex_set_sha256: verts.into(),
            vertices: 0,
        };
        let k = |s: &str| vec![KeyAtom::Str("f".into()), KeyAtom::Str(s.into())];
        let a_owned = BTreeMap::from([
            (k("same"), row("same", "p", "s", "v", [0.0, 1.0])),
            (k("order"), row("order", "p", "s", "v", [0.0, 1.0])),
            (k("poly"), row("poly", "p", "s", "v", [0.0, 1.0])),
            (k("moved"), row("moved", "p", "s", "v", [0.0, 1.0])),
        ]);
        let b_owned = BTreeMap::from([
            (k("same"), row("same", "p", "s", "v", [0.0, 1.0])),
            (k("order"), row("order", "q", "s", "v", [0.0, 1.0])),
            (k("poly"), row("poly", "q", "other", "v", [0.0, 1.0])),
            (k("moved"), row("moved", "q", "other", "w", [0.0, 3.0])),
        ]);
        let a: BTreeMap<GeomKey, &CollisionRow> =
            a_owned.iter().map(|(k, v)| (k.clone(), v)).collect();
        let b: BTreeMap<GeomKey, &CollisionRow> =
            b_owned.iter().map(|(k, v)| (k.clone(), v)).collect();
        let keys: Vec<GeomKey> = a.keys().cloned().collect();
        let out = collision_changes(&a, &b, &keys);
        assert_eq!(out.order_only, 1);
        assert_eq!(out.same_vertices_other_polygons, 1);
        assert_eq!(out.different_vertices, 1);
        assert_eq!(out.bounds_changed, 1);
        assert_eq!(
            out.largest_bounds_moves,
            vec![("f".into(), "moved".into(), 2.0)]
        );
    }

    #[test]
    fn primitive_inherits_mask_but_records_own_mask() {
        let mut info = b"crate\0".to_vec();
        info.extend_from_slice(&2u32.to_le_bytes());
        let mut body = chunk(b"INFO", &info);
        for i in 0..2 {
            body.extend(chunk(b"NAME", format!("p{i}\0").as_bytes()));
            if i == 0 {
                body.extend(chunk(b"MASK", &[0x03]));
            }
            let mut data = 4u32.to_le_bytes().to_vec();
            for f in [1.0f32, 2.0, 3.0] {
                data.extend_from_slice(&f.to_le_bytes());
            }
            body.extend(chunk(b"DATA", &data));
        }
        let rows = parse_primitives(&body).unwrap();
        assert_eq!(rows.iter().map(|r| r.mask).collect::<Vec<_>>(), vec![3, 3]);
        assert_eq!(
            rows.iter().map(|r| r.mask_own).collect::<Vec<_>>(),
            vec![1, 0]
        );
    }

    #[test]
    fn rle_bounds_and_animation_signed_wrap() {
        assert_eq!(rle(&[0x81, 0x05, 0x00, 0x07], 3).unwrap(), vec![5, 5, 7]);
        assert!(rle(&[0xff, 0x00], 16).is_err());

        let mut sbuf = 32767i16.to_le_bytes().to_vec();
        sbuf.extend_from_slice(&[0x01, 0x80, 0x02, 0x81, 0x00, 0x00]);
        assert_eq!(
            stream(&sbuf, 0, 5).unwrap(),
            vec![32767, -32768, -32768, -32768, 0]
        );
        assert!(stream(&[0, 0, 0x80, 0], 0, 2).is_err());
    }

    #[test]
    fn height_grid_patch_order_and_scale() {
        let mut info = Vec::new();
        for f in [8.0f32, 0.5, 0.0, 10.0] {
            info.extend_from_slice(&f.to_le_bytes());
        }
        for u in [32u16, 8, 16, 9, 16, 0] {
            info.extend_from_slice(&u.to_le_bytes());
        }
        let mut hexp = Vec::new();
        for _ in 0..4 {
            hexp.extend_from_slice(&[1u8, 0, 0, 0, 0, 0, 0, 0]);
        }
        let mut hgt8 = Vec::new();
        for v in [1u8, 1, 2, 2, 3, 3, 4, 4] {
            hgt8.push(0xff);
            hgt8.push(v);
        }
        let mut body = chunk(b"NAME", b"map\0");
        body.extend(chunk(b"INFO", &info));
        body.extend(chunk(b"HEXP", &hexp));
        body.extend(chunk(b"HGT8", &hgt8));

        let row = &parse_terrain(&body, true).unwrap()[0];
        assert_eq!(row.samples, Some(1024));
        let samples = row.samples_data.as_deref().unwrap();
        let corners: Vec<f64> = [(0, 0), (16, 0), (0, 16), (16, 16)]
            .into_iter()
            .map(|(x, z)| samples[z * 32 + x])
            .collect();
        assert_eq!(corners, vec![1.0, 2.0, 3.0, 4.0]);
        assert!(parse_terrain(&body, false).unwrap()[0]
            .samples_data
            .is_none());
    }

    #[test]
    fn animation_root_stream_and_duration() {
        let mut mina = Vec::new();
        mina.extend_from_slice(&1u64.to_le_bytes());
        mina.extend_from_slice(&123u32.to_le_bytes());
        mina.extend_from_slice(&2u16.to_le_bytes());
        mina.extend_from_slice(&1u16.to_le_bytes());

        let mut track = Vec::new();
        for u in [crc32_lower("DummyRoot"), 0, 0, 0, 0, 0, 3, 3] {
            track.extend_from_slice(&u.to_le_bytes());
        }
        for f in [1.0f32, 0.0, 0.0, 2.0] {
            track.extend_from_slice(&f.to_le_bytes());
        }
        let mut tada = 0i16.to_le_bytes().to_vec();
        tada.push(1);
        tada.extend_from_slice(&0i16.to_le_bytes());
        tada.push(0);

        let mut data = b"SMNA".to_vec();
        for u in [0u32, 8, 1, tada.len() as u32] {
            data.extend_from_slice(&u.to_le_bytes());
        }
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&[0u8; 2]);
        data.extend(chunk(b"MINA", &mina));
        data.extend(chunk(b"TNJA", &track));
        data.extend(chunk(b"TADA", &tada));

        let mut body = chunk(b"NAME", b"human\0");
        body.extend(chunk(b"BIN_", &data));

        let a = &parse_animations(&body, "bf1").unwrap()[0];
        let b = &parse_animations(&body, "bf2").unwrap()[0];
        assert_eq!(a.roots[0].delta, vec![2.0, 0.0, 0.0]);
        assert_eq!(a.duration_seconds, NumVal::Float(2.0 / 30.0));
        assert_eq!(b.duration_seconds, NumVal::Float(1.0 / 30.0));
    }

    #[test]
    fn unnamed_placement_reordering_does_not_invent_differences() {
        let row = |cls: &str, x: f64| WorldRow {
            class: cls.into(),
            file: Some("a.lvl".into()),
            flags: None,
            kind: "inst".into(),
            name: String::new(),
            ordinal: None,
            properties: vec![],
            scope: Some(vec![]),
            size: None,
            transform: vec![x; 12],
            world: "map".into(),
        };
        let a = row("crate", 1.0);
        let b = row("wall", 2.0);
        let sec = |w: Vec<WorldRow>| GeometrySection {
            world: w,
            ..Default::default()
        };
        let res = compare_geometry_sections(
            &sec(vec![a.clone(), b.clone()]),
            &sec(vec![b.clone(), a.clone()]),
        );
        assert_eq!(res.world.compared, 2);
        assert_eq!(res.world.changed, 0);

        let res2 =
            compare_geometry_sections(&sec(vec![a, b.clone()]), &sec(vec![b, row("crate", 3.0)]));
        assert_eq!(res2.world.compared, 1);
        assert_eq!(res2.world.changed, 0);
        assert_eq!(res2.world.left_only.len(), 1);
        assert_eq!(res2.world.right_only.len(), 1);
    }

    #[test]
    fn height_comparison_uses_world_coordinates() {
        let make = |size: i64, samples: Vec<f64>| TerrainRow {
            samples_data: Some(samples),
            cutters: None,
            cutters_sha256: None,
            file: Some("map.lvl".into()),
            grid_size: Some(size),
            grid_unit: Some(1.0),
            height_scale: None,
            heightfield: 1,
            heights_sha256: None,
            max_height: None,
            min_height: None,
            name: "map".into(),
            ordinal: None,
            samples: None,
            scope: Some(vec![]),
        };
        let a = make(2, vec![1.0, 2.0, 3.0, 4.0]);
        let mut bs = vec![0.0; 16];
        bs[5] = 1.0;
        bs[6] = 2.0;
        bs[9] = 3.0;
        bs[10] = 4.0;
        let b = make(4, bs);
        let res = &compare_height_rows(&[a], &[b])[0];
        assert_eq!(res.compared, CountOrNm::Count(4));
        assert_eq!(res.changed, CountOrNm::Count(0));
        assert_eq!(res.right_only, Some(12));
    }

    #[test]
    fn height_mean_and_rms_with_inf_are_nan_like_old_sum() {
        let make = |samples: Vec<f64>| TerrainRow {
            samples_data: Some(samples),
            cutters: None,
            cutters_sha256: None,
            file: Some("map.lvl".into()),
            grid_size: Some(2),
            grid_unit: Some(1.0),
            height_scale: None,
            heightfield: 1,
            heights_sha256: None,
            max_height: None,
            min_height: None,
            name: "map".into(),
            ordinal: None,
            samples: None,
            scope: Some(vec![]),
        };
        let a = make(vec![f64::INFINITY, 0.0, 0.0, 0.0]);
        let b = make(vec![0.0; 4]);
        let res = &compare_height_rows(&[a], &[b])[0];
        // Plain sum gives inf here; the old compensated sum gave NaN.
        let nan = |v: Option<NumVal>| matches!(v, Some(NumVal::Float(f)) if f.is_nan());
        assert!(nan(res.mean_abs_metres), "mean {:?}", res.mean_abs_metres);
        assert!(nan(res.rms_metres), "rms {:?}", res.rms_metres);
    }
}
