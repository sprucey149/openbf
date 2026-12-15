//! Outward f32 intervals for Body::isometry_of and composed body frames
//! (port of scripts/render_query_frame.py).

use crate::alignment::pynum::py_sum;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::collections::HashMap;

pub type Iv = (f64, f64);

pub fn f32_checked(value: f64) -> Result<f64> {
    let r = (value as f32) as f64;
    if !r.is_finite() {
        bail!("nonfinite f32 query frame");
    }
    Ok(r)
}

pub fn adjacent(value: f64, direction: f64) -> Result<f64> {
    let v = f32_checked(value)?;
    if v == 0.0 {
        let sub = f64::from_bits(((-149_i64 + 1023) as u64) << 52);
        return Ok(sub.copysign(direction));
    }
    let mut bits = (v as f32).to_bits();
    if (v > 0.0) == (direction > 0.0) {
        bits = bits.wrapping_add(1);
    } else {
        bits = bits.wrapping_sub(1);
    }
    let result = f32::from_bits(bits) as f64;
    if !result.is_finite() {
        bail!("query frame interval overflow");
    }
    Ok(result)
}

pub fn outward(lo: f64, hi: f64) -> Result<Iv> {
    Ok((
        adjacent(f32_checked(lo)?, -1.0)?,
        adjacent(f32_checked(hi)?, 1.0)?,
    ))
}

pub fn iv(value: f64) -> Result<Iv> {
    let v = f32_checked(value)?;
    Ok((v, v))
}

pub fn iv_add(a: Iv, b: Iv) -> Result<Iv> {
    outward(a.0 + b.0, a.1 + b.1)
}

pub fn iv_neg(a: Iv) -> Iv {
    (-a.1, -a.0)
}

pub fn iv_sub(a: Iv, b: Iv) -> Result<Iv> {
    iv_add(a, iv_neg(b))
}

pub fn iv_mul(a: Iv, b: Iv) -> Result<Iv> {
    let vals = [a.0 * b.0, a.0 * b.1, a.1 * b.0, a.1 * b.1];
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    outward(lo, hi)
}

pub fn iv_div(a: Iv, b: Iv) -> Result<Iv> {
    if b.0 <= 0.0 && 0.0 <= b.1 {
        bail!("query frame interval division through zero");
    }
    let vals = [a.0 / b.0, a.0 / b.1, a.1 / b.0, a.1 / b.1];
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    outward(lo, hi)
}

pub fn iv_sqrt(a: Iv) -> Result<Iv> {
    if a.0 < 0.0 {
        bail!("negative query frame squared length");
    }
    outward(a.0.sqrt(), a.1.sqrt())
}

pub fn iv_union(values: &[Iv]) -> Iv {
    let lo = values.iter().map(|v| v.0).fold(f64::INFINITY, f64::min);
    let hi = values.iter().map(|v| v.1).fold(f64::NEG_INFINITY, f64::max);
    (lo, hi)
}

pub fn sum_all(values: &[Iv]) -> Result<Iv> {
    fn part(mask: usize, values: &[Iv], memo: &mut HashMap<usize, Iv>) -> Result<Iv> {
        if let Some(&v) = memo.get(&mask) {
            return Ok(v);
        }
        if mask.count_ones() == 1 {
            let idx = mask.trailing_zeros() as usize;
            return Ok(values[idx]);
        }
        let first = 1usize << mask.trailing_zeros();
        let mut choices = Vec::new();
        let mut subset = (mask - 1) & mask;
        while subset != 0 {
            if (subset & first) != 0 && subset != mask {
                let a = part(subset, values, memo)?;
                let b = part(mask ^ subset, values, memo)?;
                choices.push(iv_add(a, b)?);
            }
            subset = (subset - 1) & mask;
        }
        let res = iv_union(&choices);
        memo.insert(mask, res);
        Ok(res)
    }
    let mut memo = HashMap::new();
    part((1usize << values.len()) - 1, values, &mut memo)
}

