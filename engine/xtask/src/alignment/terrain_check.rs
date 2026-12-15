//! Exhaustive terrain facet checks against the PS2 query grid
//! (port of scripts/render_terrain_check.py).

use crate::alignment::fingerprint::{glb_geometry, read_ron, safe_child};
use crate::alignment::pyset::{tuple_hash, PySet};
use crate::alignment::surface::{triangle_distance2, Tri3, Vec3};
use crate::alignment::terrain_deps::{dependency_problems, terrain_dependencies};
use crate::util;
use crate::util::py_sum;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const MARGIN_M: f64 = 0.01;

pub type Poly3 = Vec<Vec3>;
pub type CellKey = (i64, i64, u8);
pub type PlaneEq = (f64, f64, f64);

pub fn area(poly: &[Vec3]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    py_sum((0..n).map(|i| {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        a[0] * b[2] - a[2] * b[0]
    }))
    .abs()
        * 0.5
}

fn cell_hash(k: CellKey) -> u64 {
    tuple_hash(&[k.0, k.1, i64::from(k.2)])
}

/// Python list < list for faces of float points.
fn face_less(a: &Tri3, b: &Tri3) -> bool {
    for i in 0..3 {
        for k in 0..3 {
            if a[i][k] != b[i][k] {
                return a[i][k] < b[i][k];
            }
        }
    }
    false
}

pub fn split(poly: &[Vec3], plane: [f64; 4]) -> (Poly3, Poly3) {
    let values: Vec<f64> = poly
        .iter()
        .map(|p| py_sum([plane[0] * p[0], plane[1] * p[1], plane[2] * p[2]]) + plane[3])
        .collect();
    if values.iter().all(|&v| v >= 0.0) {
        return (Vec::new(), poly.to_vec());
    }
    if values.iter().all(|&v| v <= 0.0) {
        return (poly.to_vec(), Vec::new());
    }
    let mut inside = Vec::new();
    let mut outside = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let a = poly[i];
        let b = poly[j];
        let da = values[i];
        let db = values[j];
        if da <= 0.0 {
            inside.push(a);
        }
        if da >= 0.0 {
            outside.push(a);
        }
        if (da < 0.0 && db > 0.0) || (db < 0.0 && da > 0.0) {
            let f = da / (da - db);
            let p = [
                a[0] + (b[0] - a[0]) * f,
                a[1] + (b[1] - a[1]) * f,
                a[2] + (b[2] - a[2]) * f,
            ];
            inside.push(p);
            outside.push(p);
        }
    }
    (inside, outside)
}

#[derive(Clone, Debug)]
pub struct Cutter {
    pub planes: Vec<[f64; 4]>,
}

fn parse_cutters(cutters: &[PyJson]) -> Result<Vec<Cutter>> {
    let mut out = Vec::with_capacity(cutters.len());
    for c in cutters {
        let Some(planes_arr) = c.get("planes").and_then(|v| v.as_arr()) else {
            bail!("empty canonical terrain cutter");
        };
        if planes_arr.is_empty() {
            bail!("empty canonical terrain cutter");
        }
        let mut planes = Vec::with_capacity(planes_arr.len());
        for pv in planes_arr {
            let Some(arr) = pv.as_arr() else {
                bail!("invalid canonical terrain cutter plane");
            };
            if arr.len() != 4 {
                bail!("invalid canonical terrain cutter plane");
            }
            planes.push([
                arr[0]
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("invalid plane"))?,
                arr[1]
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("invalid plane"))?,
                arr[2]
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("invalid plane"))?,
                arr[3]
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("invalid plane"))?,
            ]);
        }
        out.push(Cutter { planes });
    }
    Ok(out)
}

pub fn subtract(poly: Poly3, cutters: &[Cutter]) -> Vec<Poly3> {
    let mut polys = vec![poly];
    for cutter in cutters {
        let mut following = Vec::new();
        for p in polys {
            let mut remaining = p;
            for &pl in &cutter.planes {
                if remaining.len() < 3 {
                    break;
                }
                let (rem, outside) = split(&remaining, pl);
                remaining = rem;
                if outside.len() >= 3 && area(&outside) > 0.0 {
                    following.push(outside);
                }
            }
        }
        polys = following;
    }
    polys
}

pub fn clip_triangle(poly: &[Vec3], tri: &Tri3) -> Poly3 {
    let orientation = py_sum((0..3).map(|i| {
        let a = tri[i];
        let b = tri[(i + 1) % 3];
        a[0] * b[2] - a[2] * b[0]
    }));
    let sign = if orientation > 0.0 { 1.0 } else { -1.0 };
    let mut current = poly.to_vec();
    for i in 0..3 {
        let a = tri[i];
        let b = tri[(i + 1) % 3];
        let pl = [
            sign * (b[2] - a[2]),
            0.0,
            -sign * (b[0] - a[0]),
            sign * ((b[0] - a[0]) * a[2] - (b[2] - a[2]) * a[0]),
        ];
        let (inside, _) = split(&current, pl);
        current = inside;
        if current.len() < 3 {
            return Vec::new();
        }
    }
    current
}

pub fn difference(mut polys: Vec<Poly3>, cutters: &[Poly3]) -> Vec<Poly3> {
    for cutter in cutters {
        let n = cutter.len();
        if n < 3 {
            continue;
        }
        let orientation = py_sum((0..n).map(|i| {
            let a = cutter[i];
            let b = cutter[(i + 1) % n];
            a[0] * b[2] - a[2] * b[0]
        }));
        if orientation == 0.0 {
            continue;
        }
        let sign = if orientation > 0.0 { 1.0 } else { -1.0 };
        let mut following = Vec::new();
        for poly in polys {
            let mut remaining = poly;
            for i in 0..n {
                if remaining.len() < 3 {
                    break;
                }
                let a = cutter[i];
                let b = cutter[(i + 1) % n];
                let pl = [
                    sign * (b[2] - a[2]),
                    0.0,
                    -sign * (b[0] - a[0]),
                    sign * ((b[0] - a[0]) * a[2] - (b[2] - a[2]) * a[0]),
                ];
                let (rem, outside) = split(&remaining, pl);
                remaining = rem;
                if outside.len() >= 3 && area(&outside) > 0.0 {
                    following.push(outside);
                }
            }
        }
        polys = following;
    }
    polys
}

