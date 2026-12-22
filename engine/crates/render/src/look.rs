//! The graphics tier's look (issue #198, `analysis/plan/GRAPHICS_TIERS.md` §7):
//! every renderer-facing quality choice in one struct, applied with one call,
//! [`Renderer::set_look`]. The game builds it from the player's tier and the
//! Graphics page's overrides (Hard shadows, Scene softness, Distant terrain)
//! and the automatic quality governor's steps down.
//!
//! `Look::default()` is the Medium tier. It is what the renderer drew before
//! tiers existed, plus 4x anisotropic filtering on linear world textures and
//! FXAA (2026-12-15: Medium gets both; the goldens moved with them).
//!
//! Anisotropic filtering needs wgpu::DownlevelFlags::ANISOTROPIC_FILTERING.
//! An adapter without it (some OpenGL drivers) draws every texture at 1x
//! whatever the look asks, and the renderer says so once when it starts.
//! FXAA needs wgpu::DownlevelFlags::VIEW_FORMATS, which OpenGL never has;
//! there it is left out the same way.
//!
//! 4x MSAA (High and Ultra) needs both world formats at 4 samples
//! (`Renderer::supports`), a resolvable colour format, texture view formats
//! and a 4-sample pipeline set that builds cleanly. Where any is missing
//! (OpenGL, some drivers) the world draws 1 sample, with FXAA where it
//! can, and the renderer says why once (`msaa.rs`, `Renderer::msaa`).
//!
//! The HDR world (High and Ultra, `hdr.rs`, `tonemap.rs`) needs Rgba16Float
//! to render, blend and filter, and its pipelines to build cleanly. Where it
//! cannot, the world draws as Medium does, and the renderer says why once.
//! The Mesa GL adapter probed so far accepts Rgba16Float for all three, but
//! OpenGL refuses HDR anyway: wgpu 27's GL program cache ignores override
//! constants, so the HDR pipelines would run the plain programs (`hdr.rs`).
//!
//! Physical bloom (High and Ultra, `bloom_physical.rs`) needs the HDR world:
//! without it the map's authored bloom draws, as at Medium.
//!
//! Ambient occlusion (High and Ultra, `ssao.rs`) needs shaders that load
//! depth texels; OpenGL leaves it out (its programs ignore the world
//! shader's AO constant), and the renderer says so once.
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
    /// How many soldiers and bodies past the near scene one view draws, the
    /// nearest first (applied by the game's soldiers). `u16::MAX` = all.
    pub far_bodies: u16,
    /// The largest world render scale (applied by the game's render scale and
    /// automatic quality). 1 = the window's size.
    pub world_cap: f32,
    /// The anisotropic filtering clamp of linear world textures: 1, 2, 4, 8
    /// or 16 (1 = plain trilinear). Nearest textures, the HUD and the
    /// screen passes never take it.
    pub anisotropy: u8,
    /// Edge smoothing of the world (the HUD never takes it).
    pub aa: Aa,
    /// Samples per pixel of the world's geometry: 1, or 4 for MSAA
    /// (`msaa.rs`). FXAA, when on, still runs over the resolved frame.
    pub msaa: u32,
    /// Sprites fade out near the opaque surface they cross instead of
    /// cutting a hard line (`soft_particles.rs`). Off on OpenGL.
    pub soft_particles: bool,
    /// BF2's point lights summed per pixel on the draws that take them,
    /// not per vertex (`pixel_lights.rs`).
    pub pixel_lights: bool,
    /// Sun shadow cascades, 1 to 3 (`sun_cascades.rs`): 1 is the near map
    /// alone; 2 adds a far map to 120 m, 3 two far maps to 250 m.
    pub shadow_cascades: u8,
    /// The sun shadow's PCF filter width in texels: 1 (one filtered
    /// compare, Medium's), 3 (2x2 compares) or 5 (4x4 compares).
    pub shadow_pcf: u8,
    /// How the map's water draws (`water_enhanced.rs`).
    pub water: Water,
    /// The world in HDR (`hdr.rs`): an Rgba16Float world target without the
    /// display clamps at white, tone mapped with a shoulder above Medium's
    /// white (`tonemap.rs`). Off where the adapter cannot render, blend or
    /// filter Rgba16Float.
    pub hdr: bool,
    /// How the world blooms (`bloom.rs`, `bloom_physical.rs`). Physical
    /// needs the HDR world; without it the authored bloom draws.
    pub bloom: BloomStyle,
    /// Screen-space ambient occlusion on the ambient light of lit models
    /// and soldiers (`ssao.rs`); never on baked light or the sun.
    pub ao: Ao,
}