pub fn square(value: Iv) -> Result<Iv> {
    let (lo, hi) = value;
    let lower = if lo <= 0.0 && 0.0 <= hi {
        0.0
    } else {
        (lo * lo).min(hi * hi)
    };
    let result = outward(lower, (lo * lo).max(hi * hi))?;
    Ok((result.0.max(0.0), result.1))
}

pub fn normalize(vector: &[Iv]) -> Result<Vec<Iv>> {
    let sq: Vec<Iv> = vector
        .iter()
        .map(|&v| square(v))
        .collect::<Result<Vec<_>>>()?;
    let length = iv_sqrt(sum_all(&sq)?)?;
    let inverse = iv_div(iv(1.0)?, length)?;
    vector.iter().map(|&v| iv_mul(v, inverse)).collect()
}

fn quaternion(columns: &[[Iv; 3]; 3]) -> Result<Vec<[Iv; 4]>> {
    let x = normalize(&columns[0])?;
    let y = normalize(&columns[1])?;
    let z = normalize(&columns[2])?;
    let (m00, m01, m02) = (x[0], x[1], x[2]);
    let (m10, m11, m12) = (y[0], y[1], y[2]);
    let (m20, m21, m22) = (z[0], z[1], z[2]);
    let one = iv(1.0)?;
    let half = iv(0.5)?;
    let mut results = Vec::new();
    if m22.0 <= 0.0 {
        let dif = iv_sub(m11, m00)?;
        let base = iv_sub(one, m22)?;
        if dif.0 <= 0.0 {
            let four = iv_sub(base, dif)?;
            let scale = iv_div(half, iv_sqrt(four)?)?;
            results.push([
                iv_mul(four, scale)?,
                iv_mul(iv_add(m01, m10)?, scale)?,
                iv_mul(iv_add(m02, m20)?, scale)?,
                iv_mul(iv_sub(m12, m21)?, scale)?,
            ]);
        }
        if dif.1 > 0.0 {
            let four = iv_add(base, dif)?;
            let scale = iv_div(half, iv_sqrt(four)?)?;
            results.push([
                iv_mul(iv_add(m01, m10)?, scale)?,
                iv_mul(four, scale)?,
                iv_mul(iv_add(m12, m21)?, scale)?,
                iv_mul(iv_sub(m20, m02)?, scale)?,
            ]);
        }
    }
    if m22.1 > 0.0 {
        let total = iv_add(m11, m00)?;
        let base = iv_add(one, m22)?;
        if total.0 <= 0.0 {
            let four = iv_sub(base, total)?;
            let scale = iv_div(half, iv_sqrt(four)?)?;
            results.push([
                iv_mul(iv_add(m02, m20)?, scale)?,
                iv_mul(iv_add(m12, m21)?, scale)?,
                iv_mul(four, scale)?,
                iv_mul(iv_sub(m01, m10)?, scale)?,
            ]);
        }
        if total.1 > 0.0 {
            let four = iv_add(base, total)?;
            let scale = iv_div(half, iv_sqrt(four)?)?;
            results.push([
                iv_mul(iv_sub(m12, m21)?, scale)?,
                iv_mul(iv_sub(m20, m02)?, scale)?,
                iv_mul(iv_sub(m01, m10)?, scale)?,
                iv_mul(four, scale)?,
            ]);
        }
    }
    let mut out = Vec::with_capacity(results.len());
    for q in results {
        let q1 = normalize(&q)?;
        let q2 = normalize(&q1)?;
        out.push([q2[0], q2[1], q2[2], q2[3]]);
    }
    Ok(out)
}