pub fn triangles(polys: &[Poly3]) -> Vec<Tri3> {
    let mut out = Vec::new();
    for poly in polys {
        if poly.len() < 3 {
            continue;
        }
        for i in 1..(poly.len() - 1) {
            let tri = [poly[0], poly[i], poly[i + 1]];
            if area(&tri) > 0.0 {
                out.push(tri);
            }
        }
    }
    out
}

pub fn coverage_certificate(polys: &[Poly3], candidates: &[Tri3], margin: f64) -> PyJson {
    let mut pending: Vec<(Tri3, usize)> = triangles(polys).into_iter().map(|t| (t, 0)).collect();
    let mut steps: i64 = 0;
    let mut worst: f64 = 0.0;
    let mut at: Option<Vec3> = None;
    if !pending.is_empty() && candidates.is_empty() {
        return PyJson::obj_ord([
            ("complete", PyJson::Bool(false)),
            ("upper_bound_m", PyJson::Null),
            ("steps", PyJson::Int(0)),
            ("witness", vec3_json(pending[0].0[0])),
            (
                "reason",
                PyJson::Str("no neighbouring surface can certify terrain coverage".to_string()),
            ),
        ]);
    }
    let m2 = margin * margin;
    while let Some((poly, depth)) = pending.pop() {
        steps += 1;
        let bound = candidates
            .iter()
            .map(|tri| {
                poly.iter()
                    .map(|&p| triangle_distance2(p, tri))
                    .fold(0.0_f64, f64::max)
            })
            .fold(f64::INFINITY, f64::min);
        if bound <= m2 {
            let b = bound.sqrt();
            if b > worst {
                worst = b;
                at = Some(poly[0]);
            }
            continue;
        }
        let exceeds = poly.iter().any(|&p| {
            candidates
                .iter()
                .map(|tri| triangle_distance2(p, tri))
                .fold(f64::INFINITY, f64::min)
                > m2
        });
        if exceeds {
            return PyJson::obj_ord([
                ("complete", PyJson::Bool(false)),
                ("upper_bound_m", PyJson::Null),
                ("steps", PyJson::Int(steps)),
                ("witness", vec3_json(poly[0])),
                (
                    "reason",
                    PyJson::Str(
                        "terrain coverage cannot meet the margin using neighbouring faces"
                            .to_string(),
                    ),
                ),
            ]);
        }
        if depth >= 40 || steps >= 100_000 {
            return PyJson::obj_ord([
                ("complete", PyJson::Bool(false)),
                ("upper_bound_m", PyJson::Null),
                ("steps", PyJson::Int(steps)),
                ("witness", vec3_json(poly[0])),
                (
                    "reason",
                    PyJson::Str("continuous terrain coverage exceeds the proof budget".to_string()),
                ),
            ]);
        }
        let mut best_edge = 0usize;
        let mut best_len2 = -1.0_f64;
        for i in 0..3 {
            let a = poly[i];
            let b = poly[(i + 1) % 3];
            let d2 = py_sum([
                (a[0] - b[0]).powi(2),
                (a[1] - b[1]).powi(2),
                (a[2] - b[2]).powi(2),
            ]);
            if d2 > best_len2 {
                best_len2 = d2;
                best_edge = i;
            }
        }
        let a = poly[best_edge];
        let b = poly[(best_edge + 1) % 3];
        let c = poly[(best_edge + 2) % 3];
        let mid = [
            (a[0] + b[0]) * 0.5,
            (a[1] + b[1]) * 0.5,
            (a[2] + b[2]) * 0.5,
        ];
        pending.push(([a, mid, c], depth + 1));
        pending.push(([mid, b, c], depth + 1));
    }
    PyJson::obj_ord([
        ("complete", PyJson::Bool(true)),
        ("upper_bound_m", PyJson::Float(worst)),
        ("steps", PyJson::Int(steps)),
        ("witness", at.map_or(PyJson::Null, vec3_json)),
    ])
}

#[derive(Clone, Debug)]
pub struct CellDetails {
    pub equation: Option<PlaneEq>,
    pub relevant: Vec<Cutter>,
    pub expected: Vec<Poly3>,
}

#[derive(Clone, Debug)]
pub struct Grid {
    pub n: usize,
    pub unit: f64,
    pub x0: f64,
    pub z0: f64,
    pub heights: Vec<f64>,
    triangles_cache: HashMap<CellKey, Tri3>,
    details_cache: HashMap<CellKey, CellDetails>,
}

impl Grid {
    pub fn from_json_query_size(positions: &[Vec3], qsize: Option<&PyJson>) -> Result<Self> {
        let parsed = match qsize {
            None | Some(PyJson::Null) => None,
            Some(PyJson::Int(n)) if *n >= 0 => Some(*n as usize),
            _ => bail!("invalid canonical terrain window"),
        };
        Self::new(positions, parsed)
    }

