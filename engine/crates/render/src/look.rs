//! The graphics tier's look (issue #198, `analysis/plan/GRAPHICS_TIERS.md` §7):
//! every renderer-facing quality choice in one struct, applied with one call,
//! [`Renderer::set_look`]. The game builds it from the player's tier and the
//! Graphics page's overrides (Hard shadows, Scene softness, Distant terrain)
//! and the automatic quality governor's steps down.
//!
//! `Look::default()` is the Medium tier: exactly what the renderer drew
//! before tiers existed. Every field at its default leaves every pass, buffer
//! and float as it was, so Medium stays the golden referee.
//!
//! Some fields are applied by the game where it builds the lists they change
//! (terrain LOD and softness on the scene, the particle LOD bias in the
//! effects, the world cap in the render scale); the renderer keeps them so one
//! value carries the whole look. Nothing here reaches the sim.

use crate::Renderer;

/// A tier's renderer-facing choices (module docs).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Look {
    /// The camera-local sun shadow map (`sun_shadow.rs`); off draws the
    /// authored vehicle volumes instead, as Hard shadows Off always has.
    pub sun_shadows: bool,
    /// The map's Scene softness pass (`filter.rs`); the game supplies the
    /// map's strength.
    pub softness: bool,
    /// The `LOWR` distant terrain sheet (applied by the game's scene).
    pub terrain_lod: bool,
    /// Halve the map's authored bloom blur passes (rounded up, at least one).
    pub half_bloom: bool,
    /// Draw the map's DomeInfo frame filter (`filter.rs`) from a half-size
    /// low-pass, as the PS2 boxed it to half size; the threshold and the
    /// add stay per pixel. Not the softness pass.
    pub half_filter: bool,
    /// Scales the far scene's model/LOWD switch distance and every distance
    /// fade (foliage instances, grass and leaf patches). 1 = as authored.
    /// Never a sim range.
    pub draw_distance: f32,
    /// The share of grass and leaf patches drawn, thinned by a fixed hash per
    /// patch so the same ones stay from frame to frame. 1 = all.
    pub foliage_density: f32,
    /// Added to the map's particle LOD bias (applied by the game's effects).
    pub particle_lod_bias: f32,
    /// The largest world render scale (applied by the game's render scale and
    /// automatic quality). 1 = the window's size.
    pub world_cap: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            sun_shadows: true,
            softness: false,
            terrain_lod: false,
            half_bloom: false,
            half_filter: false,
            draw_distance: 1.0,
            foliage_density: 1.0,
            particle_lod_bias: 0.0,
            world_cap: 1.0,
        }
    }
}

impl Look {
    /// The same look with out-of-range numbers held to what the renderer can
    /// draw: a draw distance in 0.25..=4, a density in 0..=1, a cap in
    /// 0.25..=1, a finite bias. A bad data file never blanks the world.
    pub fn clamped(self) -> Self {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        Self {
            draw_distance: finite(self.draw_distance, 1.0).clamp(0.25, 4.0),
            foliage_density: finite(self.foliage_density, 1.0).clamp(0.0, 1.0),
            particle_lod_bias: finite(self.particle_lod_bias, 0.0).clamp(-4.0, 4.0),
            world_cap: finite(self.world_cap, 1.0).clamp(0.25, 1.0),
            ..self
        }
    }
}

/// Whether patch `index` of a foliage list stays at `density` (0..=1): a fixed
/// hash of the index against the density, so thinning keeps the same patches
/// every frame and every view. 1 keeps every patch without hashing.
pub(crate) fn foliage_kept(index: usize, density: f32) -> bool {
    if density >= 1.0 {
        return true;
    }
    // A 32-bit integer mix (lowbias32), to a unit float.
    let mut x = index as u32;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    ((x >> 8) as f32 / (1u32 << 24) as f32) < density
}

impl Renderer {
    /// Apply a look (module docs). Only what changed is rebuilt: the sun
    /// shadow map when it turns on or off, the bloom chain when its passes
    /// change, the frame filter's targets when its size changes. Softness
    /// here gates the strength the game last gave [`Renderer::set_softness`];
    /// the game's scene passes it on.
    pub fn set_look(&mut self, look: &Look) {
        let look = look.clamped();
        self.set_sun_shadows(look.sun_shadows);
        if self.look.half_bloom != look.half_bloom {
            self.bloom.half = look.half_bloom;
            self.bloom.refresh();
        }
        if self.look.half_filter != look.half_filter {
            self.filter
                .set_half(&self.device, self.format, look.half_filter);
        }
        self.look = look;
    }

    /// The look last applied ([`Renderer::set_look`]).
    pub fn look(&self) -> &Look {
        &self.look
    }

    /// The look drawn now: the last applied, with the sun shadow map and the
    /// softness pass as last set, also when set without a look (benches).
    pub fn current_look(&self) -> Look {
        Look {
            sun_shadows: self.sun_shadow.is_some(),
            softness: self.softness.is_on(),
            ..self.look
        }
    }
}

/// `f` at draw distance `k` ([`Look::draw_distance`]): begin and end scaled,
/// near and opacity as authored. Exact at 1.
pub(crate) fn scaled_fade(f: crate::Fade, k: f32) -> crate::Fade {
    if k == 1.0 {
        return f;
    }
    crate::Fade {
        begin: f.begin * k,
        end: f.end * k,
        ..f
    }
}

/// A far-scene switch at draw distance `k`: its distance scaled. Exact at 1.
pub(crate) fn scaled_switch(l: crate::LodSwitch, k: f32) -> crate::LodSwitch {
    if k == 1.0 {
        return l;
    }
    crate::LodSwitch { at: l.at * k, ..l }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_the_untiered_renderer() {
        let l = Look::default();
        assert!(l.sun_shadows && !l.softness && !l.terrain_lod && !l.half_bloom && !l.half_filter);
        assert_eq!(
            (
                l.draw_distance,
                l.foliage_density,
                l.particle_lod_bias,
                l.world_cap
            ),
            (1.0, 1.0, 0.0, 1.0)
        );
        assert_eq!(l.clamped(), l);
    }

    #[test]
    fn clamped_holds_bad_numbers() {
        let l = Look {
            draw_distance: f32::NAN,
            foliage_density: 3.0,
            particle_lod_bias: f32::INFINITY,
            world_cap: 0.0,
            ..Look::default()
        }
        .clamped();
        assert_eq!(
            (
                l.draw_distance,
                l.foliage_density,
                l.particle_lod_bias,
                l.world_cap
            ),
            (1.0, 1.0, 0.0, 0.25)
        );
    }

    #[test]
    fn foliage_thinning_is_stable_and_near_its_share() {
        assert!((0..10_000).all(|i| foliage_kept(i, 1.0)));
        assert!((0..10_000).all(|i| !foliage_kept(i, 0.0)));
        let kept = (0..10_000).filter(|&i| foliage_kept(i, 0.5)).count();
        assert!((4_800..=5_200).contains(&kept), "{kept}");
        // A lower density keeps a subset of a higher one's patches.
        assert!((0..10_000).all(|i| !foliage_kept(i, 0.3) || foliage_kept(i, 0.6)));
    }
}
