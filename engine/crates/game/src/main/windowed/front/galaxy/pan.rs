//! `[ours]` Mouse edge pan on the galaxy map: the pointer resting in a thin
//! band at a window edge slides the map camera that way. The PS2 has no
//! pointer; this only helps mouse players. replace: a PC port's edge scroll
//! if one is ever traced.

use core::fmath::FloatExt;
use glam::Vec3;

use super::GalaxyView;

/// `[ours]` The edge band, as a share of the window's shorter side.
/// measure: a playtest's feel.
const EDGE_BAND_FRAC: f32 = 0.025;
/// `[ours]` Pan speed in world units a second per world unit of camera
/// distance, so Zoom 0 pans faster than Zoom 1. measure: a playtest's feel.
const PAN_RATE: f32 = 0.8;
/// `[ours]` How far the pan may slide the camera off its target on each map
/// axis, in world units. measure: the stock galaxy's extent.
const PAN_LIMIT: f32 = 300.0;

/// The pan direction for a pointer at `point` in a `size` window: -1, 0 or
/// 1 on each axis (x right, y down), nonzero inside the edge band.
pub(super) fn edge_dir(point: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    let band = (size[0].fmin(size[1]) * EDGE_BAND_FRAC).fmax(4.0);
    let axis = |p: f32, len: f32| {
        if !(0.0..=len).contains(&p) {
            0.0
        } else if p < band {
            -1.0
        } else if p > len - band {
            1.0
        } else {
            0.0
        }
    };
    [axis(point[0], size[0]), axis(point[1], size[1])]
}

/// The world step for `dir` over `dt` seconds with the camera `dist` from
/// its target. The map lies in x / z: screen right is +x, screen down +z.
pub(super) fn pan_step(dir: [f32; 2], dist: f32, dt: f32) -> Vec3 {
    let v = Vec3::new(dir[0], 0.0, dir[1]);
    if v == Vec3::ZERO || dt <= 0.0 {
        return Vec3::ZERO;
    }
    v.normalize() * PAN_RATE * dist * dt
}

/// `pan` plus `step`, kept inside the limit on each map axis.
pub(super) fn add_pan(pan: Vec3, step: Vec3) -> Vec3 {
    let c = |v: f32| v.fmax(-PAN_LIMIT).fmin(PAN_LIMIT);
    Vec3::new(c(pan.x + step.x), 0.0, c(pan.z + step.z))
}

impl GalaxyView {
    /// Slide the map camera for a pointer resting at a window edge (the
    /// window's pixels, `None` when it is outside or the window is not
    /// focused). Call it on the galaxy overview only.
    pub(in super::super) fn edge_pan(&mut self, pointer: Option<[f32; 2]>, dt: f32) {
        let Some(point) = pointer else {
            return;
        };
        let dir = edge_dir(point, self.viewport);
        let dist = self.camera.position.distance(self.pan_pivot());
        self.pan = add_pan(self.pan, pan_step(dir, dist, dt));
    }

    /// The point the map camera looks at, roughly: where its ray meets the
    /// map plane, else the overview's target.
    fn pan_pivot(&self) -> Vec3 {
        let (sy, cy) = self.camera.yaw.sin_cos();
        let (sp, cp) = self.camera.pitch.sin_cos();
        let fwd = Vec3::new(-sy * cp, sp, -cy * cp);
        if fwd.y < -1.0e-3 {
            self.camera.position + fwd * (-self.camera.position.y / fwd.y)
        } else {
            self.camera.position + fwd * 200.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_edge_band_pans() {
        let size = [1280.0, 720.0];
        assert_eq!(edge_dir([640.0, 360.0], size), [0.0, 0.0]);
        assert_eq!(edge_dir([2.0, 360.0], size), [-1.0, 0.0]);
        assert_eq!(edge_dir([1278.0, 360.0], size), [1.0, 0.0]);
        assert_eq!(edge_dir([640.0, 1.0], size), [0.0, -1.0]);
        assert_eq!(edge_dir([1279.0, 719.0], size), [1.0, 1.0]);
        // 30 px in is past the band; outside the window is no pan.
        assert_eq!(edge_dir([30.0, 360.0], size), [0.0, 0.0]);
        assert_eq!(edge_dir([-5.0, 360.0], size), [0.0, 0.0]);
    }

    #[test]
    fn the_pan_follows_the_screen_and_scales_with_distance() {
        let near = pan_step([1.0, 0.0], 180.0, 0.1);
        assert!(near.x > 0.0 && near.y == 0.0 && near.z == 0.0);
        // Screen up is away from the viewer (-z).
        assert!(pan_step([0.0, -1.0], 180.0, 0.1).z < 0.0);
        let far = pan_step([1.0, 0.0], 520.0, 0.1);
        assert!(far.x > 2.5 * near.x);
        assert_eq!(pan_step([0.0, 0.0], 520.0, 0.1), Vec3::ZERO);
        // The diagonal is no faster than a side.
        let d = pan_step([1.0, 1.0], 180.0, 0.1).length();
        assert!((d - near.x).abs() < 1.0e-3);
    }

    #[test]
    fn the_pan_stops_at_its_limit() {
        let mut pan = Vec3::ZERO;
        for _ in 0..1000 {
            pan = add_pan(pan, pan_step([-1.0, 1.0], 520.0, 0.1));
        }
        assert_eq!(pan, Vec3::new(-PAN_LIMIT, 0.0, PAN_LIMIT));
    }
}