    pub fn new(positions: &[Vec3], query_size: Option<usize>) -> Result<Self> {
        if positions.is_empty() {
            bail!("empty terrain query grid");
        }
        let x0 = positions[0][0];
        let z0 = positions[0][2];
        let n = positions[1..]
            .iter()
            .position(|p| p[0] == x0)
            .map(|i| i + 1)
            .unwrap_or(0);
        if n < 2 || n * n > positions.len() {
            bail!("terrain lacks complete query grid");
        }
        let unit = positions[1][0] - x0;
        if !unit.is_finite() || unit <= 0.0 {
            bail!("invalid terrain grid spacing");
        }
        let mut heights = Vec::with_capacity(n * n);
        for z in 0..n {
            for x in 0..n {
                let p = positions[z * n + x];
                if !p.iter().all(|v| v.is_finite())
                    || p[0] != x0 + (x as f64) * unit
                    || p[2] != z0 + (z as f64) * unit
                {
                    bail!("nonuniform terrain query grid");
                }
                heights.push(p[1]);
            }
        }
        let mut out_n = n;
        let mut out_x0 = x0;
        let mut out_z0 = z0;
        if let Some(qs) = query_size {
            if qs < 2 || qs > n || (n - qs) % 2 != 0 {
                bail!("invalid canonical terrain window");
            }
            let start = (n - qs) / 2;
            let mut next_h = Vec::with_capacity(qs * qs);
            for z in 0..qs {
                for x in 0..qs {
                    next_h.push(heights[(z + start) * n + x + start]);
                }
            }
            heights = next_h;
            out_n = qs;
            out_x0 += (start as f64) * unit;
            out_z0 += (start as f64) * unit;
        }
        Ok(Self {
            n: out_n,
            unit,
            x0: out_x0,
            z0: out_z0,
            heights,
            triangles_cache: HashMap::new(),
            details_cache: HashMap::new(),
        })
    }

    pub fn point(&self, x: i64, z: i64) -> Vec3 {
        let max_i = (self.n - 1) as i64;
        let cx = x.clamp(0, max_i) as usize;
        let cz = z.clamp(0, max_i) as usize;
        [
            self.x0 + (x as f64) * self.unit,
            self.heights[cz * self.n + cx],
            self.z0 + (z as f64) * self.unit,
        ]
    }

    pub fn triangle(&mut self, key: CellKey) -> Tri3 {
        if let Some(&tri) = self.triangles_cache.get(&key) {
            return tri;
        }
        let (x, z, half) = key;
        let a = self.point(x, z);
        let b = self.point(x + 1, z);
        let c = self.point(x, z + 1);
        let d = self.point(x + 1, z + 1);
        let tri = if z.rem_euclid(2) == 0 {
            if half == 0 {
                [a, c, d]
            } else {
                [a, d, b]
            }
        } else if half == 0 {
            [a, c, b]
        } else {
            [b, c, d]
        };
        self.triangles_cache.insert(key, tri);
        tri
    }

    pub fn details(&mut self, key: CellKey, cutters: &[Cutter]) -> Result<CellDetails> {
        if let Some(d) = self.details_cache.get(&key) {
            return Ok(d.clone());
        }
        let tri = self.triangle(key);
        let mut relevant = Vec::new();
        for cutter in cutters {
            if cutter.planes.is_empty() {
                bail!("empty canonical terrain cutter");
            }
            let outside_any = cutter.planes.iter().any(|p| {
                tri.iter()
                    .all(|v| py_sum([p[0] * v[0], p[1] * v[1], p[2] * v[2]]) + p[3] >= 0.0)
            });
            if outside_any {
                continue;
            }
            relevant.push(cutter.clone());
        }
        let expected = subtract(tri.to_vec(), &relevant);
        let det = CellDetails {
            equation: plane(&tri),
            relevant,
            expected,
        };
        self.details_cache.insert(key, det.clone());
        Ok(det)
    }
}

pub fn plane(tri: &Tri3) -> Option<PlaneEq> {
    let [a, b, c] = *tri;
    let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
    if det == 0.0 {
        return None;
    }
    let x = ((b[1] - a[1]) * (c[2] - a[2]) - (c[1] - a[1]) * (b[2] - a[2])) / det;
    let z = ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / det;
    Some((x, z, a[1] - x * a[0] - z * a[2]))
}

pub fn height(p: Vec3, eq: PlaneEq) -> f64 {
    eq.0 * p[0] + eq.1 * p[2] + eq.2
}

pub fn partitions(tri: &Tri3, grid: &mut Grid) -> Vec<(CellKey, Poly3)> {
    let xs = [
        (tri[0][0] - grid.x0) / grid.unit,
        (tri[1][0] - grid.x0) / grid.unit,
        (tri[2][0] - grid.x0) / grid.unit,
    ];
    let zs = [
        (tri[0][2] - grid.z0) / grid.unit,
        (tri[1][2] - grid.z0) / grid.unit,
        (tri[2][2] - grid.z0) / grid.unit,
    ];
    let cx = (py_sum(xs) / 3.0).floor() as i64;
    let cz = (py_sum(zs) / 3.0).floor() as i64;
    let min_x = xs[0].min(xs[1]).min(xs[2]);
    let max_x = xs[0].max(xs[1]).max(xs[2]);
    let min_z = zs[0].min(zs[1]).min(zs[2]);
    let max_z = zs[0].max(zs[1]).max(zs[2]);
    if min_x >= (cx as f64)
        && max_x <= ((cx + 1) as f64)
        && min_z >= (cz as f64)
        && max_z <= ((cz + 1) as f64)
    {
        let side: [f64; 3] = if cz.rem_euclid(2) == 0 {
            [
                (xs[0] - cx as f64) - (zs[0] - cz as f64),
                (xs[1] - cx as f64) - (zs[1] - cz as f64),
                (xs[2] - cx as f64) - (zs[2] - cz as f64),
            ]
        } else {
            [
                (xs[0] - cx as f64) + (zs[0] - cz as f64) - 1.0,
                (xs[1] - cx as f64) + (zs[1] - cz as f64) - 1.0,
                (xs[2] - cx as f64) + (zs[2] - cz as f64) - 1.0,
            ]
        };
        let max_s = side[0].max(side[1]).max(side[2]);
        let min_s = side[0].min(side[1]).min(side[2]);
        if max_s <= 0.0 || min_s >= 0.0 {
            let half = if max_s <= 0.0 { 0 } else { 1 };
            return vec![((cx, cz, half), tri.to_vec())];
        }
    }
    let mut out = Vec::new();
    let z0 = min_z.floor() as i64;
    let z1 = max_z.ceil() as i64;
    let x0 = min_x.floor() as i64;
    let x1 = max_x.ceil() as i64;
    for z in z0..z1 {
        for x in x0..x1 {
            for half in [0u8, 1u8] {
                let key = (x, z, half);
                let gtri = grid.triangle(key);
                let poly = clip_triangle(tri, &gtri);
                if poly.len() >= 3 && area(&poly) > 0.0 {
                    out.push((key, poly));
                }
            }
        }
    }
    out
}