fn rotation_from_quat(q: &[Iv; 4]) -> Result<[[Iv; 3]; 3]> {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let one = iv(1.0)?;
    let two = iv(2.0)?;
    let xx = iv_mul(x, x)?;
    let yy = iv_mul(y, y)?;
    let zz = iv_mul(z, z)?;
    let xy = iv_mul(x, y)?;
    let xz = iv_mul(x, z)?;
    let yz = iv_mul(y, z)?;
    let xw = iv_mul(x, w)?;
    let yw = iv_mul(y, w)?;
    let zw = iv_mul(z, w)?;
    Ok([
        [
            iv_sub(one, iv_mul(two, iv_add(yy, zz)?)?)?,
            iv_mul(two, iv_add(xy, zw)?)?,
            iv_mul(two, iv_sub(xz, yw)?)?,
        ],
        [
            iv_mul(two, iv_sub(xy, zw)?)?,
            iv_sub(one, iv_mul(two, iv_add(xx, zz)?)?)?,
            iv_mul(two, iv_add(yz, xw)?)?,
        ],
        [
            iv_mul(two, iv_add(xz, yw)?)?,
            iv_mul(two, iv_sub(yz, xw)?)?,
            iv_sub(one, iv_mul(two, iv_add(xx, yy)?)?)?,
        ],
    ])
}

fn real_out(lo: f64, hi: f64) -> Iv {
    (lo.next_down(), hi.next_up())
}

fn real_add(a: Iv, b: Iv) -> Iv {
    real_out(a.0 + b.0, a.1 + b.1)
}

fn real_sub(a: Iv, b: Iv) -> Iv {
    real_add(a, iv_neg(b))
}

fn real_mul(a: Iv, b: Iv) -> Iv {
    let vals = [a.0 * b.0, a.0 * b.1, a.1 * b.0, a.1 * b.1];
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    real_out(lo, hi)
}

fn real_div(a: Iv, b: Iv) -> Result<Iv> {
    if b.0 <= 0.0 && 0.0 <= b.1 {
        bail!("ill-conditioned inverse query interval");
    }
    let vals = [a.0 / b.0, a.0 / b.1, a.1 / b.0, a.1 / b.1];
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Ok(real_out(lo, hi))
}

fn det3(matrix: &[[Iv; 3]; 3], rounded: bool) -> Result<Iv> {
    let mut variants = Vec::new();
    for transpose in [false, true] {
        let mut rows = *matrix;
        if transpose {
            for r in 0..3 {
                for c in 0..3 {
                    rows[r][c] = matrix[c][r];
                }
            }
        }
        for row in 0..3 {
            let other: Vec<usize> = (0..3).filter(|&i| i != row).collect();
            let mut terms = Vec::with_capacity(3);
            for col in 0..3 {
                let cols: Vec<usize> = (0..3).filter(|&i| i != col).collect();
                let minor = if rounded {
                    iv_sub(
                        iv_mul(rows[other[0]][cols[0]], rows[other[1]][cols[1]])?,
                        iv_mul(rows[other[0]][cols[1]], rows[other[1]][cols[0]])?,
                    )?
                } else {
                    real_sub(
                        real_mul(rows[other[0]][cols[0]], rows[other[1]][cols[1]]),
                        real_mul(rows[other[0]][cols[1]], rows[other[1]][cols[0]]),
                    )
                };
                let val = if rounded {
                    iv_mul(rows[row][col], minor)?
                } else {
                    real_mul(rows[row][col], minor)
                };
                terms.push(if (row + col) % 2 == 1 {
                    iv_neg(val)
                } else {
                    val
                });
            }
            if rounded {
                variants.push(sum_all(&terms)?);
            } else {
                variants.push(real_add(real_add(terms[0], terms[1]), terms[2]));
            }
        }
    }
    Ok(iv_union(&variants))
}

type RayFrameOut = ([[Iv; 3]; 3], [Iv; 3], [[Iv; 4]; 4]);

