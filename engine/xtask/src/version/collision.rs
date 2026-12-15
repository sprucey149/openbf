//! Cross-edition collision mesh distance report (ported from scripts/version_collision.py).
//!
//!     cargo xtask version collision LEFT RIGHT --out shapes.json

use super::census;
use super::geometry::{self, key_to_json, pair_collision_indexes, GeomKey, KeyAtom, OrdF64};
use super::py_json::{py_round, PyJson};
use crate::util::{usage, Args};
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const BANDS: &[(&str, f64)] = &[
    ("up_to_1cm", 0.01),
    ("up_to_10cm", 0.1),
    ("up_to_1m", 1.0),
    ("up_to_5m", 5.0),
];
const LARGEST: usize = 15;

type MeshEntry = (String, Vec<[f64; 3]>, Vec<Vec<usize>>);

/// Largest distance from a point to its nearest neighbour in others, by a sweep along x.
pub fn nearest_gap(points: &[[f64; 3]], others: &[[f64; 3]]) -> f64 {
    if points.is_empty() || others.is_empty() {
        return f64::INFINITY;
    }
    let mut sorted: Vec<[f64; 3]> = others.to_vec();
    sorted.sort_by(|a, b| {
        OrdF64(a[0])
            .cmp(&OrdF64(b[0]))
            .then_with(|| OrdF64(a[1]).cmp(&OrdF64(b[1])))
            .then_with(|| OrdF64(a[2]).cmp(&OrdF64(b[2])))
    });
    let mut worst = 0.0f64;
    for &[x, y, z] in points {
        let at = sorted.partition_point(|p| p[0] < x);
        let mut best = f64::INFINITY;
        for step in [1isize, -1isize] {
            let mut i = if step == 1 {
                at as isize
            } else {
                at as isize - 1
            };
            while i >= 0 && (i as usize) < sorted.len() {
                let p = sorted[i as usize];
                let dx = p[0] - x;
                if dx * dx >= best {
                    break;
                }
                let dy = p[1] - y;
                let dz = p[2] - z;
                let d = dx * dx + dy * dy + dz * dz;
                if d < best {
                    best = d;
                }
                i += step;
            }
        }
        if best > worst {
            worst = best;
        }
    }
    worst.sqrt()
}

/// The one translation taking left's vertices onto right's, or None.
pub fn rigid_offset(left: &[[f64; 3]], right: &[[f64; 3]]) -> Option<[f64; 3]> {
    if left.len() != right.len() || left.is_empty() {
        return None;
    }
    let cmp = |a: &[f64; 3], b: &[f64; 3]| {
        OrdF64(a[0])
            .cmp(&OrdF64(b[0]))
            .then_with(|| OrdF64(a[1]).cmp(&OrdF64(b[1])))
            .then_with(|| OrdF64(a[2]).cmp(&OrdF64(b[2])))
    };
    let mut a = left.to_vec();
    let mut b = right.to_vec();
    a.sort_by(cmp);
    b.sort_by(cmp);
    let offset = [b[0][0] - a[0][0], b[0][1] - a[0][1], b[0][2] - a[0][2]];
    for (p, q) in a.iter().zip(b.iter()) {
        for i in 0..3 {
            if (q[i] - p[i] - offset[i]).abs() > 1e-3 {
                return None;
            }
        }
    }
    Some(offset)
}

fn meshes(source: &Path) -> Result<BTreeMap<GeomKey, MeshEntry>> {
    let mut out = BTreeMap::new();
    for (file, buf) in census::input_files(source, None)? {
        if !buf.starts_with(b"ucfb") {
            continue;
        }
        let mut counts: BTreeMap<(String, Vec<u32>, String, String), usize> = BTreeMap::new();
        for res in census::walk_resources(&buf)? {
            if &res.tag != b"coll" {
                continue;
            }
            let row = geometry::collision(res.payload)?
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("empty collision row"))?;
            let (_name, _node, points_f32) = geometry::collision_positions(res.payload)?;
            let points: Vec<[f64; 3]> = points_f32
                .into_iter()
                .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])
                .collect();
            let row_name = row
                .get("name")
                .and_then(PyJson::as_str)
                .unwrap_or_default()
                .to_owned();
            let row_node = row
                .get("node")
                .and_then(PyJson::as_str)
                .unwrap_or_default()
                .to_owned();
            let surf_sha = row
                .get("surface_sha256")
                .and_then(PyJson::as_str)
                .unwrap_or_default()
                .to_owned();
            let base_key = (
                file.clone(),
                res.scope.clone(),
                row_name.clone(),
                row_node.clone(),
            );
            let index = *counts.get(&base_key).unwrap_or(&0);
            counts.insert(base_key, index + 1);
            let tree = geometry::child(res.payload, b"TREE")?
                .ok_or_else(|| anyhow::anyhow!("missing collision TREE"))?;
            let mut polys = Vec::new();
            for (t, leaf) in geometry::chunks(tree, false)? {
                if &t == b"LEAF" {
                    if leaf.is_empty() {
                        bail!("empty LEAF chunk");
                    }
                    let count = leaf[0] as usize;
                    if leaf.len() < 7 + count * 2 {
                        bail!("truncated LEAF chunk");
                    }
                    let mut poly = Vec::with_capacity(count);
                    for i in 0..count {
                        let off = 7 + i * 2;
                        poly.push(u16::from_le_bytes([leaf[off], leaf[off + 1]]) as usize);
                    }
                    polys.push(poly);
                }
            }
            let key: GeomKey = vec![
                KeyAtom::Str(file.clone()),
                KeyAtom::Scope(res.scope.into_iter().map(i64::from).collect()),
                KeyAtom::Str(row_name),
                KeyAtom::Str(row_node),
                KeyAtom::Int(index as i64),
            ];
            out.insert(key, (surf_sha, points, polys));
        }
    }
    Ok(out)
}