pub fn nonempty_3d(poly: &[Vec3]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let a = poly[0];
    for i in 1..(poly.len() - 1) {
        let b = poly[i];
        let c = poly[i + 1];
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let cx = u[1] * v[2] - u[2] * v[1];
        let cy = u[2] * v[0] - u[0] * v[2];
        let cz = u[0] * v[1] - u[1] * v[0];
        if cx != 0.0 || cy != 0.0 || cz != 0.0 {
            return true;
        }
    }
    false
}

pub fn vertical_bound(tri: &Tri3, grid: &mut Grid, cutters: &[Cutter]) -> Result<PyJson> {
    let xs = [
        (tri[0][0] - grid.x0) / grid.unit,
        (tri[1][0] - grid.x0) / grid.unit,
        (tri[2][0] - grid.x0) / grid.unit,
    ];
    let zs = [
        (tri[0][2] - grid.z0) / grid.unit,
        (tri[1][2] - grid.z0) / grid.unit,
        (tri[2][2] - grid.z0) / grid.unit,
    ];
    let mut planes = Vec::new();
    let min_x = xs[0].min(xs[1]).min(xs[2]).floor() as i64;
    let max_x = xs[0].max(xs[1]).max(xs[2]).ceil() as i64;
    for x in (min_x + 1)..max_x {
        planes.push([1.0, 0.0, 0.0, -(grid.x0 + (x as f64) * grid.unit)]);
    }
    let min_z = zs[0].min(zs[1]).min(zs[2]).floor() as i64;
    let max_z = zs[0].max(zs[1]).max(zs[2]).ceil() as i64;
    for z in (min_z + 1)..max_z {
        planes.push([0.0, 0.0, 1.0, -(grid.z0 + (z as f64) * grid.unit)]);
    }
    let mut polys: Vec<Poly3> = vec![tri.to_vec()];
    for pl in planes {
        let mut next = Vec::new();
        for poly in polys {
            let (a, b) = split(&poly, pl);
            if nonempty_3d(&a) {
                next.push(a);
            }
            if nonempty_3d(&b) {
                next.push(b);
            }
        }
        polys = next;
    }
    let mut worst = 0.0_f64;
    let mut at: Option<Vec3> = None;
    let mut fragments: i64 = 0;
    for poly in polys {
        let n = poly.len() as f64;
        let centre = [
            py_sum(poly.iter().map(|p| p[0])) / n,
            py_sum(poly.iter().map(|p| p[1])) / n,
            py_sum(poly.iter().map(|p| p[2])) / n,
        ];
        let x = ((centre[0] - grid.x0) / grid.unit).floor() as i64;
        let z = ((centre[2] - grid.z0) / grid.unit).floor() as i64;
        let wx = grid.x0 + (x as f64) * grid.unit;
        let wz = grid.z0 + (z as f64) * grid.unit;
        let diag = if z.rem_euclid(2) == 0 {
            [1.0, 0.0, -1.0, wz - wx]
        } else {
            [1.0, 0.0, 1.0, -wx - wz - grid.unit]
        };
        let (p1, p2) = split(&poly, diag);
        for part in [p1, p2] {
            if !nonempty_3d(&part) {
                continue;
            }
            fragments += 1;
            let mut candidates = Vec::new();
            for zz in (z - 1)..=(z + 1) {
                for xx in (x - 1)..=(x + 1) {
                    for half in [0u8, 1u8] {
                        let det = grid.details((xx, zz, half), cutters)?;
                        candidates.extend(triangles(&det.expected));
                    }
                }
            }
            if candidates.is_empty() {
                return Ok(PyJson::obj_ord([
                    ("complete", PyJson::Bool(false)),
                    ("upper_bound_m", PyJson::Null),
                    ("witness", vec3_json(part[0])),
                    ("fragments", PyJson::Int(fragments)),
                ]));
            }
            let mut best_d2 = f64::INFINITY;
            let mut best_face = candidates[0];
            for face in &candidates {
                let d2 = part
                    .iter()
                    .map(|&p| triangle_distance2(p, face))
                    .fold(0.0_f64, f64::max);
                // Python min() over (d2, face) tuples breaks ties by the face.
                if d2 < best_d2 || (d2 == best_d2 && face_less(face, &best_face)) {
                    best_d2 = d2;
                    best_face = *face;
                }
            }
            let bound = best_d2.sqrt();
            if bound > worst {
                worst = bound;
                let mut best_p = part[0];
                let mut best_pd2 = -1.0_f64;
                for &p in &part {
                    let d2 = triangle_distance2(p, &best_face);
                    if d2 > best_pd2 {
                        best_pd2 = d2;
                        best_p = p;
                    }
                }
                at = Some(best_p);
            }
        }
    }
    Ok(PyJson::obj_ord([
        ("complete", PyJson::Bool(true)),
        ("upper_bound_m", PyJson::Float(worst)),
        ("witness", at.map_or(PyJson::Null, vec3_json)),
        ("fragments", PyJson::Int(fragments)),
    ]))
}

