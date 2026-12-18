//! Look data a visual pack gives the current map (issue #198 step 9,
//! docs/visual-packs.md "Look data"): a colour grade, an exposure offset
//! in stops and a scale on the physical bloom's weight.
//!
//! It is held apart from [`crate::Look`] and only fills what the tier
//! already draws: the grade and the exposure act in the HDR tone map, the
//! bloom scale on the physical bloom. At Low and Medium, or with HDR off
//! (a governor step, a refusal), none of it is read, so a pack can never
//! turn on an effect its tier leaves off.

use std::sync::Arc;

use crate::tonemap::{decode, LUT_SIZE};
use crate::Renderer;

/// What a pack's look does on this map. The default changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct PackLook {
    /// The grade as tone map residuals ([`grade_residuals`]), or None for
    /// the identity.
    pub grade: Option<Arc<Vec<[f32; 3]>>>,
    /// Stops added to the map's exposure.
    pub exposure_stops: f32,
    /// Times the physical bloom's weight.
    pub bloom_scale: f32,
}

impl Default for PackLook {
    fn default() -> Self {
        Self {
            grade: None,
            exposure_stops: 0.0,
            bloom_scale: 1.0,
        }
    }
}

/// The tone map's LUT for a grade given as display colours: `display` holds
/// `LUT_SIZE`^3 outputs (red fastest, then green, then blue) over sRGB
/// display inputs i / (LUT_SIZE - 1), as a resampled .cube file. The LUT
/// stores each output minus its input in linear light, so the identity is
/// all zeros. None when `display` has the wrong length.
pub fn grade_residuals(display: &[[f32; 3]]) -> Option<Vec<[f32; 3]>> {
    let side = LUT_SIZE as usize;
    if display.len() != side * side * side {
        return None;
    }
    let step = |i: usize| i as f32 / (side - 1) as f32;
    Some(
        display
            .iter()
            .enumerate()
            .map(|(i, out)| {
                let input = [i % side, (i / side) % side, i / (side * side)].map(step);
                [0, 1, 2].map(|k| decode(out[k].clamp(0.0, 1.0)) - decode(input[k]))
            })
            .collect(),
    )
}

impl Renderer {
    /// Use `look` for the current map (at map load). Only the HDR tone map
    /// and the physical bloom read it.
    pub fn set_pack_look(&mut self, look: PackLook) {
        let grade_changed = look.grade != self.pack_look.grade;
        self.pack_look = look;
        if grade_changed {
            self.upload_pack_grade();
        }
    }

    /// The pack look in use.
    pub fn pack_look(&self) -> &PackLook {
        &self.pack_look
    }

    /// Put the pack's grade (or the identity) into the tone map's LUT, when
    /// the tone map exists. Called again when the tone map is made.
    pub(crate) fn upload_pack_grade(&self) {
        if let Some(t) = &self.tonemap {
            t.upload_grade(&self.queue, self.pack_look.grade.as_deref().map(|g| &g[..]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity() -> Vec<[f32; 3]> {
        let side = LUT_SIZE as usize;
        (0..side * side * side)
            .map(|i| [i % side, (i / side) % side, i / (side * side)].map(|k| k as f32 / 31.0))
            .collect()
    }

    #[test]
    fn the_identity_grade_is_all_zeros() {
        let r = grade_residuals(&identity()).unwrap();
        assert!(r.iter().flatten().all(|v| v.abs() < 1e-6));
        assert!(grade_residuals(&identity()[1..]).is_none());
    }

    #[test]
    fn a_swap_moves_red_into_blue() {
        let mut d = identity();
        for v in &mut d {
            v.swap(0, 2);
        }
        let r = grade_residuals(&d).unwrap();
        // Pure red (31, 0, 0): its red goes, its blue comes.
        let red = r[31];
        assert!(
            (red[0] + 1.0).abs() < 1e-6 && (red[2] - 1.0).abs() < 1e-6,
            "{red:?}"
        );
        assert!(red[1].abs() < 1e-6);
    }

    #[test]
    fn the_default_changes_nothing() {
        let d = PackLook::default();
        assert!(d.grade.is_none() && d.exposure_stops == 0.0 && d.bloom_scale == 1.0);
    }
}