fn ray_frame(columns: &[[Iv; 3]; 3], offset: &[Iv; 3]) -> Result<RayFrameOut> {
    let mut matrix = [[(0.0, 0.0); 4]; 4];
    for r in 0..3 {
        for c in 0..3 {
            matrix[r][c] = columns[c][r];
        }
        matrix[r][3] = offset[r];
    }
    matrix[3] = [iv(0.0)?, iv(0.0)?, iv(0.0)?, iv(1.0)?];

    let mut cofactors = [[(0.0, 0.0); 4]; 4];
    for (row, cof_row) in cofactors.iter_mut().enumerate() {
        for (col, cof_cell) in cof_row.iter_mut().enumerate() {
            let mut minor = [[(0.0, 0.0); 3]; 3];
            let mut mr = 0;
            for (r, mat_row) in matrix.iter().enumerate() {
                if r == row {
                    continue;
                }
                let mut mc = 0;
                for (c, &cell) in mat_row.iter().enumerate() {
                    if c == col {
                        continue;
                    }
                    minor[mr][mc] = cell;
                    mc += 1;
                }
                mr += 1;
            }
            let val = det3(&minor, true)?;
            *cof_cell = if (row + col) % 2 == 1 {
                iv_neg(val)
            } else {
                val
            };
        }
    }
    let mut dets = Vec::with_capacity(4);
    for col in 0..4 {
        let mut terms = Vec::with_capacity(4);
        for r in 0..4 {
            terms.push(iv_mul(matrix[r][col], cofactors[r][col])?);
        }
        dets.push(sum_all(&terms)?);
    }
    let determinant = iv_union(&dets);
    let reciprocal = iv_div(iv(1.0)?, determinant)?;
    let mut stored = [[(0.0, 0.0); 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            stored[r][c] = iv_mul(cofactors[c][r], reciprocal)?;
        }
    }
    let mut linear = [[(0.0, 0.0); 3]; 3];
    let mut trans = [(0.0, 0.0); 3];
    for r in 0..3 {
        for c in 0..3 {
            linear[r][c] = stored[r][c];
        }
        trans[r] = stored[r][3];
    }
    let det_lin = det3(&linear, false)?;
    let mut inv = [[(0.0, 0.0); 3]; 3];
    for (row, inv_row) in inv.iter_mut().enumerate() {
        for (col, inv_cell) in inv_row.iter_mut().enumerate() {
            let rows: Vec<usize> = (0..3).filter(|&i| i != col).collect();
            let cols: Vec<usize> = (0..3).filter(|&i| i != row).collect();
            let mut v = real_sub(
                real_mul(linear[rows[0]][cols[0]], linear[rows[1]][cols[1]]),
                real_mul(linear[rows[0]][cols[1]], linear[rows[1]][cols[0]]),
            );
            if (row + col) % 2 == 1 {
                v = iv_neg(v);
            }
            *inv_cell = real_div(v, det_lin)?;
        }
    }
    let mut centre = [(0.0, 0.0); 3];
    for r in 0..3 {
        let s = real_add(
            real_add(real_mul(inv[r][0], trans[0]), real_mul(inv[r][1], trans[1])),
            real_mul(inv[r][2], trans[2]),
        );
        centre[r] = iv_neg(s);
    }
    let mut inv_cols = [[(0.0, 0.0); 3]; 3];
    for c in 0..3 {
        for r in 0..3 {
            inv_cols[c][r] = inv[r][c];
        }
    }
    Ok((inv_cols, centre, stored))
}

#[derive(Debug, Clone)]
pub struct Transform3 {
    pub rotation: [[f64; 3]; 3],
    pub translation: [f64; 3],
}