pub fn measure(
    path: &Path,
    grid: &mut Grid,
    cutters_json: &[PyJson],
    coverage: bool,
    coverage_margin: f64,
) -> Result<(PyJson, HashMap<CellKey, f64>)> {
    let cutters = parse_cutters(cutters_json)?;
    let (positions, indices) = glb_geometry(path)?;
    if positions.is_empty()
        || indices.is_empty()
        || indices.len() % 3 != 0
        || positions.iter().any(|p| !p.iter().all(|v| v.is_finite()))
    {
        bail!("invalid indexed terrain surface");
    }
    let mut worst = 0.0_f64;
    let mut at: Option<Vec3> = None;
    let mut vertical: i64 = 0;
    let mut degenerate: i64 = 0;
    let mut cells: HashMap<CellKey, f64> = HashMap::new();
    let mut projected: HashMap<CellKey, Vec<Poly3>> = HashMap::new();
    let mut projected_order: Vec<CellKey> = Vec::new();
    let mut actual_faces: HashMap<CellKey, Vec<Tri3>> = HashMap::new();
    let mut vertical_complete = true;
    let mut vertical_upper = 0.0_f64;
    let mut vertical_at: Option<Vec3> = None;
    let mut vertical_cases: Vec<PyJson> = Vec::new();

    for first in (0..indices.len()).step_by(3) {
        let tri: Tri3 = [
            positions[indices[first] as usize],
            positions[indices[first + 1] as usize],
            positions[indices[first + 2] as usize],
        ];
        let Some(eq) = plane(&tri) else {
            let [a, b, c] = tri;
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            if cross == [0.0, 0.0, 0.0] {
                degenerate += 1;
            } else {
                vertical += 1;
                let proof = vertical_bound(&tri, grid, &cutters)?;
                let mut entries = vec![("face".to_string(), PyJson::Int((first / 3) as i64))];
                if let PyJson::ObjOrd(v) = &proof {
                    entries.extend(v.clone());
                }
                vertical_cases.push(PyJson::ObjOrd(entries));
                let p_comp = proof
                    .get("complete")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                vertical_complete &= p_comp;
                if p_comp {
                    let ubound = proof
                        .get("upper_bound_m")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    if ubound > vertical_upper {
                        vertical_upper = ubound;
                        vertical_at = proof.get("witness").and_then(json_to_vec3);
                    }
                }
            }
            continue;
        };
        for (key, poly) in partitions(&tri, grid) {
            let det = grid.details(key, &cutters)?;
            let target = det
                .equation
                .ok_or_else(|| anyhow::anyhow!("degenerate canonical terrain triangle"))?;
            let target_poly: Poly3 = poly
                .iter()
                .map(|&p| [p[0], height(p, target), p[2]])
                .collect();
            let surviving = subtract(target_poly.clone(), &det.relevant);
            if coverage {
                if !projected.contains_key(&key) {
                    projected_order.push(key);
                }
                projected.entry(key).or_default().push(target_poly);
                actual_faces
                    .entry(key)
                    .or_default()
                    .extend(triangles(&[poly]));
            }
            for frag in surviving {
                for p in frag {
                    let gap = (height(p, eq) - p[1]).abs();
                    if gap > worst {
                        worst = gap;
                        at = Some([p[0], height(p, eq), p[2]]);
                    }
                    let slot = cells.entry(key).or_insert(0.0);
                    if gap > *slot {
                        *slot = gap;
                    }
                }
            }
        }
    }

    let mut missing = 0.0_f64;
    let mut overcut = 0.0_f64;
    let mut worst_area = 0.0_f64;
    let mut area_at: Option<Vec3> = None;
    let mut coverage_complete = true;
    let mut coverage_upper = 0.0_f64;
    let mut coverage_steps: i64 = 0;
    let mut coverage_at: Option<Vec3> = None;
    let mut coverage_reason: Option<String> = None;

    if coverage {
        // Python: set(projected) | {grid keys}; the float sums follow its order.
        let mut first: PySet<CellKey> = PySet::new();
        first.update_from_dict(projected_order.iter().map(|&k| (cell_hash(k), k)));
        let mut grid_keys: PySet<CellKey> = PySet::new();
        for z in 0..(grid.n - 1) as i64 {
            for x in 0..(grid.n - 1) as i64 {
                for half in [0u8, 1u8] {
                    grid_keys.add(cell_hash((x, z, half)), (x, z, half));
                }
            }
        }
        let keys: Vec<CellKey> = first.union(&grid_keys).iter().copied().collect();
        for key in keys {
            let det = grid.details(key, &cutters)?;
            let actual = projected.get(&key).cloned().unwrap_or_default();
            let absent = difference(det.expected.clone(), &actual);
            let extra = difference(actual, &det.expected);
            let missing_area = py_sum(absent.iter().map(|p| area(p)));
            let overcut_area = py_sum(extra.iter().map(|p| area(p)));
            missing += missing_area;
            overcut += overcut_area;
            let cell_max = missing_area.max(overcut_area);
            if cell_max > worst_area {
                worst_area = cell_max;
                area_at = Some(grid.triangle(key)[0]);
            }
            if absent.is_empty() && extra.is_empty() {
                continue;
            }
            let (x, z, _) = key;
            let mut source_candidates = Vec::new();
            let mut canonical_candidates = Vec::new();
            for zz in (z - 1)..=(z + 1) {
                for xx in (x - 1)..=(x + 1) {
                    for h in [0u8, 1u8] {
                        let nk = (xx, zz, h);
                        if let Some(tris) = actual_faces.get(&nk) {
                            source_candidates.extend(tris.iter().copied());
                        }
                        let nd = grid.details(nk, &cutters)?;
                        canonical_candidates.extend(triangles(&nd.expected));
                    }
                }
            }
            for (pieces_raw, candidates, is_extra) in [
                (absent, &source_candidates, false),
                (extra, &canonical_candidates, true),
            ] {
                let pieces = if is_extra {
                    let mut lifted = Vec::new();
                    let faces = actual_faces.get(&key).map(|v| v.as_slice()).unwrap_or(&[]);
                    for frag in &pieces_raw {
                        for face in faces {
                            let clipped = clip_triangle(frag, face);
                            if clipped.len() >= 3 && area(&clipped) > 0.0 {
                                // Python raises an uncaught TypeError here.
                                let Some(sp) = plane(face) else {
                                    panic!("'NoneType' object is not subscriptable");
                                };
                                lifted.push(
                                    clipped
                                        .iter()
                                        .map(|&p| [p[0], height(p, sp), p[2]])
                                        .collect(),
                                );
                            }
                        }
                    }
                    lifted
                } else {
                    pieces_raw
                };
                let proof = coverage_certificate(&pieces, candidates, coverage_margin);
                coverage_steps += proof.get("steps").and_then(|v| v.as_i64()).unwrap_or(0);
                let ok = proof
                    .get("complete")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !ok {
                    coverage_complete = false;
                    coverage_at = proof.get("witness").and_then(json_to_vec3);
                    coverage_reason = proof
                        .get("reason")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                } else {
                    let ub = proof
                        .get("upper_bound_m")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    if ub > coverage_upper {
                        coverage_upper = ub;
                        coverage_at = proof.get("witness").and_then(json_to_vec3);
                    }
                }
            }
        }
    }

    let worst_m = worst.max(vertical_upper);
    let worst_at = if vertical_upper > worst {
        vertical_at
    } else {
        at
    };
    let report = PyJson::obj_ord([
        ("triangles", PyJson::Int((indices.len() / 3) as i64)),
        ("vertical_triangles", PyJson::Int(vertical)),
        ("degenerate_triangles", PyJson::Int(degenerate)),
        ("vertical_complete", PyJson::Bool(vertical_complete)),
        ("vertical_upper_bound_m", PyJson::Float(vertical_upper)),
        ("vertical_cases", PyJson::Arr(vertical_cases)),
        ("height_worst_m", PyJson::Float(worst)),
        ("worst_m", PyJson::Float(worst_m)),
        ("worst_at", worst_at.map_or(PyJson::Null, vec3_json)),
        ("missing_area_m2", PyJson::Float(missing)),
        ("overcut_area_m2", PyJson::Float(overcut)),
        ("worst_cell_area_m2", PyJson::Float(worst_area)),
        ("area_witness", area_at.map_or(PyJson::Null, vec3_json)),
        ("coverage_complete", PyJson::Bool(coverage_complete)),
        (
            "coverage_upper_bound_m",
            if coverage_complete {
                PyJson::Float(coverage_upper)
            } else {
                PyJson::Null
            },
        ),
        ("coverage_steps", PyJson::Int(coverage_steps)),
        (
            "coverage_witness",
            coverage_at.map_or(PyJson::Null, vec3_json),
        ),
        (
            "coverage_reason",
            coverage_reason.map_or(PyJson::Null, PyJson::Str),
        ),
    ]);
    Ok((report, cells))
}

