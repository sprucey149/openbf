//! The map boundary's point test (`analysis/re-boundary.md` 2 [O]): the shapes
//! a map's `bnd_` chunk names, BF1 `FUN_002956d8`, BF2 `FUN_0034c550`. Every alive
//! unit, on foot or seated, counts down outside it (`Sim::tick_boundary`, card BNDY),
//! and so does a flown remote droid on its own timer (issue #59, `Sim::tick_droids`);
//! the HUD and the commander warn while either counts down (`Sim::is_leaving`).

use crate::soldier::GroundRules;

/// One edge: a point on it and the normal its outside lies along.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edge {
    x: f32,
    z: f32,
    nx: f32,
    nz: f32,
}

/// The shapes of one map. Empty on a map with none: then nothing is outside.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Boundary {
    shapes: Vec<Vec<Edge>>,
}

impl Boundary {
    /// Add a shape from its path's (x, z) nodes, closed last to first.
    pub fn add_shape(&mut self, nodes: &[[f32; 2]]) {
        let n = nodes.len();
        let edges = (0..n).map(|i| {
            let (a, b) = (nodes[(i + n - 1) % n], nodes[i]);
            Edge {
                x: a[0],
                z: a[1],
                nx: a[1] - b[1],
                nz: b[0] - a[0],
            }
        });
        self.shapes.push(edges.collect());
    }

    /// Outside every shape, height aside. A shape is an intersection of half
    /// planes even where its path is not convex, as on the PS2.
    pub fn outside(&self, x: f32, z: f32) -> bool {
        let inside = |s: &Vec<Edge>| s.iter().all(|e| (x - e.x) * e.nx + (z - e.z) * e.nz <= 0.0);
        !self.shapes.is_empty() && !self.shapes.iter().any(inside)
    }

    /// OURS (card BNDY2, the AI's way back in; the PS2's AI does not steer by
    /// the boundary, `re-boundary.md` A2): the node mean of the shape whose
    /// node mean is nearest (x, z), `None` with no shapes. Every disc shape
    /// is convex but three BF1 ones, so the mean is inside its own shape.
    /// replace: with the guard in ai/flyer_drive/edge.rs (the original AI on
    /// bf2_spa9's outside routes, from a PCSX2 trial).
    pub fn nearest_centre(&self, x: f32, z: f32) -> Option<[f32; 2]> {
        let centre = |s: &Vec<Edge>| {
            let n = s.len().max(1) as f32;
            let (sx, sz) = s.iter().fold((0.0, 0.0), |(a, b), e| (a + e.x, b + e.z));
            [sx / n, sz / n]
        };
        let d2 = |c: [f32; 2]| (c[0] - x) * (c[0] - x) + (c[1] - z) * (c[1] - z);
        self.shapes
            .iter()
            .map(centre)
            .min_by(|a, b| d2(*a).total_cmp(&d2(*b)))
    }

    /// Does the map have a boundary at all?
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }
}

/// The seconds a unit or a flown droid lives outside: BF1 10, BF2 6.5 (`re-boundary.md`
/// T1, T2, measured M2).
pub fn leaving_time(rules: GroundRules) -> f32 {
    match rules {
        GroundRules::Bf1 => 10.0,
        GroundRules::Bf2 => 6.5,
    }
}

/// The seconds a countdown starts from while the unit steers a guided rocket
/// whose class sets the short flag: BF2 2.1667 s, the word 0x400aaaab
/// (`re-boundary.md` T2, `FUN_00350660`). BF1's update has no such case (T1,
/// `FUN_00297e60`): `None`.
pub fn rocket_leaving_time(rules: GroundRules) -> Option<f32> {
    match rules {
        GroundRules::Bf1 => None,
        GroundRules::Bf2 => Some(2.166_666_7),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rocket_time_is_the_ps2_word() {
        assert_eq!(
            rocket_leaving_time(GroundRules::Bf2).map(f32::to_bits),
            Some(0x400a_aaab)
        );
        assert_eq!(rocket_leaving_time(GroundRules::Bf1), None);
    }

    /// Clockwise in (x right, z up), as every disc shape is.
    const SQUARE: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]];

    #[test]
    fn no_shape_means_never_outside() {
        assert!(!Boundary::default().outside(1e6, -1e6));
    }

    #[test]
    fn a_point_is_inside_when_any_shape_holds_it() {
        let mut b = Boundary::default();
        b.add_shape(&SQUARE);
        assert!(!b.outside(5.0, 5.0));
        assert!(!b.outside(10.0, 10.0), "the edge is inside");
        assert!(b.outside(15.0, 5.0));
        b.add_shape(&SQUARE.map(|[x, z]| [x + 10.0, z]));
        assert!(!b.outside(15.0, 5.0));
        assert!(b.outside(25.0, 5.0));
    }

    #[test]
    fn the_nearest_centre_is_the_nearest_shapes_node_mean() {
        let mut b = Boundary::default();
        assert_eq!(b.nearest_centre(0.0, 0.0), None);
        b.add_shape(&SQUARE);
        b.add_shape(&SQUARE.map(|[x, z]| [x + 100.0, z]));
        assert_eq!(b.nearest_centre(-50.0, 5.0), Some([5.0, 5.0]));
        assert_eq!(b.nearest_centre(160.0, 5.0), Some([105.0, 5.0]));
        assert!(!b.outside(5.0, 5.0));
    }

    /// The PS2 admits less than a non-convex drawing: 6 points of BF1 KAM1 and
    /// HOT1 inside the path read outside on it (`re-boundary.md` M1).
    #[test]
    fn a_non_convex_shape_admits_only_its_half_planes() {
        let mut b = Boundary::default();
        b.add_shape(&[
            [0.0, 0.0],
            [0.0, 10.0],
            [5.0, 5.0],
            [10.0, 10.0],
            [10.0, 0.0],
        ]);
        assert!(!b.outside(5.0, 2.0));
        assert!(b.outside(1.0, 7.0), "inside the drawn path, past its dent");
    }
}