/// A look's ambient occlusion ([`Look::ao`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Ao {
    /// None: the ambient light is drawn as it always was.
    #[default]
    Off,
    /// Occlusion found at half the world's size, blurred and upsampled.
    Half,
    /// At the world's full size, with more samples.
    Full,
}

/// A look's bloom ([`Look::bloom`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BloomStyle {
    /// The map's authored selective bloom of emissive draws (BF2's).
    #[default]
    Authored,
    /// The authored bloom, and what is above white in the HDR world blurred
    /// down a mip chain and added in the tone map, scaled by the map's
    /// authored bloom weight; the chain's mip levels, 2 to 8 (the first at
    /// half size).
    Physical(u8),
}

/// A look's water ([`Look::water`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Water {
    /// As it always has: the PC reflection at half size, the authored
    /// Fresnel curve, a hard shoreline.
    #[default]
    Classic,
    /// The PC reflection at full size, Schlick Fresnel, a soft shoreline and
    /// depth absorption from the scene depth (`water_enhanced.rs`). Off on
    /// OpenGL, where it draws Classic.
    Enhanced,
}

/// A look's edge smoothing ([`Look::aa`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Aa {
    /// None: the world draws as it always has.
    #[default]
    Off,
    /// FXAA: the world draws in its own target and one full-screen pass
    /// writes the frame, upscaled and smoothed together (`world_scale.rs`).
    /// Its world target needs a non-sRGB view, which OpenGL cannot list;
    /// there the world draws without it ([`Renderer::aa`]).
    Fxaa,
    // A later step adds Msaa here (GRAPHICS_TIERS.md).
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
            far_bodies: u16::MAX,
            world_cap: 1.0,
            // OURS, PROVISIONAL, measure: Medium's cost on the couch PC (780M)
            // with OPENBF_FRAMEAB=tier:medium,tier:medium~aniso:1 or the like.
            anisotropy: 4,
            // OURS, PROVISIONAL, measure: Medium's FXAA cost on the couch PC
            // (780M) with OPENBF_FRAMEAB=tier:medium,tier:medium~aa:off.
            aa: Aa::Fxaa,
            // Medium draws one sample: MSAA is High's and Ultra's.
            msaa: 1,
            // Soft particles are High's and Ultra's.
            soft_particles: false,
            // Point lights per pixel are High's and Ultra's.
            pixel_lights: false,
            // The near map alone, one filtered tap: cascades are High's and Ultra's.
            shadow_cascades: 1,
            shadow_pcf: 1,
            // Enhanced water is High's and Ultra's.
            water: Water::Classic,
            // HDR and the tone map are High's and Ultra's.
            hdr: false,
            // The authored bloom: physical bloom is High's and Ultra's.
            bloom: BloomStyle::Authored,
            // Ambient occlusion is High's and Ultra's.
            ao: Ao::Off,
        }
    }
}

impl Look {
    /// The same look with out-of-range numbers held to what the renderer can
    /// draw: a draw distance in 0.25..=4, a density in 0..=1, a cap in
    /// 0.25..=1, a finite bias, an anisotropy rounded down to a power of
    /// two in 1..=16, a sample count of 1 or 4 (4 from 4 up), 1 to 3 shadow
    /// cascades, a PCF width of 1, 3 or 5 (rounded down to odd), 2 to 8
    /// physical bloom levels and the authored bloom without HDR. A bad data file never
    /// blanks the world.
    pub fn clamped(self) -> Self {
        let finite = |v: f32, d: f32| if v.is_finite() { v } else { d };
        Self {
            msaa: if self.msaa >= 4 { 4 } else { 1 },
            draw_distance: finite(self.draw_distance, 1.0).clamp(0.25, 4.0),
            foliage_density: finite(self.foliage_density, 1.0).clamp(0.0, 1.0),
            particle_lod_bias: finite(self.particle_lod_bias, 0.0).clamp(-4.0, 4.0),
            world_cap: finite(self.world_cap, 1.0).clamp(0.25, 1.0),
            anisotropy: pow2_floor(self.anisotropy.clamp(1, 16)),
            shadow_cascades: self.shadow_cascades.clamp(1, 3),
            // Physical bloom needs the HDR world.
            bloom: match self.bloom {
                BloomStyle::Physical(n) if self.hdr => BloomStyle::Physical(n.clamp(2, 8)),
                _ => BloomStyle::Authored,
            },
            shadow_pcf: match self.shadow_pcf {
                0..=2 => 1,
                3 | 4 => 3,
                _ => 5,
            },
            ..self
        }
    }
}