fn vec3_json(p: Vec3) -> PyJson {
    PyJson::Arr(vec![
        PyJson::Float(p[0]),
        PyJson::Float(p[1]),
        PyJson::Float(p[2]),
    ])
}

fn json_to_vec3(v: &PyJson) -> Option<Vec3> {
    let arr = v.as_arr()?;
    if arr.len() != 3 {
        return None;
    }
    Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?])
}

fn sha256_file(path: &Path) -> Result<[u8; 32]> {
    let bytes = fs::read(path)?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(h.finalize().into())
}

fn set_field(obj: &mut PyJson, key: &str, val: PyJson) {
    if let PyJson::ObjOrd(entries) = obj {
        if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
            *slot = val;
        } else {
            entries.push((key.to_string(), val));
        }
    }
}

pub fn terrain_map(reference: &Path, source: &Path, key: &str) -> PyJson {
    let mut receipt = PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("status", PyJson::Str("pass".to_string())),
        ("complete", PyJson::Bool(true)),
        (
            "reference",
            PyJson::obj_ord([("kind", PyJson::Str("absent".to_string()))]),
        ),
        ("surfaces", PyJson::Arr(Vec::new())),
        ("margin_m", PyJson::Float(MARGIN_M)),
        ("worst_excess_m", PyJson::Float(0.0)),
        ("worst_at", PyJson::Null),
        ("absent_painted_layers", PyJson::Bool(false)),
        (
            "dependencies",
            PyJson::obj_ord([
                ("schema", PyJson::Int(1)),
                ("status", PyJson::Str("unmeasured".to_string())),
                ("complete", PyJson::Bool(false)),
                (
                    "tiers",
                    PyJson::Arr(vec![
                        PyJson::Str("ps2".to_string()),
                        PyJson::Str("pc".to_string()),
                    ]),
                ),
                (
                    "records",
                    PyJson::Arr(vec![PyJson::obj_ord([
                        ("kind", PyJson::Str("policy".to_string())),
                        ("status", PyJson::Str("unmeasured".to_string())),
                        ("complete", PyJson::Bool(false)),
                        (
                            "reason",
                            PyJson::Str("terrain inputs were not read".to_string()),
                        ),
                        ("tier", PyJson::Null),
                        ("reference", PyJson::Null),
                        ("source", PyJson::Null),
                    ])]),
                ),
            ]),
        ),
    ]);

    let res: Result<()> = (|| {
        let rf = reference.join(key);
        let sf = source.join(key);
        let rm = read_ron(&rf.join("manifest.ron"))?;
        let sm = read_ron(&sf.join("manifest.ron"))?;

        let mut grid_opt: Option<Grid> = None;
        let mut baseline: HashMap<&'static str, (PyJson, HashMap<CellKey, f64>)> = HashMap::new();
        if let Some(tname) = rm
            .get("terrain_glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            let (positions, _) = glb_geometry(&safe_child(&rf, tname)?)?;
            let mut grid = Grid::from_json_query_size(&positions, rm.get("terrain_query_size"))?;
            let cutters = rm
                .get("terrain_cutters")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[]);
            for (label, field) in [
                ("terrain_base", "terrain_glb"),
                ("terrain_layers", "terrain_layers_glb"),
                ("terrain_far", "lowres_glb"),
            ] {
                if let Some(rel) = rm
                    .get(field)
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    let m = measure(
                        &safe_child(&rf, rel)?,
                        &mut grid,
                        cutters,
                        label != "terrain_layers",
                        f64::INFINITY,
                    )?;
                    baseline.insert(label, m);
                }
            }
            grid_opt = Some(grid);
        }

        let dependencies = terrain_dependencies(reference, source, key, &rm, &sm);
        let dep_status = dependencies
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("unmeasured")
            .to_string();
        let dep_complete = dependencies
            .get("complete")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        set_field(&mut receipt, "dependencies", dependencies);
        set_field(&mut receipt, "status", PyJson::Str(dep_status));
        set_field(&mut receipt, "complete", PyJson::Bool(dep_complete));

        let Some(mut grid) = grid_opt else {
            let src_has_any = ["terrain_glb", "terrain_layers_glb", "lowres_glb"]
                .iter()
                .any(|f| {
                    sm.get(f)
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.is_empty())
                });
            if src_has_any {
                bail!("source draws terrain without a PS2 reference heightfield");
            }
            return Ok(());
        };

        let cells_sq = ((grid.n - 1) as i64).pow(2);
        set_field(
            &mut receipt,
            "reference",
            PyJson::obj_ord([
                ("kind", PyJson::Str("heightfield".to_string())),
                ("size", PyJson::Int(grid.n as i64)),
                ("unit", PyJson::Float(grid.unit)),
                ("cells", PyJson::Int(cells_sq)),
            ]),
        );

        let cutters = rm
            .get("terrain_cutters")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[]);
        let mut surfaces = Vec::new();
        let mut rec_status = receipt
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("pass")
            .to_string();
        let mut rec_complete = receipt
            .get("complete")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let mut worst_excess = 0.0_f64;
        let mut worst_at = PyJson::Null;

        for (label, field) in [
            ("terrain_base", "terrain_glb"),
            ("terrain_layers", "terrain_layers_glb"),
            ("terrain_far", "lowres_glb"),
        ] {
            let src_rel = sm
                .get(field)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let Some(src_rel) = src_rel else {
                if label == "terrain_layers" {
                    set_field(
                        &mut receipt,
                        "absent_painted_layers",
                        PyJson::Bool(baseline.contains_key(label)),
                    );
                    continue;
                }
                if baseline.contains_key(label) {
                    bail!("missing source {label}");
                }
                continue;
            };
            let ref_rel = rm
                .get(field)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let src_path = safe_child(&sf, src_rel)?;
            let identical = match ref_rel {
                Some(rr) => sha256_file(&src_path)? == sha256_file(&safe_child(&rf, rr)?)?,
                None => false,
            };
            let empty_map: HashMap<CellKey, f64> = HashMap::new();
            let (control_worst, control_missing, control_overcut, control_cells) =
                match baseline.get(label) {
                    Some((ctrl, cc)) => (
                        ctrl.get("worst_m").and_then(|v| v.as_f64()).unwrap_or(0.0),
                        ctrl.get("missing_area_m2")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0),
                        ctrl.get("overcut_area_m2")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(0.0),
                        cc,
                    ),
                    None => (0.0, 0.0, 0.0, &empty_map),
                };

            let (mut result, cells) = if identical {
                baseline.get(label).unwrap().clone()
            } else {
                measure(
                    &src_path,
                    &mut grid,
                    cutters,
                    label != "terrain_layers",
                    MARGIN_M,
                )?
            };
            let mut excess = 0.0_f64;
            for (cell, &gap) in &cells {
                let d = gap - control_cells.get(cell).copied().unwrap_or(0.0);
                if d > excess {
                    excess = d;
                }
            }
            let vert_tris = result
                .get("vertical_triangles")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let vert_comp = result
                .get("vertical_complete")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let mut surf_complete = vert_tris == 0 || (identical && vert_comp);
            let mut surf_status = if surf_complete { "pass" } else { "unmeasured" };
            if !identical {
                let hw = result
                    .get("height_worst_m")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if hw > MARGIN_M {
                    surf_status = "offender";
                }
                let cov_comp = result
                    .get("coverage_complete")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if !cov_comp {
                    surf_complete = false;
                    if surf_status == "pass" {
                        surf_status = "unmeasured";
                    }
                }
            }
            set_field(&mut result, "name", PyJson::Str(label.to_string()));
            set_field(&mut result, "complete", PyJson::Bool(surf_complete));
            set_field(&mut result, "status", PyJson::Str(surf_status.to_string()));
            set_field(&mut result, "baseline_m", PyJson::Float(control_worst));
            set_field(&mut result, "excess_m", PyJson::Float(excess));
            set_field(
                &mut result,
                "baseline_missing_area_m2",
                PyJson::Float(control_missing),
            );
            set_field(
                &mut result,
                "baseline_overcut_area_m2",
                PyJson::Float(control_overcut),
            );
            set_field(
                &mut result,
                "reference_bytes_identical",
                PyJson::Bool(identical),
            );
            if surf_status == "offender" || (surf_status == "unmeasured" && rec_status == "pass") {
                rec_status = surf_status.to_string();
            }
            rec_complete &= surf_complete;
            if excess > worst_excess {
                worst_excess = excess;
                worst_at = result.get("worst_at").cloned().unwrap_or(PyJson::Null);
            }
            surfaces.push(result);
        }
        set_field(&mut receipt, "status", PyJson::Str(rec_status));
        set_field(&mut receipt, "complete", PyJson::Bool(rec_complete));
        set_field(&mut receipt, "worst_excess_m", PyJson::Float(worst_excess));
        set_field(&mut receipt, "worst_at", worst_at);
        set_field(&mut receipt, "surfaces", PyJson::Arr(surfaces));
        Ok(())
    })();

    if let Err(exc) = res {
        set_field(
            &mut receipt,
            "status",
            PyJson::Str("unmeasured".to_string()),
        );
        set_field(&mut receipt, "complete", PyJson::Bool(false));
        set_field(&mut receipt, "error", PyJson::Str(exc.to_string()));
    }
    receipt
}

