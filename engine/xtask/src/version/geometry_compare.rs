//! Geometry census comparison and unit tests.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeyAtom {
    Str(String),
    Int(i64),
    Scope(Vec<i64>),
    Floats(Vec<OrdF64>),
}

impl KeyAtom {
    fn to_json(&self) -> PyJson {
        match self {
            KeyAtom::Str(s) => PyJson::Str(s.clone()),
            KeyAtom::Int(i) => PyJson::Int(*i),
            KeyAtom::Scope(v) => PyJson::Arr(v.iter().map(|&x| PyJson::Int(x)).collect()),
            KeyAtom::Floats(v) => PyJson::Arr(v.iter().map(|x| PyJson::Float(x.0)).collect()),
        }
    }
}

pub type GeomKey = Vec<KeyAtom>;

pub fn key_to_json(key: &GeomKey) -> PyJson {
    PyJson::Arr(key.iter().map(KeyAtom::to_json).collect())
}

fn identity_fields(category: &str) -> &'static [&'static str] {
    match category {
        "collision" => &["name", "node"],
        "primitives" => &["model", "name"],
        "world" => &["world", "kind", "name"],
        "routes" => &["name"],
        "terrain" => &["name"],
        "animations" => &["bank", "name_crc"],
        _ => &[],
    }
}

fn compare_fields(category: &str) -> &'static [&'static str] {
    match category {
        "collision" => &[
            "vertices",
            "polygons",
            "fan_triangles",
            "bounds",
            "positions_sha256",
            "topology_sha256",
            "surface_sha256",
            "vertex_set_sha256",
        ],
        "primitives" => &["parent", "transform", "kind", "dimensions", "mask"],
        "world" => &["class", "transform", "properties", "size", "flags"],
        "routes" => &["sha256"],
        "terrain" => &[
            "heightfield",
            "grid_size",
            "grid_unit",
            "height_scale",
            "samples",
            "heights_sha256",
            "cutters",
            "cutters_sha256",
        ],
        "animations" => &["frames", "bones", "roots"],
        _ => &[],
    }
}

