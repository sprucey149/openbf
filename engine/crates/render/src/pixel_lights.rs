//! Point lights per pixel (issue #198, High and Ultra, `Look::pixel_lights`).
//!
//! BF2's local lights (bolts, explosions, lamps; `point_light.rs`) are summed
//! per vertex as the PS2 does, so a big floor triangle near a lamp is lit
//! only as much as its far corners are. With this on, the draws that take
//! point lights sum the same lights (at most 4 per draw, the same gather)
//! per pixel, with the same law and colour units, from the interpolated
//! world position and normal. Every other light term stays per vertex, so
//! prelit geometry gains no second sun term (GRAPHICS_TIERS.md section 5).
//!
//! - The lit world entry points (`vs_main`, `vs_skinned` with `fs_main`,
//!   `fs_mask` and the three `_fade` ones) have `_px` twins in
//!   `shader_pixel_lights.wgsl`, joined after the world text into a module
//!   of its own. The per-vertex entry points and their text are untouched,
//!   so Medium draws byte for byte as before.
//! - The twins are picked per [`PassKey`] (`pixel_lights: true`), so High
//!   draws its map pass with a set of its own, built when the look first asks
//!   for it (about a second, once a session). A 4-sample look builds the
//!   1-sample set too, so the governor's MSAA drop builds nothing mid-game.
//! - Not per pixel: the specular pass (its base colour is still rebuilt from
//!   the per-vertex light, so where a specular draw sits in a point light
//!   the added shine is a little off), grass and terrain (they take no point
//!   lights), and the water reflection.
//! - OpenGL: the twins pass 16 varyings, 37 components (wgpu allows 60);
//!   GL 3.3 only promises 15 varying vectors, but Mesa and the desktop
//!   drivers give 32. A set that fails to build turns pixel lights off with
//!   one line. Ran in a headless OpenGL capture of a map at Ultra (issue
//!   #198 card).
//!
//! Cost: the point sum (up to 4 lights) per pixel of a lit draw. A draw
//! without lights skips it.

use crate::pass_key::PassKey;
use crate::world_pipelines::WorldPipelines;
use crate::Renderer;

/// The `_px` twin of a lit world pipeline's entry points, or the same pair.
pub(crate) fn entries<'a>(vs: &'a str, fs: &'a str) -> (&'a str, &'a str) {
    let vs_px = match vs {
        "vs_main" => "vs_main_px",
        "vs_skinned" => "vs_skinned_px",
        _ => return (vs, fs),
    };
    let fs_px = match fs {
        "fs_main" => "fs_main_px",
        "fs_mask" => "fs_mask_px",
        "fs_fade" => "fs_fade_px",
        "fs_mask_fade" => "fs_mask_fade_px",
        "fs_blend_fade" => "fs_blend_fade_px",
        _ => return (vs, fs),
    };
    (vs_px, fs_px)
}

/// After the map pass: the frame's set (`set`, when the map pass's own was
/// swapped in) back in `world`, and the map pass's back in `sets` under `key`.
pub(crate) fn put_back(
    world: &mut WorldPipelines,
    sets: &mut std::collections::HashMap<PassKey, WorldPipelines>,
    key: PassKey,
    set: Option<WorldPipelines>,
) {
    if let Some(set) = set {
        sets.insert(key, std::mem::replace(world, set));
    }
}

/// The world module with the `_px` entry points.
pub(crate) fn module(device: &wgpu::Device) -> wgpu::ShaderModule {
    crate::made::shader_module(
        device,
        wgpu::ShaderModuleDescriptor {
            label: Some("map pixel light shader"),
            source: wgpu::ShaderSource::Wgsl(
                crate::world_wgsl::world_wgsl!("shader_pixel_lights.wgsl").into(),
            ),
        },
    )
}

impl Renderer {
    /// Whether point lights draw per pixel: the look asks and the set built.
    pub fn pixel_lights(&self) -> bool {
        self.look.pixel_lights && !self.pixel_lights_refused
    }

    /// The key the map pass draws with: the frame's, with the look's samples
    /// (`msaa.rs`), point lights per pixel and ambient occlusion (`ssao.rs`).
    pub(crate) fn map_key(&self) -> PassKey {
        self.world
            .key
            .with_samples(self.msaa())
            .with_pixel_lights(self.pixel_lights())
            .with_ao(self.ao() != crate::Ao::Off)
    }

    /// Build the map pass's set when pixel lights are on (once per key and
    /// session). At 4 samples the 1-sample set is built too: the quality
    /// governor drops MSAA first, and a build then would stall a slow frame.
    /// A set that fails turns them off, said once.
    pub(crate) fn prepare_pixel_lights(&mut self) {
        if !self.pixel_lights() {
            return;
        }
        let key = self.map_key();
        let built = self
            .prepare_pass(key)
            .and_then(|_| self.prepare_pass(key.with_samples(1)));
        if let Err(e) = built {
            eprintln!("render: point lights per pixel are off ({e}); they draw per vertex");
            self.pixel_lights_refused = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lit_world_pairs_take_twins() {
        assert_eq!(entries("vs_main", "fs_main"), ("vs_main_px", "fs_main_px"));
        assert_eq!(
            entries("vs_skinned", "fs_blend_fade"),
            ("vs_skinned_px", "fs_blend_fade_px")
        );
        // The sky, the water and the far sheet go through vs_main too.
        assert_eq!(entries("vs_main", "fs_sky"), ("vs_main", "fs_sky"));
        assert_eq!(entries("vs_main", "fs_water"), ("vs_main", "fs_water"));
        assert_eq!(entries("vs_grass", "fs_main"), ("vs_grass", "fs_main"));
        assert_eq!(entries("vs_spec", "fs_spec"), ("vs_spec", "fs_spec"));
    }
}