fn key_str(k: &GeomKey, idx: usize) -> String {
    match k.get(idx) {
        Some(KeyAtom::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

pub fn compare(left: &Path, right: &Path) -> Result<PyJson> {
    let left_m = meshes(left)?;
    let right_m = meshes(right)?;
    let (a, b, renamed) = pair_collision_indexes(&left_m, &right_m);
    let a_keys: BTreeSet<&GeomKey> = a.keys().collect();
    let b_keys: BTreeSet<&GeomKey> = b.keys().collect();
    let matched: Vec<&GeomKey> = a_keys.intersection(&b_keys).copied().collect();
    let changed: Vec<&GeomKey> = matched
        .iter()
        .copied()
        .filter(|k| a[*k].0 != b[*k].0)
        .collect();

    let mut bands: BTreeMap<&str, i64> = BTreeMap::new();
    let mut by_file: BTreeMap<String, i64> = BTreeMap::new();
    let mut largest: Vec<(String, String, f64)> = Vec::new();
    let mut translated: Vec<PyJson> = Vec::new();

    for key in &changed {
        let a_entry = &a[*key];
        let b_entry = &b[*key];
        let gap = nearest_gap(&a_entry.1, &b_entry.1).max(nearest_gap(&b_entry.1, &a_entry.1));
        let band = BANDS
            .iter()
            .find(|&&(_, limit)| gap <= limit)
            .map(|&(label, _)| label)
            .unwrap_or("over_5m");
        *bands.entry(band).or_insert(0) += 1;
        if gap > BANDS[0].1 {
            let file_s = key_str(key, 0);
            let name_s = key_str(key, 2);
            *by_file.entry(file_s.clone()).or_insert(0) += 1;
            largest.push((file_s.clone(), name_s.clone(), py_round(gap, 3)));
            if let Some(offset) = rigid_offset(&a_entry.1, &b_entry.1) {
                let shifted: Vec<[f32; 3]> = a_entry
                    .1
                    .iter()
                    .map(|p| {
                        [
                            (p[0] + offset[0]) as f32,
                            (p[1] + offset[1]) as f32,
                            (p[2] + offset[2]) as f32,
                        ]
                    })
                    .collect();
                if geometry::surface_digest(&shifted, &a_entry.2) == b_entry.0 {
                    translated.push(PyJson::Arr(vec![
                        PyJson::Str(file_s),
                        PyJson::Str(name_s),
                        PyJson::Arr(vec![
                            PyJson::Float(py_round(offset[0], 3)),
                            PyJson::Float(py_round(offset[1], 3)),
                            PyJson::Float(py_round(offset[2], 3)),
                        ]),
                    ]));
                }
            }
        }
    }

    largest.sort_by(|x, y| {
        OrdF64(-x.2)
            .cmp(&OrdF64(-y.2))
            .then_with(|| x.0.cmp(&y.0))
            .then_with(|| x.1.cmp(&y.1))
    });
    largest.truncate(LARGEST);

    let mut band_map = BTreeMap::new();
    for &(label, _) in BANDS {
        band_map.insert(
            label.to_owned(),
            PyJson::Int(*bands.get(label).unwrap_or(&0)),
        );
    }
    band_map.insert(
        "over_5m".to_owned(),
        PyJson::Int(*bands.get("over_5m").unwrap_or(&0)),
    );

    let by_file_map: BTreeMap<String, PyJson> = by_file
        .into_iter()
        .map(|(k, v)| (k, PyJson::Int(v)))
        .collect();

    let renamed_json: Vec<PyJson> = renamed
        .into_iter()
        .map(|(lk, rk)| PyJson::Arr(vec![key_to_json(&lk), key_to_json(&rk)]))
        .collect();

    Ok(PyJson::obj([
        ("schema", PyJson::Int(1)),
        ("matched_meshes", PyJson::Int(matched.len() as i64)),
        ("renamed_nodes", PyJson::Arr(renamed_json)),
        ("different_surfaces", PyJson::Int(changed.len() as i64)),
        ("nearest_vertex_gap_bands", PyJson::Obj(band_map)),
        ("whole_mesh_translations", PyJson::Arr(translated)),
        ("moved_over_1cm_by_file", PyJson::Obj(by_file_map)),
        (
            "largest",
            PyJson::Arr(
                largest
                    .into_iter()
                    .map(|(f, n, g)| {
                        PyJson::Arr(vec![PyJson::Str(f), PyJson::Str(n), PyJson::Float(g)])
                    })
                    .collect(),
            ),
        ),
        (
            "left_only",
            PyJson::Int(a_keys.difference(&b_keys).count() as i64),
        ),
        (
            "right_only",
            PyJson::Int(b_keys.difference(&a_keys).count() as i64),
        ),
    ]))
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut p = Args::new(args);
    if p.flag("-h") || p.flag("--help") {
        println!("usage: cargo xtask version collision LEFT RIGHT --out OUT");
        return Ok(0);
    }
    let Some(out) = p.value("--out")?.map(PathBuf::from) else {
        return usage("usage: cargo xtask version collision LEFT RIGHT --out OUT");
    };
    let pos = p.positional(2, "LEFT RIGHT")?;
    let left = PathBuf::from(&pos[0]);
    let right = PathBuf::from(&pos[1]);
    let result = compare(&left, &right)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut text = result.dumps_sorted_indent(1)?;
    text.push('\n');
    std::fs::write(&out, text)?;
    Ok(0)
}
