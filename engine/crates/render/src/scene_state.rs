//! The scene's look lifted out of the renderer and put back, for a scene that
//! stays uploaded while something else covers it ([`Renderer::take_scene`]).

use crate::{Lighting, Renderer};

/// Everything [`Renderer::clear_scene`] clears, as it stood. The meshes and
/// textures it names stay in the renderer, so putting it back uploads nothing.
pub struct SceneState {
    sun_shadow: Option<crate::sun_shadow::SunShadow>,
    atmosphere_time: Option<f64>,
    lightning: Option<(Lighting, f32)>,
    water_foam: Option<crate::TextureHandle>,
    sky: Vec<crate::SkyShell>,
    sky_seed: u32,
    stars: crate::stars::StarState,
    grass: crate::grass::GrassState,
    leaves: crate::leaf::LeafState,
    falling: crate::falling::FallingState,
    point_lights: Vec<crate::PointLight>,
    character_light_regions: Vec<crate::CharacterLightRegion>,
    bolts: crate::bolt::BoltState,
    particles: crate::particles::ParticleState,
    sun_flare: Option<crate::sun_flare::State>,
    energy_dome: Option<crate::EnergyDome>,
    underwater: Option<crate::UnderwaterTint>,
    terrain_lights: crate::TerrainLights,
    filter: Option<crate::FrameFilter>,
    softness: f32,
    bloom: Option<crate::Bloom>,
    lighting: Lighting,
}

impl Renderer {
    /// [`Self::clear_scene`], handing back what it cleared. What the clear
    /// leaves alone (the light tables, the far range, the pack look) stays set.
    pub fn take_scene(&mut self) -> SceneState {
        use std::mem::take;
        let state = SceneState {
            sun_shadow: self.sun_shadow.take(),
            atmosphere_time: self.atmosphere_time,
            lightning: self.lightning.take(),
            water_foam: self.water_foam,
            sky: take(&mut self.sky),
            sky_seed: self.sky_seed,
            stars: take(&mut self.stars),
            grass: take(&mut self.grass),
            leaves: take(&mut self.leaves),
            falling: take(&mut self.falling),
            point_lights: take(&mut self.point_lights),
            character_light_regions: take(&mut self.character_light_regions),
            bolts: take(&mut self.bolts),
            particles: take(&mut self.particles),
            sun_flare: self.sun_flare.take(),
            energy_dome: self.energy_dome.take(),
            underwater: self.underwater.tint,
            terrain_lights: take(&mut self.terrain_lights.frame),
            filter: self.filter.filter,
            softness: self.softness.softness,
            bloom: self.bloom.authored,
            lighting: self.lighting,
        };
        self.clear_scene();
        state
    }

    /// Put a taken scene back. A look applied since then keeps its say over
    /// the sun shadow map.
    pub fn put_scene(&mut self, state: SceneState) {
        if self.sun_shadow.is_none() && self.look.sun_shadows {
            self.sun_shadow = state.sun_shadow;
        }
        self.atmosphere_time = state.atmosphere_time;
        self.lightning = state.lightning;
        self.water_foam = state.water_foam;
        self.sky = state.sky;
        self.sky_seed = state.sky_seed;
        self.stars = state.stars;
        self.grass = state.grass;
        self.leaves = state.leaves;
        self.falling = state.falling;
        self.point_lights = state.point_lights;
        self.character_light_regions = state.character_light_regions;
        self.bolts = state.bolts;
        self.particles = state.particles;
        self.sun_flare = state.sun_flare;
        self.energy_dome = state.energy_dome;
        self.underwater.tint = state.underwater;
        self.terrain_lights.frame = state.terrain_lights;
        self.filter.filter = state.filter;
        self.softness.softness = state.softness;
        self.bloom.authored = state.bloom;
        self.bloom.refresh();
        self.lighting = state.lighting;
    }

    /// How many meshes, skinned meshes and textures are uploaded. None is
    /// freed while the renderer lives.
    pub fn uploaded_counts(&self) -> [usize; 3] {
        [
            self.meshes.len(),
            self.skinned_meshes.len(),
            self.textures.len(),
        ]
    }
}