pub fn indexed_rows<'a>(rows: &'a [PyJson], category: &str) -> BTreeMap<GeomKey, &'a PyJson> {
    let mut counts: BTreeMap<GeomKey, i64> = BTreeMap::new();
    let mut out = BTreeMap::new();
    let fields = identity_fields(category);
    for row in rows {
        let file = row
            .get("file")
            .and_then(PyJson::as_str)
            .unwrap_or("")
            .to_string();
        let scope: Vec<i64> = row
            .get("scope")
            .and_then(PyJson::as_arr)
            .map(|a| a.iter().filter_map(PyJson::as_i64).collect())
            .unwrap_or_default();
        let mut base = Vec::with_capacity(2 + fields.len() + 3);
        base.push(KeyAtom::Str(file));
        base.push(KeyAtom::Scope(scope));
        for &f in fields {
            match row.get(f) {
                Some(PyJson::Int(i)) => base.push(KeyAtom::Int(*i)),
                Some(PyJson::Str(s)) => base.push(KeyAtom::Str(s.clone())),
                _ => base.push(KeyAtom::Str(String::new())),
            }
        }
        if category == "world" {
            let empty_name = row
                .get("name")
                .and_then(PyJson::as_str)
                .unwrap_or("")
                .is_empty();
            if empty_name {
                let cls = row
                    .get("class")
                    .and_then(PyJson::as_str)
                    .unwrap_or("")
                    .to_string();
                let xfrm: Vec<OrdF64> = row
                    .get("transform")
                    .and_then(PyJson::as_arr)
                    .map(|a| a.iter().filter_map(PyJson::as_f64).map(OrdF64).collect())
                    .unwrap_or_default();
                base.push(KeyAtom::Str(cls));
                base.push(KeyAtom::Floats(xfrm));
            } else {
                base.push(KeyAtom::Str(String::new()));
                base.push(KeyAtom::Floats(Vec::new()));
            }
        }
        let idx = *counts.get(&base).unwrap_or(&0);
        counts.insert(base.clone(), idx + 1);
        base.push(KeyAtom::Int(idx));
        out.insert(base, row);
    }
    out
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
    a: &BTreeMap<GeomKey, &PyJson>,
    b: &BTreeMap<GeomKey, &PyJson>,
    keys: &[GeomKey],
) -> PyJson {
    let mut order_only = 0i64;
    let mut same_verts = 0i64;
    let mut diff_verts = 0i64;
    let mut moves: Vec<(String, String, f64)> = Vec::new();
    for key in keys {
        let x = a[key];
        let y = b[key];
        if x.get("positions_sha256") == y.get("positions_sha256")
            && x.get("topology_sha256") == y.get("topology_sha256")
        {
            continue;
        }
        if x.get("surface_sha256") == y.get("surface_sha256") {
            order_only += 1;
        } else if x.get("vertex_set_sha256") == y.get("vertex_set_sha256") {
            same_verts += 1;
        } else {
            diff_verts += 1;
        }
        let xb = x.get("bounds").and_then(PyJson::as_arr).unwrap_or(&[]);
        let yb = y.get("bounds").and_then(PyJson::as_arr).unwrap_or(&[]);
        let delta = xb
            .iter()
            .zip(yb.iter())
            .filter_map(|(u, v)| Some((u.as_f64()? - v.as_f64()?).abs()))
            .fold(0.0f64, f64::max);
        if delta != 0.0 {
            let file = match &key[0] {
                KeyAtom::Str(s) => s.clone(),
                _ => String::new(),
            };
            let cname = x
                .get("name")
                .and_then(PyJson::as_str)
                .unwrap_or("")
                .to_string();
            moves.push((file, cname, delta));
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
    let largest = moves
        .into_iter()
        .map(|(f, n, d)| PyJson::Arr(vec![PyJson::Str(f), PyJson::Str(n), PyJson::Float(d)]))
        .collect();
    PyJson::obj([
        ("order_only", PyJson::Int(order_only)),
        ("same_vertices_other_polygons", PyJson::Int(same_verts)),
        ("different_vertices", PyJson::Int(diff_verts)),
        ("bounds_changed", PyJson::Int(bounds_changed)),
        ("largest_bounds_moves", PyJson::Arr(largest)),
    ])
}

pub fn compare_geometry(left: &PyJson, right: &PyJson) -> PyJson {
    let mut result = BTreeMap::new();
    for category in [
        "collision",
        "primitives",
        "world",
        "routes",
        "terrain",
        "animations",
    ] {
        let fields = compare_fields(category);
        let left_rows = left.get(category).and_then(PyJson::as_arr).unwrap_or(&[]);
        let right_rows = right.get(category).and_then(PyJson::as_arr).unwrap_or(&[]);
        let mut a = indexed_rows(left_rows, category);
        let mut b = indexed_rows(right_rows, category);
        let mut renamed = Vec::new();
        if category == "collision" {
            let (pa, pb, pr) = pair_collision_indexes(&a, &b);
            a = pa;
            b = pb;
            renamed = pr;
        }
        let keys: Vec<GeomKey> = a.keys().filter(|k| b.contains_key(*k)).cloned().collect();
        let mut differences = Vec::new();
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        for key in &keys {
            let ax = a[key];
            let bx = b[key];
            let mut changed = Vec::new();
            for &f in fields {
                let av = ax.get(f).cloned().unwrap_or(PyJson::Null);
                let bv = bx.get(f).cloned().unwrap_or(PyJson::Null);
                if av != bv {
                    changed.push(f);
                    *counts.entry(f.to_string()).or_insert(0) += 1;
                }
            }
            if !changed.is_empty() {
                let mut lo = BTreeMap::new();
                let mut ro = BTreeMap::new();
                for &f in &changed {
                    lo.insert(f.to_string(), ax.get(f).cloned().unwrap_or(PyJson::Null));
                    ro.insert(f.to_string(), bx.get(f).cloned().unwrap_or(PyJson::Null));
                }
                differences.push(PyJson::obj([
                    ("identity", key_to_json(key)),
                    (
                        "fields",
                        PyJson::Arr(changed.iter().map(|s| PyJson::Str((*s).into())).collect()),
                    ),
                    ("left", PyJson::Obj(lo)),
                    ("right", PyJson::Obj(ro)),
                ]));
            }
        }
        let left_only: Vec<PyJson> = a
            .keys()
            .filter(|k| !b.contains_key(*k))
            .map(key_to_json)
            .collect();
        let right_only: Vec<PyJson> = b
            .keys()
            .filter(|k| !a.contains_key(*k))
            .map(key_to_json)
            .collect();
        let field_changes = counts
            .into_iter()
            .map(|(k, v)| (k, PyJson::Int(v)))
            .collect();

        let mut cat_obj = BTreeMap::new();
        cat_obj.insert("compared".into(), PyJson::Int(keys.len() as i64));
        cat_obj.insert("changed".into(), PyJson::Int(differences.len() as i64));
        cat_obj.insert("field_changes".into(), PyJson::Obj(field_changes));
        cat_obj.insert("left_only".into(), PyJson::Arr(left_only));
        cat_obj.insert("right_only".into(), PyJson::Arr(right_only));
        cat_obj.insert("differences".into(), PyJson::Arr(differences));

        if category == "collision" {
            cat_obj.insert("surface_changes".into(), collision_changes(&a, &b, &keys));
            let rn: Vec<PyJson> = renamed
                .into_iter()
                .map(|(x, y)| PyJson::Arr(vec![key_to_json(&x), key_to_json(&y)]))
                .collect();
            cat_obj.insert("renamed_nodes".into(), PyJson::Arr(rn));
        }
        if category == "world" {
            let mut by_kind = BTreeMap::new();
            for kind in ["inst", "regn", "Hint", "BARR"] {
                let cmp_cnt = keys
                    .iter()
                    .filter(|k| a[*k].get("kind").and_then(PyJson::as_str) == Some(kind))
                    .count() as i64;
                let chg_cnt = keys
                    .iter()
                    .filter(|k| {
                        a[*k].get("kind").and_then(PyJson::as_str) == Some(kind)
                            && fields.iter().any(|&f| {
                                a[*k].get(f).cloned().unwrap_or(PyJson::Null)
                                    != b[*k].get(f).cloned().unwrap_or(PyJson::Null)
                            })
                    })
                    .count() as i64;
                let lo_cnt = a
                    .iter()
                    .filter(|(k, v)| {
                        !b.contains_key(*k) && v.get("kind").and_then(PyJson::as_str) == Some(kind)
                    })
                    .count() as i64;
                let ro_cnt = b
                    .iter()
                    .filter(|(k, v)| {
                        !a.contains_key(*k) && v.get("kind").and_then(PyJson::as_str) == Some(kind)
                    })
                    .count() as i64;
                by_kind.insert(
                    kind.to_string(),
                    PyJson::obj([
                        ("compared", PyJson::Int(cmp_cnt)),
                        ("changed", PyJson::Int(chg_cnt)),
                        ("left_only", PyJson::Int(lo_cnt)),
                        ("right_only", PyJson::Int(ro_cnt)),
                    ]),
                );
            }
            cat_obj.insert("by_kind".into(), PyJson::Obj(by_kind));
        }
        if category == "animations" {
            let motion = |row: &PyJson| -> Vec<PyJson> {
                row.get("roots")
                    .and_then(PyJson::as_arr)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|r| r.get("name").and_then(PyJson::as_str) == Some("DummyRoot"))
                    .cloned()
                    .collect()
            };
            let root_keys: Vec<&GeomKey> = keys
                .iter()
                .filter(|k| !motion(a[*k]).is_empty() && !motion(b[*k]).is_empty())
                .collect();
            let rm_changed = root_keys
                .iter()
                .filter(|k| motion(a[**k]) != motion(b[**k]))
                .count() as i64;
            cat_obj.insert(
                "root_motion_compared".into(),
                PyJson::Int(root_keys.len() as i64),
            );
            cat_obj.insert("root_motion_changed".into(), PyJson::Int(rm_changed));
            cat_obj.insert(
                "root_motion_NM".into(),
                PyJson::Int((keys.len() - root_keys.len()) as i64),
            );
        }
        result.insert(category.to_string(), PyJson::Obj(cat_obj));
    }
    PyJson::Obj(result)
}

/// Neumaier compensated summation matching CPython 3.12+ builtin sum() on floats.
pub fn py_sum(iter: impl IntoIterator<Item = f64>) -> f64 {
    let mut s = 0.0f64;
    let mut c = 0.0f64;
    for x in iter {
        let t = s + x;
        if s.abs() >= x.abs() {
            c += (s - t) + x;
        } else {
            c += (x - t) + s;
        }
        s = t;
    }
    s + c
}

pub fn compare_height_samples(left: &[PyJson], right: &[PyJson]) -> Vec<PyJson> {
    let a = indexed_rows(left, "terrain");
    let b = indexed_rows(right, "terrain");
    let mut out = Vec::new();
    for key in a.keys().filter(|k| b.contains_key(*k)) {
        let x = a[key];
        let y = b[key];
        let mut row = BTreeMap::new();
        row.insert("identity".into(), key_to_json(key));
        let xh = x.get("heightfield").and_then(PyJson::as_i64).unwrap_or(0);
        let yh = y.get("heightfield").and_then(PyJson::as_i64).unwrap_or(0);
        if xh == 0 || yh == 0 {
            row.insert("compared".into(), PyJson::Int(0));
            row.insert("changed".into(), PyJson::Int(0));
            row.insert(
                "left_only".into(),
                PyJson::Int(x.get("samples").and_then(PyJson::as_i64).unwrap_or(0)),
            );
            row.insert(
                "right_only".into(),
                PyJson::Int(y.get("samples").and_then(PyJson::as_i64).unwrap_or(0)),
            );
        } else if x.get("grid_unit") != y.get("grid_unit") {
            row.insert("compared".into(), PyJson::Str("NM".into()));
            row.insert("changed".into(), PyJson::Str("NM".into()));
            row.insert(
                "reason".into(),
                PyJson::Str("different_grid_spacing".into()),
            );
        } else {
            let n = x.get("grid_size").and_then(PyJson::as_i64).unwrap_or(0);
            let m = y.get("grid_size").and_then(PyJson::as_i64).unwrap_or(0);
            let offset = (m - n).div_euclid(2);
            let xs = x.get("_samples").and_then(PyJson::as_arr).unwrap_or(&[]);
            let ys = y.get("_samples").and_then(PyJson::as_arr).unwrap_or(&[]);
            let mut diffs = Vec::new();
            for z in 0..n {
                for i in 0..n {
                    let j = i + offset;
                    let k = z + offset;
                    if (0..m).contains(&j) && (0..m).contains(&k) {
                        let xv = xs[(z * n + i) as usize].as_f64().unwrap_or(0.0);
                        let yv = ys[(k * m + j) as usize].as_f64().unwrap_or(0.0);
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
                py_sum(diffs.iter().copied()) / diffs.len() as f64
            };
            let rms = if diffs.is_empty() {
                0.0
            } else {
                (py_sum(diffs.iter().map(|&v| v * v)) / diffs.len() as f64).sqrt()
            };
            row.insert("compared".into(), PyJson::Int(compared));
            row.insert("changed".into(), PyJson::Int(changed));
            // Python writes int 0 for these when no sample overlaps.
            let num = |v: f64| {
                if diffs.is_empty() {
                    PyJson::Int(0)
                } else {
                    PyJson::Float(v)
                }
            };
            row.insert("max_abs_metres".into(), num(max_abs));
            row.insert("mean_abs_metres".into(), num(mean_abs));
            row.insert("rms_metres".into(), num(rms));
            row.insert(
                "above_1mm".into(),
                PyJson::Int(diffs.iter().filter(|&&v| v > 0.001).count() as i64),
            );
            row.insert(
                "above_1cm".into(),
                PyJson::Int(diffs.iter().filter(|&&v| v > 0.01).count() as i64),
            );
            row.insert(
                "above_10cm".into(),
                PyJson::Int(diffs.iter().filter(|&&v| v > 0.1).count() as i64),
            );
            row.insert(
                "above_1m".into(),
                PyJson::Int(diffs.iter().filter(|&&v| v > 1.0).count() as i64),
            );
            row.insert("left_grid_size".into(), PyJson::Int(n));
            row.insert("right_grid_size".into(), PyJson::Int(m));
            row.insert("left_only".into(), PyJson::Int(n * n - compared));
            row.insert("right_only".into(), PyJson::Int(m * m - compared));
        }
        out.push(PyJson::Obj(row));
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
        let a = &collision(&mesh(1.0)).unwrap()[0];
        let b = &collision(&mesh(0.75)).unwrap()[0];
        assert_eq!(a["fan_triangles"], PyJson::Int(2));
        assert_eq!(a["bounds"], b["bounds"]);
        assert_ne!(a["positions_sha256"], b["positions_sha256"]);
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
        // Keep exact node matches before trying a unique remainder.
        assert!(
            pair_collision_indexes(&left, &BTreeMap::from([(key, 2), (renamed, 3)]))
                .2
                .is_empty()
        );
    }

    #[test]
    fn collision_changes_split_by_what_differs() {
        let row = |n: &str, pos: &str, surf: &str, verts: &str, bounds: [f64; 2]| -> PyJson {
            PyJson::obj([
                ("name", PyJson::Str(n.into())),
                ("positions_sha256", PyJson::Str(pos.into())),
                ("topology_sha256", PyJson::Str("t".into())),
                ("surface_sha256", PyJson::Str(surf.into())),
                ("vertex_set_sha256", PyJson::Str(verts.into())),
                (
                    "bounds",
                    PyJson::Arr(vec![PyJson::Float(bounds[0]), PyJson::Float(bounds[1])]),
                ),
            ])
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
        let a: BTreeMap<GeomKey, &PyJson> = a_owned.iter().map(|(k, v)| (k.clone(), v)).collect();
        let b: BTreeMap<GeomKey, &PyJson> = b_owned.iter().map(|(k, v)| (k.clone(), v)).collect();
        let keys: Vec<GeomKey> = a.keys().cloned().collect();
        let out = collision_changes(&a, &b, &keys);
        assert_eq!(out.get("order_only"), Some(&PyJson::Int(1)));
        assert_eq!(
            out.get("same_vertices_other_polygons"),
            Some(&PyJson::Int(1))
        );
        assert_eq!(out.get("different_vertices"), Some(&PyJson::Int(1)));
        assert_eq!(out.get("bounds_changed"), Some(&PyJson::Int(1)));
        assert_eq!(
            out.get("largest_bounds_moves"),
            Some(&PyJson::Arr(vec![PyJson::Arr(vec![
                PyJson::Str("f".into()),
                PyJson::Str("moved".into()),
                PyJson::Float(2.0),
            ])]))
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
        let rows = primitives(&body).unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["mask"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            vec![3, 3]
        );
        assert_eq!(
            rows.iter()
                .map(|r| r["mask_own"].as_i64().unwrap())
                .collect::<Vec<_>>(),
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

        let row = &terrain(&body, true).unwrap()[0];
        assert_eq!(row["samples"], PyJson::Int(1024));
        let samples = row["_samples"].as_arr().unwrap();
        let corners: Vec<f64> = [(0, 0), (16, 0), (0, 16), (16, 16)]
            .into_iter()
            .map(|(x, z)| samples[z * 32 + x].as_f64().unwrap())
            .collect();
        assert_eq!(corners, vec![1.0, 2.0, 3.0, 4.0]);
        assert!(!terrain(&body, false).unwrap()[0].contains_key("_samples"));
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

        let a = &animations(&body, "bf1").unwrap()[0];
        let b = &animations(&body, "bf2").unwrap()[0];
        let root0 = &a["roots"].as_arr().unwrap()[0];
        assert_eq!(
            root0.get("delta"),
            Some(&PyJson::Arr(vec![
                PyJson::Float(2.0),
                PyJson::Float(0.0),
                PyJson::Float(0.0),
            ]))
        );
        assert_eq!(a["duration_seconds"], PyJson::Float(2.0 / 30.0));
        assert_eq!(b["duration_seconds"], PyJson::Float(1.0 / 30.0));
    }

    #[test]
    fn unnamed_placement_reordering_does_not_invent_differences() {
        let row = |cls: &str, x: f64| -> PyJson {
            PyJson::obj([
                ("file", PyJson::Str("a.lvl".into())),
                ("scope", PyJson::Arr(vec![])),
                ("world", PyJson::Str("map".into())),
                ("kind", PyJson::Str("inst".into())),
                ("name", PyJson::Str(String::new())),
                ("class", PyJson::Str(cls.into())),
                ("transform", PyJson::Arr(vec![PyJson::Float(x); 12])),
                ("properties", PyJson::Arr(vec![])),
            ])
        };
        let a = row("crate", 1.0);
        let b = row("wall", 2.0);
        let res = compare_geometry(
            &PyJson::obj([("world", PyJson::Arr(vec![a.clone(), b.clone()]))]),
            &PyJson::obj([("world", PyJson::Arr(vec![b.clone(), a.clone()]))]),
        );
        let w = res.get("world").unwrap();
        assert_eq!(w.get("compared"), Some(&PyJson::Int(2)));
        assert_eq!(w.get("changed"), Some(&PyJson::Int(0)));

        let res2 = compare_geometry(
            &PyJson::obj([("world", PyJson::Arr(vec![a, b.clone()]))]),
            &PyJson::obj([("world", PyJson::Arr(vec![b, row("crate", 3.0)]))]),
        );
        let w2 = res2.get("world").unwrap();
        assert_eq!(w2.get("compared"), Some(&PyJson::Int(1)));
        assert_eq!(w2.get("changed"), Some(&PyJson::Int(0)));
        assert_eq!(w2.get("left_only").unwrap().as_arr().unwrap().len(), 1);
        assert_eq!(w2.get("right_only").unwrap().as_arr().unwrap().len(), 1);
    }

    #[test]
    fn height_comparison_uses_world_coordinates() {
        let make = |size: i64, samples: Vec<f64>| -> PyJson {
            PyJson::obj([
                ("file", PyJson::Str("map.lvl".into())),
                ("scope", PyJson::Arr(vec![])),
                ("name", PyJson::Str("map".into())),
                ("heightfield", PyJson::Int(1)),
                ("grid_unit", PyJson::Int(1)),
                ("grid_size", PyJson::Int(size)),
                (
                    "_samples",
                    PyJson::Arr(samples.into_iter().map(PyJson::Float).collect()),
                ),
            ])
        };
        let a = make(2, vec![1.0, 2.0, 3.0, 4.0]);
        let mut bs = vec![0.0; 16];
        bs[5] = 1.0;
        bs[6] = 2.0;
        bs[9] = 3.0;
        bs[10] = 4.0;
        let b = make(4, bs);
        let res = &compare_height_samples(&[a], &[b])[0];
        assert_eq!(res.get("compared"), Some(&PyJson::Int(4)));
        assert_eq!(res.get("changed"), Some(&PyJson::Int(0)));
        assert_eq!(res.get("right_only"), Some(&PyJson::Int(12)));
    }
}