impl Transform3 {
    pub fn from_json(val: &PyJson) -> Result<Self> {
        let rot_arr = val
            .get("rotation")
            .and_then(|v| v.as_arr())
            .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
        let tr_arr = val
            .get("translation")
            .and_then(|v| v.as_arr())
            .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
        if rot_arr.len() != 3 || tr_arr.len() != 3 {
            bail!("invalid collision/placement transform");
        }
        let mut rotation = [[0.0; 3]; 3];
        for (c, col_j) in rot_arr.iter().enumerate() {
            let col = col_j
                .as_arr()
                .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
            if col.len() != 3 {
                bail!("invalid collision/placement transform");
            }
            for (r, v) in col.iter().enumerate() {
                rotation[c][r] = v
                    .as_f64()
                    .ok_or_else(|| anyhow::anyhow!("nonfinite collision/placement transform"))?;
            }
        }
        let mut translation = [0.0; 3];
        for (i, v) in tr_arr.iter().enumerate() {
            translation[i] = v
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("nonfinite collision/placement transform"))?;
        }
        Ok(Self {
            rotation,
            translation,
        })
    }
}

#[derive(Debug, Clone)]
pub struct QueryFrameResult {
    pub rotation: [[f64; 3]; 3],
    pub translation: [f64; 3],
    pub rotation_error_per_unit: f64,
    pub translation_error_m: f64,
    pub quaternion_norm_upper: f64,
    pub gram_deviation_upper: f64,
    pub stored_inverse_intervals: [[Iv; 4]; 4],
}

impl QueryFrameResult {
    pub fn to_json(&self) -> PyJson {
        let rot = PyJson::Arr(
            self.rotation
                .iter()
                .map(|c| PyJson::Arr(c.iter().copied().map(PyJson::Float).collect()))
                .collect(),
        );
        let tr = PyJson::Arr(
            self.translation
                .iter()
                .copied()
                .map(PyJson::Float)
                .collect(),
        );
        let inv = PyJson::Arr(
            self.stored_inverse_intervals
                .iter()
                .map(|row| {
                    PyJson::Arr(
                        row.iter()
                            .map(|&(a, b)| PyJson::Arr(vec![PyJson::Float(a), PyJson::Float(b)]))
                            .collect(),
                    )
                })
                .collect(),
        );
        PyJson::obj_ord([
            ("rotation", rot),
            ("translation", tr),
            (
                "rotation_error_per_unit",
                PyJson::Float(self.rotation_error_per_unit),
            ),
            (
                "translation_error_m",
                PyJson::Float(self.translation_error_m),
            ),
            (
                "quaternion_norm_upper",
                PyJson::Float(self.quaternion_norm_upper),
            ),
            (
                "gram_deviation_upper",
                PyJson::Float(self.gram_deviation_upper),
            ),
            ("stored_inverse_intervals", inv),
            ("ray_frame_included", PyJson::Bool(true)),
            (
                "method",
                PyJson::Str("outward_f32_all_query_frame_intervals_v2".into()),
            ),
        ])
    }
}

