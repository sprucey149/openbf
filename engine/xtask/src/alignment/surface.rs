//! Core 3D geometry, BVH surface queries, exact rational distance bounds,
//! analytic primitive patches, and adaptive continuous surface certificates
//! (ported from scripts/render_collision_check.py).

use crate::alignment::pynum::{self, py_sum, q, q_to_f64, Q};
use crate::alignment::query_frame::Transform3;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use num_traits::{One, Signed, Zero};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::time::Instant;

pub type Vec3 = [f64; 3];
pub type Tri3 = [Vec3; 3];
pub type Aabb = [f64; 6];

pub fn v_add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn v_sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn v_mul(a: Vec3, s: f64) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn v_dot(a: Vec3, b: Vec3) -> f64 {
    pynum::dot(a, b)
}

/// math.dist(a, b).
pub fn v_dist(a: Vec3, b: Vec3) -> f64 {
    pynum::dist(&a, &b)
}

pub fn placed(point: Vec3, tr: &Transform3) -> Vec3 {
    let r = &tr.rotation;
    let t = &tr.translation;
    let mut out = [0.0; 3];
    for (i, o) in out.iter_mut().enumerate() {
        *o = py_sum((0..3).map(|c| r[c][i] * point[c])) + t[i];
    }
    out
}

pub fn bounds(points: &[Vec3]) -> Aabb {
    // Python min()/max() keep the first of equal values.
    let mut b = [0.0; 6];
    for i in 0..3 {
        let mut lo = points[0][i];
        let mut hi = points[0][i];
        for p in &points[1..] {
            if p[i] < lo {
                lo = p[i];
            }
            if p[i] > hi {
                hi = p[i];
            }
        }
        b[i] = lo;
        b[i + 3] = hi;
    }
    b
}

/// max(a, 0, b) as Python picks it (first of equals).
fn max3_zero(a: f64, b: f64) -> f64 {
    let mut m = a;
    if 0.0 > m {
        m = 0.0;
    }
    if b > m {
        m = b;
    }
    m
}

pub fn box_distance2(p: Vec3, b: &Aabb) -> f64 {
    py_sum((0..3).map(|i| max3_zero(b[i] - p[i], p[i] - b[i + 3]).powi(2)))
}

/// Exact rational squared distance, rounded once, then two ULPs downward.
pub fn box_distance_lower(point: Vec3, b: &Aabb) -> f64 {
    let zero = Q::zero();
    let mut squared = Q::zero();
    for i in 0..3 {
        let lo = q(b[i]) - q(point[i]);
        let hi = q(point[i]) - q(b[i + 3]);
        let mut m = lo;
        if zero > m {
            m = zero.clone();
        }
        if hi > m {
            m = hi;
        }
        squared += &m * &m;
    }
    let value = q_to_f64(&squared).sqrt();
    let low = value.next_down().next_down();
    if low > 0.0 {
        low
    } else {
        0.0
    }
}

