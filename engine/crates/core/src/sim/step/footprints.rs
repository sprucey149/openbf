//! The separation pass's quick answer to "who can this unit touch": an XL
//! round has over 100,000 pairs a tick and only a handful overlap.

use glam::Vec3;

/// Pairs tested together, wide enough for the compiler to use vectors.
const BLOCK: usize = 8;

/// The pushable units' positions and radii by coordinate, kept in step with
/// the pass's own list.
#[derive(Clone, Default)]
pub(in crate::sim) struct Footprints {
    x: Vec<f32>,
    z: Vec<f32>,
    r: Vec<f32>,
}

impl Footprints {
    /// Takes the units of `near`, in the storage the last tick left.
    pub(super) fn refill(&mut self, near: &[(usize, Vec3, f32, bool)]) {
        self.x.clear();
        self.x.extend(near.iter().map(|n| n.1.x));
        self.z.clear();
        self.z.extend(near.iter().map(|n| n.1.z));
        self.r.clear();
        self.r.extend(near.iter().map(|n| n.2));
    }

    pub(super) fn set(&mut self, slot: usize, pos: Vec3) {
        self.x[slot] = pos.x;
        self.z[slot] = pos.z;
    }

    /// The first unit after `after` that may overlap `a`, both where they
    /// stand now. A unit left out is at least the two radii away along one
    /// axis, so the pass's own distance test would drop it too.
    pub(super) fn next_near(&self, a: usize, after: usize) -> Option<usize> {
        let (ax, az, ar) = (self.x[a], self.z[a], self.r[a]);
        let clear = |x: f32, z: f32, r: f32| {
            let reach = ar + r;
            let (dx, dz) = ((x - ax).abs(), (z - az).abs());
            // The sum's test keeps a position that is not a number, which
            // the pass's distance test keeps too.
            ((dx >= reach) | (dz >= reach)) & (dx + dz >= 0.0)
        };
        let from = after + 1;
        let (x, z, r) = (&self.x[from..], &self.z[from..], &self.r[from..]);
        let blocks = (x.as_chunks::<BLOCK>().0.iter())
            .zip(z.as_chunks::<BLOCK>().0)
            .zip(r.as_chunks::<BLOCK>().0);
        let skipped = blocks
            .take_while(|((x, z), r)| (0..BLOCK).fold(true, |all, k| all & clear(x[k], z[k], r[k])))
            .count()
            * BLOCK;
        (skipped..x.len())
            .find(|&k| !clear(x[k], z[k], r[k]))
            .map(|k| from + k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pair the distance test keeps is offered, in order, for crowds
    /// of any size and units that move between two questions.
    #[test]
    fn no_overlapping_pair_is_left_out() {
        let mut seed = 7u32;
        let mut prints = Footprints::default();
        let mut unit = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        for n in [0, 1, 2, 8, 9, 17, 60] {
            let mut near: Vec<(usize, Vec3, f32, bool)> = (0..n)
                .map(|i| {
                    let pos = Vec3::new(unit() * 6.0, unit(), unit() * 6.0);
                    (i, pos, 0.3 + unit() * 0.4, false)
                })
                .collect();
            if n > 9 {
                near[9].1.x = f32::NAN;
            }
            prints.refill(&near);
            for a in 0..n {
                let overlaps = |near: &[(usize, Vec3, f32, bool)], b: usize| {
                    let d = near[b].1 - near[a].1;
                    let apart = Vec3::new(d.x, 0.0, d.z).length() >= near[a].2 + near[b].2;
                    !apart
                };
                let mut b = a;
                loop {
                    let next = prints.next_near(a, b);
                    let end = next.unwrap_or(n);
                    assert!((b + 1..end).all(|k| !overlaps(&near, k)));
                    let Some(next) = next else { break };
                    b = next;
                    let to = near[a].1 + Vec3::new(unit() - 0.5, 0.0, unit() - 0.5);
                    near[a].1 = to;
                    prints.set(a, to);
                }
            }
        }
    }
}