fn is_dict(v: &PyJson) -> bool {
    matches!(v, PyJson::Obj(_) | PyJson::ObjOrd(_))
}

fn is_nonneg_finite(v: Option<&PyJson>) -> bool {
    match v {
        Some(PyJson::Int(i)) => *i >= 0,
        Some(PyJson::Float(f)) => f.is_finite() && *f >= 0.0,
        _ => false,
    }
}

pub fn terrain_problems(receipt: &PyJson) -> Vec<String> {
    if !is_dict(receipt)
        || receipt.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || !matches!(receipt.get("complete"), Some(PyJson::Bool(_)))
    {
        return vec!["invalid terrain receipt schema".to_string()];
    }
    let mut errors = Vec::new();
    let status = receipt.get("status").and_then(|v| v.as_str());
    let ref_obj = receipt.get("reference").filter(|v| is_dict(v));
    if !matches!(status, Some("pass" | "offender" | "unmeasured")) || ref_obj.is_none() {
        errors.push("invalid terrain receipt status/reference".to_string());
    }
    let complete = receipt.get("complete").unwrap().as_bool().unwrap();
    if status == Some("pass") && !complete {
        errors.push("passing terrain receipt is incomplete".to_string());
    }
    let deps = receipt.get("dependencies").unwrap_or(&PyJson::Null);
    for p in dependency_problems(deps) {
        errors.push(format!("terrain render dependencies: {p}"));
    }
    if status == Some("pass")
        && (!is_dict(deps)
            || deps.get("status").and_then(|v| v.as_str()) != Some("pass")
            || deps.get("complete").and_then(|v| v.as_bool()) != Some(true))
    {
        errors.push("passing terrain receipt has unproven render dependencies".to_string());
    }
    if receipt.get("margin_m").and_then(|v| v.as_f64()) != Some(MARGIN_M) {
        errors.push("unexpected terrain margin".to_string());
    }
    if !is_nonneg_finite(receipt.get("worst_excess_m")) {
        errors.push("invalid terrain worst excess".to_string());
    }
    let Some(surfaces) = receipt.get("surfaces").and_then(|v| v.as_arr()) else {
        errors.push("missing terrain surfaces".to_string());
        return errors;
    };
    let mut names = HashSet::new();
    for row in surfaces {
        let name = row.get("name").and_then(|v| v.as_str());
        let name_ok = matches!(
            name,
            Some("terrain_base" | "terrain_layers" | "terrain_far")
        );
        let row_comp = row.get("complete").and_then(|v| v.as_bool());
        let row_st = row.get("status").and_then(|v| v.as_str());
        let tris = row.get("triangles").and_then(|v| v.as_i64());
        if !is_dict(row)
            || !name_ok
            || row_comp.is_none()
            || !matches!(row_st, Some("pass" | "offender" | "unmeasured"))
            || tris.is_none_or(|t| t < 1)
        {
            errors.push("invalid terrain surface record".to_string());
            continue;
        }
        let n = name.unwrap();
        if !names.insert(n.to_string()) {
            errors.push("duplicate terrain surface".to_string());
        }
        for key in [
            "worst_m",
            "baseline_m",
            "excess_m",
            "missing_area_m2",
            "overcut_area_m2",
        ] {
            if !is_nonneg_finite(row.get(key)) {
                errors.push(format!("invalid terrain {key}"));
            }
        }
        let ident = row
            .get("reference_bytes_identical")
            .and_then(|v| v.as_bool());
        if ident.is_none() {
            errors.push("invalid terrain byte-identity flag".to_string());
        }
        if row_st == Some("pass") {
            if !row_comp.unwrap() {
                errors.push("passing terrain surface is incomplete".to_string());
            }
            if ident != Some(true) {
                let wm = row
                    .get("worst_m")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(f64::INFINITY);
                if wm > MARGIN_M {
                    errors.push("passing donor terrain exceeds height margin".to_string());
                }
                let bound = row.get("coverage_upper_bound_m");
                let cov_ok = row.get("coverage_complete").and_then(|v| v.as_bool()) == Some(true)
                    && is_nonneg_finite(bound)
                    && bound
                        .and_then(|v| v.as_f64())
                        .is_some_and(|b| b <= MARGIN_M);
                if !cov_ok {
                    errors.push(
                        "passing donor terrain lacks a continuous coverage bound".to_string(),
                    );
                }
            }
        }
    }
    let kind = ref_obj.and_then(|r| r.get("kind")).and_then(|v| v.as_str());
    if !matches!(kind, Some("absent" | "heightfield")) {
        errors.push("unknown reference terrain kind".to_string());
    }
    if kind == Some("absent") && !surfaces.is_empty() {
        errors.push("surface without reference terrain".to_string());
    }
    if kind == Some("heightfield") && status == Some("pass") && !names.contains("terrain_base") {
        errors.push("heightfield has no measured base surface".to_string());
    }
    errors
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut reference: Option<PathBuf> = None;
    let mut case: Option<PathBuf> = None;
    let mut map: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask alignment terrain --reference DIR --case DIR --map MAP [--out FILE]"
                );
                return Ok(0);
            }
            "--reference" if i + 1 < args.len() => {
                reference = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--case" if i + 1 < args.len() => {
                case = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--map" if i + 1 < args.len() => {
                map = Some(args[i + 1].clone());
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return util::usage(format!("unknown argument {other}")),
        }
    }
    let (Some(r), Some(c), Some(m)) = (reference, case, map) else {
        return util::usage("--reference, --case, and --map are required");
    };
    let receipt = terrain_map(&r, &c, &m);
    let text = format!("{}\n", receipt.dumps_indent(2)?);
    if let Some(out_path) = out {
        if let Some(p) = out_path.parent() {
            if !p.as_os_str().is_empty() {
                fs::create_dir_all(p)?;
            }
        }
        fs::write(&out_path, &text)?;
    } else {
        print!("{text}");
    }
    let probs = terrain_problems(&receipt);
    let ok = probs.is_empty()
        && receipt.get("status").and_then(|v| v.as_str()) == Some("pass")
        && receipt.get("complete").and_then(|v| v.as_bool()) == Some(true);
    Ok(i32::from(!ok))
}