pub fn triangle_closest(p: Vec3, tri: &Tri3) -> Vec3 {
    let [a, b, c] = *tri;
    let ab = v_sub(b, a);
    let ac = v_sub(c, a);
    let ap = v_sub(p, a);
    let d1 = v_dot(ab, ap);
    let d2 = v_dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = v_sub(p, b);
    let d3 = v_dot(ab, bp);
    let d4 = v_dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 != d3 {
        return v_add(a, v_mul(ab, d1 / (d1 - d3)));
    }
    let cp = v_sub(p, c);
    let d5 = v_dot(ab, cp);
    let d6 = v_dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 && d2 != d6 {
        return v_add(a, v_mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    let edge = (d4 - d3) + (d5 - d6);
    if va <= 0.0 && d4 >= d3 && d5 >= d6 && edge != 0.0 {
        return v_add(b, v_mul(v_sub(c, b), (d4 - d3) / edge));
    }
    let denom = va + vb + vc;
    if denom.abs() < 1e-24 {
        let mut best: Option<(f64, Vec3)> = None;
        for (x, y) in [(a, b), (b, c), (c, a)] {
            let xy = v_sub(y, x);
            let size = v_dot(xy, xy);
            let t = if size != 0.0 {
                // max(0, min(1, v)) keeps the first of equals.
                let v = v_dot(v_sub(p, x), xy) / size;
                let inner = if v < 1.0 { v } else { 1.0 };
                if inner > 0.0 {
                    inner
                } else {
                    0.0
                }
            } else {
                0.0
            };
            let cand = v_add(x, v_mul(xy, t));
            let d = v_sub(p, cand);
            let key = v_dot(d, d);
            if best.is_none_or(|(bk, _)| key < bk) {
                best = Some((key, cand));
            }
        }
        return best.expect("three candidates").1;
    }
    v_add(a, v_add(v_mul(ab, vb / denom), v_mul(ac, vc / denom)))
}

pub fn triangle_distance2(p: Vec3, tri: &Tri3) -> f64 {
    let d = v_sub(p, triangle_closest(p, tri));
    v_dot(d, d)
}

type Q3 = [Q; 3];

fn q3(v: Vec3) -> Q3 {
    [q(v[0]), q(v[1]), q(v[2])]
}

fn q_sub(a: &Q3, b: &Q3) -> Q3 {
    [&a[0] - &b[0], &a[1] - &b[1], &a[2] - &b[2]]
}

fn q_add(a: &Q3, b: &Q3) -> Q3 {
    [&a[0] + &b[0], &a[1] + &b[1], &a[2] + &b[2]]
}

fn q_mul(a: &Q3, s: &Q) -> Q3 {
    [&a[0] * s, &a[1] * s, &a[2] * s]
}

fn q_dot(a: &Q3, b: &Q3) -> Q {
    &a[0] * &b[0] + &a[1] * &b[1] + &a[2] * &b[2]
}

/// triangle_closest over exact rationals (Python Fraction inputs).
fn triangle_closest_exact(p: &Q3, tri: &[Q3; 3]) -> Q3 {
    let zero = Q::zero();
    let [a, b, c] = tri;
    let ab = q_sub(b, a);
    let ac = q_sub(c, a);
    let ap = q_sub(p, a);
    let d1 = q_dot(&ab, &ap);
    let d2 = q_dot(&ac, &ap);
    if d1 <= zero && d2 <= zero {
        return a.clone();
    }
    let bp = q_sub(p, b);
    let d3 = q_dot(&ab, &bp);
    let d4 = q_dot(&ac, &bp);
    if d3 >= zero && d4 <= d3 {
        return b.clone();
    }
    let vc = &d1 * &d4 - &d3 * &d2;
    if vc <= zero && d1 >= zero && d3 <= zero && d1 != d3 {
        return q_add(a, &q_mul(&ab, &(&d1 / (&d1 - &d3))));
    }
    let cp = q_sub(p, c);
    let d5 = q_dot(&ab, &cp);
    let d6 = q_dot(&ac, &cp);
    if d6 >= zero && d5 <= d6 {
        return c.clone();
    }
    let vb = &d5 * &d2 - &d1 * &d6;
    if vb <= zero && d2 >= zero && d6 <= zero && d2 != d6 {
        return q_add(a, &q_mul(&ac, &(&d2 / (&d2 - &d6))));
    }
    let va = &d3 * &d6 - &d5 * &d4;
    let edge = (&d4 - &d3) + (&d5 - &d6);
    if va <= zero && d4 >= d3 && d5 >= d6 && !edge.is_zero() {
        return q_add(b, &q_mul(&q_sub(c, b), &((&d4 - &d3) / &edge)));
    }
    let denom = &va + &vb + &vc;
    if denom.abs() < q(1e-24) {
        let one = Q::one();
        let mut best: Option<(Q, Q3)> = None;
        for (x, y) in [(a, b), (b, c), (c, a)] {
            let xy = q_sub(y, x);
            let size = q_dot(&xy, &xy);
            let t = if size.is_zero() {
                zero.clone()
            } else {
                let v = q_dot(&q_sub(p, x), &xy) / &size;
                let inner = if v < one { v } else { one.clone() };
                if inner > zero {
                    inner
                } else {
                    zero.clone()
                }
            };
            let cand = q_add(x, &q_mul(&xy, &t));
            let d = q_sub(p, &cand);
            let key = q_dot(&d, &d);
            if best.as_ref().is_none_or(|(bk, _)| key < *bk) {
                best = Some((key, cand));
            }
        }
        return best.expect("three candidates").1;
    }
    q_add(
        a,
        &q_add(&q_mul(&ab, &(&vb / &denom)), &q_mul(&ac, &(&vc / &denom))),
    )
}

/// Exact distance to one target face, rounded once, plus two outward ULPs.
pub fn triangle_distance_upper(point: Vec3, tri: &Tri3) -> f64 {
    let p = q3(point);
    let t = [q3(tri[0]), q3(tri[1]), q3(tri[2])];
    let nearest = triangle_closest_exact(&p, &t);
    let delta = q_sub(&p, &nearest);
    let squared = q_dot(&delta, &delta);
    q_to_f64(&squared).sqrt().next_up().next_up()
}

// ---------------------------------------------------------------------------
// Exact 2D convex polygon subtraction for triangle_union_bound
// ---------------------------------------------------------------------------

type Q2 = [Q; 2];

fn cross2(a: &Q2, b: &Q2, p: &Q2) -> Q {
    (&b[0] - &a[0]) * (&p[1] - &a[1]) - (&b[1] - &a[1]) * (&p[0] - &a[0])
}

fn area2(poly: &[Q2]) -> Q {
    let n = poly.len();
    let mut sum = Q::zero();
    for i in 0..n {
        let a = &poly[i];
        let b = &poly[(i + 1) % n];
        sum += &a[0] * &b[1] - &a[1] * &b[0];
    }
    sum
}

fn halfplane(poly: &[Q2], a: &Q2, b: &Q2, inside: bool) -> Vec<Q2> {
    let zero = Q::zero();
    let Some(last) = poly.last() else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut prev = last.clone();
    let mut prev_d = cross2(a, b, &prev);
    for cur in poly {
        let cur_d = cross2(a, b, cur);
        let before = if inside {
            prev_d >= zero
        } else {
            prev_d <= zero
        };
        let after = if inside { cur_d >= zero } else { cur_d <= zero };
        if before != after {
            let t = &prev_d / (&prev_d - &cur_d);
            result.push([
                &prev[0] + &t * (&cur[0] - &prev[0]),
                &prev[1] + &t * (&cur[1] - &prev[1]),
            ]);
        }
        if after {
            result.push(cur.clone());
        }
        prev = cur.clone();
        prev_d = cur_d;
    }
    result
}

fn subtract_triangle_2d(poly: &[Q2], tri: &[Q2; 3]) -> Vec<Vec<Q2>> {
    let mut tri = tri.clone();
    if area2(&tri) < Q::zero() {
        tri.reverse();
    }
    let mut pieces = Vec::new();
    let mut rem = poly.to_vec();
    for i in 0..3 {
        let a = &tri[i];
        let b = &tri[(i + 1) % 3];
        let outside = halfplane(&rem, a, b, false);
        if outside.len() >= 3 && !area2(&outside).is_zero() {
            pieces.push(outside);
        }
        rem = halfplane(&rem, a, b, true);
        if rem.is_empty() {
            break;
        }
    }
    pieces
}

// ---------------------------------------------------------------------------
// Surface BVH
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum BvhNode {
    Leaf {
        box_: Aabb,
        faces: Vec<usize>,
    },
    Branch {
        box_: Aabb,
        left: usize,
        right: usize,
    },
}

impl BvhNode {
    fn aabb(&self) -> &Aabb {
        match self {
            BvhNode::Leaf { box_, .. } | BvhNode::Branch { box_, .. } => box_,
        }
    }
}

/// heapq entry (distance, node): Python tuple order, equal floats tie on node.
#[derive(Clone, Copy)]
struct HeapEntry {
    dist: f64,
    idx: usize,
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for HeapEntry {}
impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed for a min-heap.
        other
            .dist
            .partial_cmp(&self.dist)
            .unwrap_or(Ordering::Equal)
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<Tri3>,
    pub bounds: Aabb,
    nodes: Vec<BvhNode>,
}

/// Dict key of a float tuple: -0.0 and 0.0 are the same key.
pub fn vec3_key(v: Vec3) -> [u64; 3] {
    [
        if v[0] == 0.0 { 0 } else { v[0].to_bits() },
        if v[1] == 0.0 { 0 } else { v[1].to_bits() },
        if v[2] == 0.0 { 0 } else { v[2].to_bits() },
    ]
}

impl Surface {
    pub fn new(raw_vertices: &[Vec3], indices: &[u32]) -> Result<Self> {
        if !indices.len().is_multiple_of(3) {
            bail!("triangle index count is not divisible by three");
        }
        if raw_vertices.is_empty()
            || raw_vertices
                .iter()
                .any(|p| !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite())
        {
            bail!("invalid or nonfinite surface vertices");
        }
        if indices.iter().any(|&i| (i as usize) >= raw_vertices.len()) {
            bail!("invalid surface triangle index");
        }
        if indices.is_empty() {
            bail!("empty triangle surface");
        }
        let mut triangles = Vec::with_capacity(indices.len() / 3);
        let mut seen = HashSet::new();
        let mut vertices = Vec::new();
        for chunk in indices.as_chunks::<3>().0 {
            let tri = [
                raw_vertices[chunk[0] as usize],
                raw_vertices[chunk[1] as usize],
                raw_vertices[chunk[2] as usize],
            ];
            for p in tri {
                if seen.insert(vec3_key(p)) {
                    vertices.push(p);
                }
            }
            triangles.push(tri);
        }
        let b = bounds(&vertices);
        let mut s = Self {
            vertices,
            triangles,
            bounds: b,
            nodes: Vec::new(),
        };
        let all: Vec<usize> = (0..s.triangles.len()).collect();
        s.build(all);
        Ok(s)
    }

    fn build(&mut self, mut faces: Vec<usize>) -> usize {
        let mut pts = Vec::with_capacity(faces.len() * 3);
        for &fi in &faces {
            pts.extend_from_slice(&self.triangles[fi]);
        }
        let box_ = bounds(&pts);
        let idx = self.nodes.len();
        self.nodes.push(BvhNode::Leaf {
            box_,
            faces: Vec::new(),
        });
        if faces.len() <= 12 {
            self.nodes[idx] = BvhNode::Leaf { box_, faces };
        } else {
            let mut axis = 0;
            for i in 1..3 {
                if box_[i + 3] - box_[i] > box_[axis + 3] - box_[axis] {
                    axis = i;
                }
            }
            let keys: HashMap<usize, f64> = faces
                .iter()
                .map(|&f| (f, py_sum(self.triangles[f].iter().map(|p| p[axis]))))
                .collect();
            faces.sort_by(|a, b| keys[a].partial_cmp(&keys[b]).unwrap_or(Ordering::Equal));
            let mid = faces.len() / 2;
            let right_faces = faces.split_off(mid);
            let left = self.build(faces);
            let right = self.build(right_faces);
            self.nodes[idx] = BvhNode::Branch { box_, left, right };
        }
        idx
    }

    pub fn closest_face(&self, point: Vec3) -> (f64, Vec3, usize) {
        let mut best = f64::INFINITY;
        let mut nearest = [0.0; 3];
        let mut selected = 0usize;
        let mut queue = BinaryHeap::new();
        queue.push(HeapEntry {
            dist: box_distance2(point, &self.bounds),
            idx: 0,
        });
        while let Some(HeapEntry { dist: lower, idx }) = queue.pop() {
            if lower > best {
                break;
            }
            match &self.nodes[idx] {
                BvhNode::Leaf { faces, .. } => {
                    for &face in faces {
                        let q = triangle_closest(point, &self.triangles[face]);
                        let d = v_sub(point, q);
                        let d2 = v_dot(d, d);
                        if d2 < best {
                            best = d2;
                            nearest = q;
                            selected = face;
                        }
                    }
                }
                BvhNode::Branch { left, right, .. } => {
                    for &child in &[*left, *right] {
                        let d = box_distance2(point, self.nodes[child].aabb());
                        if d <= best {
                            queue.push(HeapEntry {
                                dist: d,
                                idx: child,
                            });
                        }
                    }
                }
            }
        }
        let best = if 0.0 >= best { 0.0 } else { best };
        (best.sqrt(), nearest, selected)
    }

    pub fn closest(&self, point: Vec3) -> (f64, Vec3) {
        let (d, q, _) = self.closest_face(point);
        (d, q)
    }

    pub fn closest_triangle(&self, point: Vec3) -> (f64, Vec3, Tri3) {
        let (d, q, f) = self.closest_face(point);
        (d, q, self.triangles[f])
    }

    pub fn distance(&self, point: Vec3) -> f64 {
        self.closest_face(point).0
    }

    pub fn nearby_faces(&self, query: &Aabb) -> Vec<usize> {
        let mut out = Vec::new();
        let mut pending = vec![0usize];
        while let Some(idx) = pending.pop() {
            let nb = self.nodes[idx].aabb();
            if (0..3).any(|i| nb[i] > query[i + 3] || nb[i + 3] < query[i]) {
                continue;
            }
            match &self.nodes[idx] {
                BvhNode::Leaf { faces, .. } => out.extend_from_slice(faces),
                BvhNode::Branch { left, right, .. } => {
                    pending.push(*left);
                    pending.push(*right);
                }
            }
        }
        out
    }

    /// Exact rational coverage of a triangle by nearby target faces.
    pub fn triangle_union_bound(&self, tri: &Tri3, tolerance: f64) -> Option<f64> {
        let mut qbox = bounds(tri);
        for (i, v) in qbox.iter_mut().enumerate() {
            *v += if i < 3 { -tolerance } else { tolerance };
        }
        let faces: Vec<Tri3> = self
            .nearby_faces(&qbox)
            .into_iter()
            .map(|face| self.triangles[face])
            .collect();
        union_bound_over(tri, tolerance, &faces)
    }
}

/// Coverage of a triangle by candidate faces taken in the given order, as the
/// Python CandidateSurface did. The order decides which faces bound the gap.
pub fn union_bound_over(tri: &Tri3, tolerance: f64, faces: &[Tri3]) -> Option<f64> {
    let a = q3(tri[0]);
    let b = q3(tri[1]);
    let c = q3(tri[2]);
    let ab = q_sub(&b, &a);
    let ac = q_sub(&c, &a);
    let normal = [
        &ab[1] * &ac[2] - &ab[2] * &ac[1],
        &ab[2] * &ac[0] - &ab[0] * &ac[2],
        &ab[0] * &ac[1] - &ab[1] * &ac[0],
    ];
    let mut axis = 0;
    for i in 1..3 {
        if normal[i].abs() > normal[axis].abs() {
            axis = i;
        }
    }
    if normal[axis].is_zero() || tolerance < 0.0 {
        return None;
    }
    let keep: [usize; 2] = match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let proj = |p: &Q3| -> Q2 { [p[keep[0]].clone(), p[keep[1]].clone()] };
    let mut uncovered: Vec<Vec<Q2>> = vec![vec![proj(&a), proj(&b), proj(&c)]];
    let threshold = q(tolerance);
    let mut upper = Q::zero();
    let mut ops = 0usize;
    for (count, face) in faces.iter().enumerate() {
        if count >= 2048 {
            return None;
        }
        let target = [q3(face[0]), q3(face[1]), q3(face[2])];
        let mut distance: Option<Q> = None;
        for p in &target {
            let s = &normal[keep[0]] * (&p[keep[0]] - &a[keep[0]])
                + &normal[keep[1]] * (&p[keep[1]] - &a[keep[1]]);
            let d = (&p[axis] - &a[axis] + s / &normal[axis]).abs();
            if distance.as_ref().is_none_or(|m| d > *m) {
                distance = Some(d);
            }
        }
        let distance = distance.expect("three vertices");
        if distance > threshold {
            continue;
        }
        let clip = [proj(&target[0]), proj(&target[1]), proj(&target[2])];
        if area2(&clip).is_zero() {
            continue;
        }
        let mut pieces = Vec::new();
        for poly in &uncovered {
            pieces.extend(subtract_triangle_2d(poly, &clip));
            ops += 1;
            if ops > 10_000 || pieces.len() > 512 {
                return None;
            }
        }
        uncovered = pieces;
        if distance > upper {
            upper = distance;
        }
        if uncovered.is_empty() {
            return Some(q_to_f64(&upper));
        }
    }
    None
}

pub fn sample_points(points: &[Vec3], count: usize) -> Result<Vec<Vec3>> {
    if points.len() <= count {
        return Ok(points.to_vec());
    }
    if count < 2 {
        bail!("sample count must be at least two");
    }
    Ok((0..count)
        .map(|i| points[i * (points.len() - 1) / (count - 1)])
        .collect())
}

pub fn surface_samples(s: &Surface, count: usize) -> Result<Vec<Vec3>> {
    let half = (count / 2).max(2);
    let mut out = sample_points(&s.vertices, half)?;
    let centres: Vec<Vec3> = s
        .triangles
        .iter()
        .map(|t| v_mul(v_add(v_add(t[0], t[1]), t[2]), 1.0 / 3.0))
        .collect();
    out.extend(sample_points(&centres, half)?);
    Ok(out)
}

pub fn require_rigid(tr: &Transform3) -> Result<()> {
    let r = &tr.rotation;
    let t = &tr.translation;
    if r.iter().flatten().any(|v| !v.is_finite()) || t.iter().any(|v| !v.is_finite()) {
        bail!("nonfinite collision/placement transform");
    }
    for i in 0..3 {
        for j in 0..3 {
            let expected = if i == j { 1.0 } else { 0.0 };
            if (v_dot(r[i], r[j]) - expected).abs() > 0.001 {
                bail!("nonrigid transform requires world-space surface measurement");
            }
        }
    }
    Ok(())
}

pub fn primitive_samples(prim: &PyJson) -> Result<Vec<Vec3>> {
    let tr = Transform3::from_json(prim)?;
    require_rigid(&tr)?;
    let kind = prim.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let used: &[usize] = match kind {
        "box" => &[0, 1, 2],
        "sphere" => &[0],
        "cylinder" => &[0, 1],
        other => bail!("unsupported collision primitive {other}"),
    };
    let dims_val = prim.get("dims").unwrap_or(&PyJson::Null);
    let dims_arr = dims_val
        .as_arr()
        .ok_or_else(|| anyhow::anyhow!("invalid collision primitive dimensions: {kind}"))?;
    let nm = prim.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let bad_dims = || {
        anyhow::anyhow!(
            "invalid collision primitive dimensions: {kind} {} {}",
            crate::util::py_repr(nm),
            crate::alignment::pynum::py_repr(dims_val)
        )
    };
    if dims_arr.len() != 3 {
        return Err(bad_dims());
    }
    let dims = [
        dims_arr[0].as_f64().unwrap_or(f64::NAN),
        dims_arr[1].as_f64().unwrap_or(f64::NAN),
        dims_arr[2].as_f64().unwrap_or(f64::NAN),
    ];
    if used.iter().any(|&i| !dims[i].is_finite() || dims[i] < 0.0) {
        return Err(bad_dims());
    }
    let [x, y, z] = dims;
    let mut pts = Vec::new();
    match kind {
        "box" => {
            for a in [-1.0_f64, 0.0, 1.0] {
                for b in [-1.0_f64, 0.0, 1.0] {
                    for c in [-1.0_f64, 0.0, 1.0] {
                        if (a.abs() + b.abs() + c.abs()) >= 1.0
                            && (a.abs() == 1.0 || b.abs() == 1.0 || c.abs() == 1.0)
                        {
                            pts.push([a * x, b * y, c * z]);
                        }
                    }
                }
            }
        }
        "sphere" => {
            for lat in 1..8 {
                let angle = std::f64::consts::PI * (lat as f64) / 8.0;
                for lon in 0..16 {
                    let az = std::f64::consts::TAU * (lon as f64) / 16.0;
                    pts.push([
                        x * angle.sin() * az.cos(),
                        x * angle.cos(),
                        x * angle.sin() * az.sin(),
                    ]);
                }
            }
            pts.push([0.0, x, 0.0]);
            pts.push([0.0, -x, 0.0]);
        }
        "cylinder" => {
            for h in [-y / 2.0, 0.0, y / 2.0] {
                for i in 0..16 {
                    let a = std::f64::consts::TAU * (i as f64) / 16.0;
                    pts.push([x * a.cos(), h, x * a.sin()]);
                }
            }
            pts.push([0.0, -y / 2.0, 0.0]);
            pts.push([0.0, y / 2.0, 0.0]);
        }
        _ => unreachable!(),
    }
    Ok(pts.into_iter().map(|p| placed(p, &tr)).collect())
}

pub fn primitive_distance(point: Vec3, prim: &PyJson) -> Result<f64> {
    let tr = Transform3::from_json(prim)?;
    let delta = v_sub(point, tr.translation);
    let local = [
        v_dot(tr.rotation[0], delta),
        v_dot(tr.rotation[1], delta),
        v_dot(tr.rotation[2], delta),
    ];
    let kind = prim.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let dims_arr = prim.get("dims").and_then(|v| v.as_arr()).unwrap();
    let dims = [
        dims_arr[0].as_f64().unwrap_or(0.0),
        dims_arr[1].as_f64().unwrap_or(0.0),
        dims_arr[2].as_f64().unwrap_or(0.0),
    ];
    match kind {
        "sphere" => Ok((v_dot(local, local).sqrt() - dims[0]).abs()),
        "box" => {
            let q = [
                local[0].abs() - dims[0],
                local[1].abs() - dims[1],
                local[2].abs() - dims[2],
            ];
            let out_sq = py_sum(q.iter().map(|&v| v.max(0.0).powi(2)));
            let inside = q.iter().copied().fold(f64::NEG_INFINITY, f64::max).min(0.0);
            Ok((out_sq.sqrt() + inside).abs())
        }
        "cylinder" => {
            let q = [
                pynum::hypot(&[local[0], local[2]]) - dims[0],
                local[1].abs() - dims[1] / 2.0,
            ];
            let out_sq = py_sum(q.iter().map(|&v| v.max(0.0).powi(2)));
            let inside = q[0].max(q[1]).min(0.0);
            Ok((out_sq.sqrt() + inside).abs())
        }
        other => bail!("unsupported collision primitive {other}"),
    }
}

// ---------------------------------------------------------------------------
// Continuous surface patches & adaptive subdivision certification
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum ParamKind {
    Sphere { r: f64, tr: Transform3 },
    CylSide { r: f64, tr: Transform3 },
    CylCap { h: f64, tr: Transform3 },
}

impl ParamKind {
    pub fn point(&self, u: f64, v: f64) -> Vec3 {
        match self {
            ParamKind::Sphere { r, tr } => placed(
                [r * u.sin() * v.cos(), r * u.cos(), r * u.sin() * v.sin()],
                tr,
            ),
            ParamKind::CylSide { r, tr } => placed([r * u.cos(), v, r * u.sin()], tr),
            ParamKind::CylCap { h, tr } => placed([v * u.cos(), *h, v * u.sin()], tr),
        }
    }

    pub fn radius(&self, lim: [f64; 4]) -> f64 {
        let [u0, u1, v0, v1] = lim;
        match self {
            ParamKind::Sphere { r, .. } => r * ((u1 - u0) + (v1 - v0)) / 2.0,
            ParamKind::CylSide { r, .. } => r * (u1 - u0) / 2.0 + (v1 - v0) / 2.0,
            ParamKind::CylCap { .. } => v1 * (u1 - u0) / 2.0 + (v1 - v0) / 2.0,
        }
    }
}

#[derive(Clone, Debug)]
pub enum PatchDomain {
    Triangle(Tri3),
    Param {
        kind: ParamKind,
        limits: [f64; 4],
        depth: usize,
    },
}

#[derive(Clone, Debug)]
pub struct Patch {
    pub domain: PatchDomain,
    pub centre: Vec3,
    pub radius: f64,
    pub identity: Vec<PyJson>,
}

pub fn triangle_patch(tri: Tri3, identity: Vec<PyJson>) -> Patch {
    let centre = v_mul(v_add(v_add(tri[0], tri[1]), tri[2]), 1.0 / 3.0);
    let radius = tri.iter().map(|&p| v_dist(centre, p)).fold(0.0, f64::max);
    Patch {
        domain: PatchDomain::Triangle(tri),
        centre,
        radius,
        identity,
    }
}

pub fn param_patch(
    kind: ParamKind,
    limits: [f64; 4],
    depth: usize,
    identity: Vec<PyJson>,
) -> Patch {
    let centre = kind.point((limits[0] + limits[1]) / 2.0, (limits[2] + limits[3]) / 2.0);
    let radius = kind.radius(limits);
    Patch {
        domain: PatchDomain::Param {
            kind,
            limits,
            depth,
        },
        centre,
        radius,
        identity,
    }
}

pub fn split_patch(patch: &Patch) -> [Patch; 2] {
    match &patch.domain {
        PatchDomain::Triangle(t) => {
            let pairs = [(0, 1), (1, 2), (2, 0)];
            // Python max() keeps the first longest edge.
            let mut best = pairs[0];
            let mut best_d = v_dist(t[best.0], t[best.1]);
            for &(i, j) in &pairs[1..] {
                let d = v_dist(t[i], t[j]);
                if d > best_d {
                    best = (i, j);
                    best_d = d;
                }
            }
            let (a, b) = best;
            let c = 3 - a - b;
            let mid = v_mul(v_add(t[a], t[b]), 0.5);
            [
                triangle_patch([t[a], mid, t[c]], patch.identity.clone()),
                triangle_patch([mid, t[b], t[c]], patch.identity.clone()),
            ]
        }
        PatchDomain::Param {
            kind,
            limits,
            depth,
        } => {
            let [u0, u1, v0, v1] = *limits;
            let halves = if depth % 2 == 1 {
                let m = (v0 + v1) / 2.0;
                [[u0, u1, v0, m], [u0, u1, m, v1]]
            } else {
                let m = (u0 + u1) / 2.0;
                [[u0, m, v0, v1], [m, u1, v0, v1]]
            };
            let mut next_id = patch.identity.clone();
            if let Some(last) = next_id.last_mut() {
                *last = PyJson::Int((depth + 1) as i64);
            }
            [
                param_patch(kind.clone(), halves[0], depth + 1, next_id.clone()),
                param_patch(kind.clone(), halves[1], depth + 1, next_id),
            ]
        }
    }
}

pub fn primitive_patches(prim: &PyJson, index: usize) -> Result<Vec<Patch>> {
    let _ = primitive_samples(prim)?;
    let tr = Transform3::from_json(prim)?;
    let kind = prim.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let dims_arr = prim.get("dims").and_then(|v| v.as_arr()).unwrap();
    let dims = [
        dims_arr[0].as_f64().unwrap(),
        dims_arr[1].as_f64().unwrap(),
        dims_arr[2].as_f64().unwrap(),
    ];
    let mut out = Vec::new();
    match kind {
        "box" => {
            for axis in 0..3 {
                let other: Vec<usize> = (0..3).filter(|&i| i != axis).collect();
                for sign in [-1.0, 1.0] {
                    let mut corners = [[0.0; 3]; 4];
                    for (ci, (a, b)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                        .into_iter()
                        .enumerate()
                    {
                        let mut p = [0.0; 3];
                        p[axis] = sign * dims[axis];
                        p[other[0]] = a * dims[other[0]];
                        p[other[1]] = b * dims[other[1]];
                        corners[ci] = placed(p, &tr);
                    }
                    for tri in [[0, 1, 2], [0, 2, 3]] {
                        out.push(triangle_patch(
                            [corners[tri[0]], corners[tri[1]], corners[tri[2]]],
                            vec![
                                PyJson::Str("primitive".into()),
                                PyJson::Int(index as i64),
                                PyJson::Int(axis as i64),
                                PyJson::Int(sign as i64),
                            ],
                        ));
                    }
                }
            }
        }
        "sphere" => {
            let pk = ParamKind::Sphere { r: dims[0], tr };
            for i in 0..8 {
                for j in 0..16 {
                    out.push(param_patch(
                        pk.clone(),
                        [
                            std::f64::consts::PI * (i as f64) / 8.0,
                            std::f64::consts::PI * ((i + 1) as f64) / 8.0,
                            std::f64::consts::TAU * (j as f64) / 16.0,
                            std::f64::consts::TAU * ((j + 1) as f64) / 16.0,
                        ],
                        0,
                        vec![
                            PyJson::Str("sphere".into()),
                            PyJson::Int(index as i64),
                            PyJson::Int(0),
                        ],
                    ));
                }
            }
        }
        _ => {
            let side_k = ParamKind::CylSide {
                r: dims[0],
                tr: tr.clone(),
            };
            let y = dims[1];
            for j in 0..16 {
                let a0 = std::f64::consts::TAU * (j as f64) / 16.0;
                let a1 = std::f64::consts::TAU * ((j + 1) as f64) / 16.0;
                out.push(param_patch(
                    side_k.clone(),
                    [a0, a1, -y / 2.0, y / 2.0],
                    0,
                    vec![
                        PyJson::Str("cylinder_side".into()),
                        PyJson::Int(index as i64),
                        PyJson::Int(0),
                    ],
                ));
                for h in [-y / 2.0, y / 2.0] {
                    out.push(param_patch(
                        ParamKind::CylCap { h, tr: tr.clone() },
                        [a0, a1, 0.0, dims[0]],
                        0,
                        vec![
                            PyJson::Str("cylinder_cap".into()),
                            PyJson::Int(index as i64),
                            PyJson::Int(0),
                        ],
                    ));
                }
            }
        }
    }
    Ok(out)
}

pub trait ConvexTarget {
    fn closest_tri(&self, p: Vec3) -> (f64, Vec3, Tri3);
    fn union_bound(&self, tri: &Tri3, tol: f64) -> Option<f64>;
}

impl ConvexTarget for Surface {
    fn closest_tri(&self, p: Vec3) -> (f64, Vec3, Tri3) {
        self.closest_triangle(p)
    }
    fn union_bound(&self, tri: &Tri3, tol: f64) -> Option<f64> {
        self.triangle_union_bound(tri, tol)
    }
}

pub fn certify_surface<E, W>(
    originals: &[Patch],
    mut evaluate: E,
    lipschitz: f64,
    tolerance: f64,
    max_cells: usize,
    convex_target: Option<&dyn ConvexTarget>,
    mut witness_evaluate: Option<W>,
) -> Result<PyJson>
where
    E: FnMut(Vec3) -> Result<(f64, f64, Vec<(String, PyJson)>)>,
    W: FnMut(Vec3) -> Result<(f64, Vec<(String, PyJson)>)>,
{
    let mut cells = 0usize;
    let mut queries = 0usize;
    let mut certified = 0usize;
    let mut observed = f64::NEG_INFINITY;
    let mut witnessed: Option<PyJson> = None;
    let mut upper_max = f64::NEG_INFINITY;
    type EvalEntry = (f64, f64, Vec<(String, PyJson)>);
    let mut values: HashMap<[u64; 3], EvalEntry> = HashMap::new();

    let make_witness = |p: Vec3, id: &[PyJson], detail: &[(String, PyJson)]| -> PyJson {
        let mut entries = vec![
            (
                "point".to_string(),
                PyJson::Arr(p.iter().copied().map(PyJson::Float).collect()),
            ),
            ("domain".to_string(), PyJson::Arr(id.to_vec())),
        ];
        for (k, v) in detail {
            entries.push((k.clone(), v.clone()));
        }
        PyJson::obj_ord(entries)
    };

    let prepass_started = Instant::now();
    for (original_index, patch) in originals.iter().enumerate() {
        let mut pts = vec![patch.centre];
        match &patch.domain {
            PatchDomain::Triangle(t) => pts.extend_from_slice(t),
            PatchDomain::Param { kind, limits, .. } => {
                for u in [limits[0], limits[1]] {
                    for v in [limits[2], limits[3]] {
                        pts.push(kind.point(u, v));
                    }
                }
            }
        }
        for p in pts {
            let (actual, detail) = if let Some(ref mut wfn) = witness_evaluate {
                queries += 1;
                wfn(p)?
            } else {
                let k = vec3_key(p);
                if let std::collections::hash_map::Entry::Vacant(e) = values.entry(k) {
                    queries += 1;
                    e.insert(evaluate(p)?);
                }
                let (_, a, d) = &values[&k];
                (*a, d.clone())
            };
            if !actual.is_finite() {
                bail!("nonfinite continuous surface witness");
            }
            if actual > observed {
                observed = actual;
                witnessed = Some(make_witness(p, &patch.identity, &detail));
            }
            let eps = 1e-9 * p.iter().map(|v| v.abs()).fold(1.0_f64, f64::max);
            if actual > tolerance + eps {
                return Ok(PyJson::obj_ord([
                    ("status", PyJson::Str("offender".into())),
                    ("cells", PyJson::Int(0)),
                    ("queries", PyJson::Int(queries as i64)),
                    ("certified_patches", PyJson::Int(0)),
                    ("maximum_observed_m", PyJson::Float(observed)),
                    ("witness", witnessed.unwrap_or(PyJson::Null)),
                    ("complete", PyJson::Bool(false)),
                    ("prepass_patches", PyJson::Int((original_index + 1) as i64)),
                    (
                        "prepass_seconds",
                        PyJson::Float(prepass_started.elapsed().as_secs_f64()),
                    ),
                ]));
            }
        }
        if values.len() > 32_768 {
            values.clear();
        }
    }
    let prepass_seconds = prepass_started.elapsed().as_secs_f64();

    for original in originals {
        let mut pending = vec![original.clone()];
        while let Some(patch) = pending.pop() {
            if cells >= max_cells {
                return Ok(PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".into())),
                    (
                        "reason",
                        PyJson::Str("continuous certificate work limit".into()),
                    ),
                    ("cells", PyJson::Int(cells as i64)),
                    ("queries", PyJson::Int(queries as i64)),
                    ("certified_patches", PyJson::Int(certified as i64)),
                    (
                        "maximum_observed_m",
                        if witnessed.is_some() {
                            PyJson::Float(observed)
                        } else {
                            PyJson::Null
                        },
                    ),
                    ("witness", witnessed.unwrap_or(PyJson::Null)),
                    ("complete", PyJson::Bool(false)),
                    ("prepass_patches", PyJson::Int(originals.len() as i64)),
                    ("prepass_seconds", PyJson::Float(prepass_seconds)),
                ]));
            }
            cells += 1;
            let mut pts = vec![patch.centre];
            if let PatchDomain::Triangle(t) = &patch.domain {
                pts.extend_from_slice(t);
            }
            let mut results = Vec::with_capacity(pts.len());
            for &p in &pts {
                let k = vec3_key(p);
                if let std::collections::hash_map::Entry::Vacant(e) = values.entry(k) {
                    queries += 1;
                    e.insert(evaluate(p)?);
                }
                let (bound, actual, detail) = &values[&k];
                if !bound.is_finite() || !actual.is_finite() {
                    bail!("nonfinite continuous surface residual");
                }
                if *actual > observed {
                    observed = *actual;
                    witnessed = Some(make_witness(p, &patch.identity, detail));
                }
                results.push((p, *bound, *actual));
            }
            let eps = 1e-9
                * pts
                    .iter()
                    .flat_map(|p| p.iter())
                    .map(|v| v.abs())
                    .fold(1.0_f64, f64::max);
            if observed > tolerance + eps {
                return Ok(PyJson::obj_ord([
                    ("status", PyJson::Str("offender".into())),
                    ("cells", PyJson::Int(cells as i64)),
                    ("queries", PyJson::Int(queries as i64)),
                    ("certified_patches", PyJson::Int(certified as i64)),
                    ("maximum_observed_m", PyJson::Float(observed)),
                    ("witness", witnessed.unwrap_or(PyJson::Null)),
                    ("complete", PyJson::Bool(false)),
                    ("prepass_patches", PyJson::Int(originals.len() as i64)),
                    ("prepass_seconds", PyJson::Float(prepass_seconds)),
                ]));
            }
            let mut upper = results[0].1 + lipschitz * patch.radius;
            if let PatchDomain::Triangle(t) = &patch.domain {
                for &(p, val, _) in &results[1..] {
                    let max_d = t.iter().map(|&q| v_dist(p, q)).fold(0.0, f64::max);
                    upper = upper.min(val + lipschitz * max_d);
                }
                if let Some(target) = convex_target {
                    let (_, _, target_tri) = target.closest_tri(patch.centre);
                    let face_max = t
                        .iter()
                        .map(|&p| triangle_distance_upper(p, &target_tri))
                        .fold(0.0_f64, f64::max);
                    upper = upper.min(face_max);
                    if upper + eps > tolerance {
                        if let Some(u) = target.union_bound(t, tolerance - eps) {
                            upper = upper.min(u);
                        }
                    }
                }
            }
            if upper + eps <= tolerance {
                certified += 1;
                upper_max = upper_max.max(upper + eps);
            } else if results[0].1 > tolerance + eps && results[0].2 <= tolerance {
                return Ok(PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".into())),
                    (
                        "reason",
                        PyJson::Str(
                            "conservative reverse bound cannot certify donor detail".into(),
                        ),
                    ),
                    ("cells", PyJson::Int(cells as i64)),
                    ("queries", PyJson::Int(queries as i64)),
                    ("certified_patches", PyJson::Int(certified as i64)),
                    ("maximum_observed_m", PyJson::Float(observed)),
                    ("witness", witnessed.unwrap_or(PyJson::Null)),
                    ("complete", PyJson::Bool(false)),
                    ("prepass_patches", PyJson::Int(originals.len() as i64)),
                    ("prepass_seconds", PyJson::Float(prepass_seconds)),
                ]));
            } else if patch.radius <= eps {
                return Ok(PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".into())),
                    (
                        "reason",
                        PyJson::Str("residual is on the tolerance/roundoff boundary".into()),
                    ),
                    ("cells", PyJson::Int(cells as i64)),
                    ("queries", PyJson::Int(queries as i64)),
                    ("certified_patches", PyJson::Int(certified as i64)),
                    ("maximum_observed_m", PyJson::Float(observed)),
                    ("witness", witnessed.unwrap_or(PyJson::Null)),
                    ("complete", PyJson::Bool(false)),
                    ("prepass_patches", PyJson::Int(originals.len() as i64)),
                    ("prepass_seconds", PyJson::Float(prepass_seconds)),
                ]));
            } else {
                let [p1, p2] = split_patch(&patch);
                pending.push(p1);
                pending.push(p2);
            }
            if values.len() > 32_768 {
                values.clear();
            }
        }
    }

    Ok(PyJson::obj_ord([
        ("status", PyJson::Str("pass".into())),
        ("cells", PyJson::Int(cells as i64)),
        ("queries", PyJson::Int(queries as i64)),
        ("certified_patches", PyJson::Int(certified as i64)),
        (
            "maximum_observed_m",
            if witnessed.is_some() {
                PyJson::Float(observed)
            } else {
                PyJson::Null
            },
        ),
        (
            "certified_upper_m",
            if witnessed.is_some() {
                PyJson::Float(upper_max)
            } else {
                PyJson::Null
            },
        ),
        ("witness", witnessed.unwrap_or(PyJson::Null)),
        ("complete", PyJson::Bool(true)),
        ("prepass_patches", PyJson::Int(originals.len() as i64)),
        ("prepass_seconds", PyJson::Float(prepass_seconds)),
    ]))
}

pub fn art_certificate(
    domain: &Surface,
    target: &dyn ConvexTarget,
    tolerance: f64,
    max_cells: usize,
) -> Result<PyJson> {
    let patches: Vec<Patch> = domain
        .triangles
        .iter()
        .enumerate()
        .map(|(i, &tri)| {
            triangle_patch(
                tri,
                vec![PyJson::Str("art_triangle".into()), PyJson::Int(i as i64)],
            )
        })
        .collect();
    let mut cert = certify_surface(
        &patches,
        |p| {
            let (d, _, tri) = target.closest_tri(p);
            Ok((
                triangle_distance_upper(p, &tri),
                d,
                vec![("art_distance_m".into(), PyJson::Float(d))],
            ))
        },
        1.0,
        tolerance,
        max_cells,
        Some(target),
        Some(|p| {
            let (d, _, _) = target.closest_tri(p);
            Ok((d, vec![("art_distance_m".into(), PyJson::Float(d))]))
        }),
    )?;
    cert.set(
        "method",
        PyJson::Str("continuous_directed_hausdorff".into()),
    );
    Ok(cert)
}