/// The largest power of two at most `v` (1 for 0).
fn pow2_floor(v: u8) -> u8 {
    if v == 0 {
        1
    } else {
        1 << (7 - v.leading_zeros())
    }
}

/// The edge smoothing an adapter draws for `aa`: FXAA only with texture
/// view formats (OpenGL has none).
fn drawn_aa(aa: Aa, view_formats: bool) -> Aa {
    if view_formats {
        aa
    } else {
        Aa::Off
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
    /// change, the frame filter's targets when its size changes, the
    /// texture samplers and bind groups when the anisotropy changes (the
    /// uploaded pixels stay). Turning MSAA on the first time builds its
    /// 4-sample pipelines (`msaa.rs`), once per session; its targets go once it
    /// has been off a while. Softness here gates the strength the game last gave
    /// [`Renderer::set_softness`]; the game's scene passes it on.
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
        let was = self.anisotropy();
        self.look = look;
        if self.anisotropy() != was {
            self.rebuild_texture_samplers();
        }
        self.prepare_msaa();
        self.prepare_pixel_lights();
        self.prepare_cascades();
        self.prepare_water();
        self.prepare_hdr();
        self.prepare_ao();
    }

    /// The anisotropy textures are sampled at: the look's, or 1 where the
    /// adapter cannot filter anisotropically (module docs).
    pub fn anisotropy(&self) -> u8 {
        if self.aniso_ok {
            self.look.anisotropy
        } else {
            1
        }
    }

    /// The edge smoothing drawn: the look's, or none where the adapter
    /// cannot list texture view formats (module docs).
    pub fn aa(&self) -> Aa {
        drawn_aa(self.look.aa, self.view_formats_ok)
    }

    /// New samplers and bind groups for every texture at the current
    /// anisotropy; the uploaded views stay.
    fn rebuild_texture_samplers(&mut self) {
        let a = u16::from(self.anisotropy());
        for t in self
            .textures
            .iter_mut()
            .chain(std::iter::once(&mut self.white))
        {
            t.set_anisotropy(&self.device, &self.texture_bgl, a);
        }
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
            aa: self.aa(),
            msaa: self.msaa(),
            soft_particles: self.soft_particles(),
            pixel_lights: self.pixel_lights(),
            water: self.water(),
            hdr: self.hdr(),
            bloom: self.bloom_style(),
            ao: self.ao(),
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
    fn fxaa_needs_view_formats() {
        assert_eq!(drawn_aa(Aa::Fxaa, true), Aa::Fxaa);
        assert_eq!(drawn_aa(Aa::Fxaa, false), Aa::Off, "OpenGL draws no FXAA");
        assert_eq!(drawn_aa(Aa::Off, true), Aa::Off);
    }

    #[test]
    fn default_is_medium() {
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
        assert_eq!(l.anisotropy, 4, "Medium filters at 4x");
        assert_eq!(l.aa, Aa::Fxaa, "Medium smooths edges");
        assert_eq!(l.clamped(), l);
    }

    /// The anisotropy rounds down to a power of two in 1..=16.
    #[test]
    fn clamped_rounds_the_anisotropy_down_to_a_power_of_two() {
        let a = |anisotropy| {
            Look {
                anisotropy,
                ..Look::default()
            }
            .clamped()
            .anisotropy
        };
        let got: Vec<u8> = [0, 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 255].map(a).to_vec();
        assert_eq!(got, [1, 1, 2, 2, 4, 4, 4, 8, 8, 8, 16, 16, 16]);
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
    fn clamped_holds_cascades_and_pcf() {
        let c = |shadow_cascades, shadow_pcf| {
            let l = Look {
                shadow_cascades,
                shadow_pcf,
                ..Look::default()
            }
            .clamped();
            (l.shadow_cascades, l.shadow_pcf)
        };
        assert_eq!(c(0, 0), (1, 1));
        assert_eq!(c(2, 2), (2, 1));
        assert_eq!(c(3, 4), (3, 3));
        assert_eq!(c(9, 200), (3, 5));
        let d = Look::default();
        assert_eq!(
            (d.shadow_cascades, d.shadow_pcf),
            (1, 1),
            "Medium: the near map, one tap"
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