pub fn query_frame(
    instance: &Transform3,
    primitive: Option<&Transform3>,
) -> Result<QueryFrameResult> {
    let mut a = [[0.0; 3]; 3];
    for c in 0..3 {
        for r in 0..3 {
            a[c][r] = f32_checked(instance.rotation[c][r])?;
        }
    }
    let at = [
        f32_checked(instance.translation[0])?,
        f32_checked(instance.translation[1])?,
        f32_checked(instance.translation[2])?,
    ];
    let (nominal, translation, columns, mut offset) = if let Some(prim) = primitive {
        let mut b = [[0.0; 3]; 3];
        for c in 0..3 {
            for r in 0..3 {
                b[c][r] = f32_checked(prim.rotation[c][r])?;
            }
        }
        let bt = [
            f32_checked(prim.translation[0])?,
            f32_checked(prim.translation[1])?,
            f32_checked(prim.translation[2])?,
        ];
        let mut nom = [[0.0; 3]; 3];
        let mut tr = [0.0; 3];
        let mut cols = [[(0.0, 0.0); 3]; 3];
        let mut off = [(0.0, 0.0); 3];
        for c in 0..3 {
            for r in 0..3 {
                nom[c][r] = py_sum((0..3).map(|k| a[k][r] * b[c][k]));
                let terms = [
                    iv_mul(iv(a[0][r])?, iv(b[c][0])?)?,
                    iv_mul(iv(a[1][r])?, iv(b[c][1])?)?,
                    iv_mul(iv(a[2][r])?, iv(b[c][2])?)?,
                ];
                cols[c][r] = sum_all(&terms)?;
            }
        }
        for r in 0..3 {
            tr[r] = py_sum((0..3).map(|k| a[k][r] * bt[k])) + at[r];
            let terms = [
                iv_mul(iv(a[0][r])?, iv(bt[0])?)?,
                iv_mul(iv(a[1][r])?, iv(bt[1])?)?,
                iv_mul(iv(a[2][r])?, iv(bt[2])?)?,
                iv(at[r])?,
            ];
            off[r] = sum_all(&terms)?;
        }
        (nom, tr, cols, off)
    } else {
        let mut cols = [[(0.0, 0.0); 3]; 3];
        for c in 0..3 {
            for r in 0..3 {
                cols[c][r] = iv(a[c][r])?;
            }
        }
        let off = [iv(at[0])?, iv(at[1])?, iv(at[2])?];
        (a, at, cols, off)
    };

    let mut deviation = 0.0_f64;
    for i in 0..3 {
        let row_sum = py_sum((0..3).map(|j| {
            let g = py_sum((0..3).map(|k| nominal[i][k] * nominal[j][k]));
            (g - if i == j { 1.0 } else { 0.0 }).abs()
        }));
        deviation = deviation.max(row_sum);
    }
    deviation = (deviation + 1e-12).next_up();
    if deviation >= 0.01 {
        bail!("unsupported non-rigid or ill-conditioned collision query frame");
    }

    let quaternions = quaternion(&columns)?;
    let mut norm_upper = 0.0_f64;
    for q in &quaternions {
        let mut sq = (0.0, 0.0);
        for &(lo, hi) in q {
            let mag = lo.abs().max(hi.abs());
            sq = real_add(sq, real_mul((mag, mag), (mag, mag)));
        }
        norm_upper = norm_upper.max(sq.1.sqrt().next_up());
    }
    if norm_upper > 1.001 {
        bail!("quaternion coefficient norm exceeds the proved roundoff domain");
    }

    let mut frames = Vec::with_capacity(2 + quaternions.len());
    let (ray_cols, ray_off, stored_inv) = ray_frame(&columns, &offset)?;
    frames.push(columns);
    frames.push(ray_cols);
    for q in &quaternions {
        frames.push(rotation_from_quat(q)?);
    }
    for i in 0..3 {
        offset[i] = iv_union(&[offset[i], ray_off[i]]);
    }

    let mut sq = (0.0, 0.0);
    for c in 0..3 {
        for r in 0..3 {
            let mut m = 0.0_f64;
            for f in &frames {
                m = m
                    .max((f[c][r].0 - nominal[c][r]).abs())
                    .max((f[c][r].1 - nominal[c][r]).abs());
            }
            let max_up = m.next_up();
            sq = real_add(sq, real_mul((max_up, max_up), (max_up, max_up)));
        }
    }
    let error = sq.1.sqrt().next_up() + 64.0 * 2.0_f64.powi(-23);

    let mut sq_off = (0.0, 0.0);
    for i in 0..3 {
        let m = (offset[i].0 - translation[i])
            .abs()
            .max((offset[i].1 - translation[i]).abs())
            .next_up();
        sq_off = real_add(sq_off, real_mul((m, m), (m, m)));
    }
    let offset_error = sq_off.1.sqrt().next_up();

    Ok(QueryFrameResult {
        rotation: nominal,
        translation,
        rotation_error_per_unit: error.next_up(),
        translation_error_m: offset_error.next_up(),
        quaternion_norm_upper: norm_upper,
        gram_deviation_upper: deviation,
        stored_inverse_intervals: stored_inv,
    })
}
