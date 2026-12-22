//! Reusable wgpu renderer for the SWBF engine (P2: baked-map viewer).
//!
//! Two modes behind one `Renderer`:
//! - `Renderer::new_windowed(window)` — renders to a winit window surface.
//! - `Renderer::new_headless(w, h)` — renders to an offscreen `Rgba8UnormSrgb`
//!   texture with no window/display required (Vulkan compute-style adapter
//!   request), read back via [`Renderer::capture_rgba`] for PNG goldens.
//!
//! The device and surface setup, camera math, mesh and pipeline shape and 256-byte-padded readback
//! are adapted from earlier wgpu-27-generation projects.
//!
//! Coordinate convention: Y-up, right-handed, -Z forward — documented in [`camera`].
//!
//! **Sky shells** ([`SkyShell`], [`Placement`], [`SkyMode`]) follow both ELFs'
//! own rules as far as `analysis/re-sky-dome-placement.md` reads them: the
//! `DomeModel` Y lerp with no horizontal lag (§3/§4 [V]) and the per-material
//! GS state (§5 [V]). They are never FOGGED — the sky draw flag 0x20 excludes
//! them from the fog pass in both games (`analysis/re-fog.md` §2.4 [V]). A
//! `Reflect` shell (BF1 KAS1 / KAS2) is drawn mirrored under the eye just
//! before itself — [`Placement::Mirror`], `analysis/re-sky-reflect.md` §2/§5
//! [O] — Y-squashed by [`mirror_squash`] of [`Renderer::time`].
//! **NOT BUILT, and nothing here stands in for it:** `RotationSpeed` — the
//! yaw a BF2 shell spins by, which the bake does not parse out of the `sky_`
//! chunk (§8.2). The sky pass's DEPTH is also ours rather than
//! the disc's (PROVISIONAL): the ELF Z-writes an opaque shell inside its far-scene range
//! (§6 [H], not closed) while the port draws the sky first with depth off,
//! which is the same picture for everything drawn after it.
//!
//! ## Where the code lives
//!
//! Split by queue SPL6 (2026-09-24, a pure move) into seven parts, each
//! re-exported here so every `render::X` path is unchanged: `lighting` (the
//! sun, the ambient, the fog and the far fade), `sky` (the sky shells, their
//! material mode and their placement), `draw` (the draw list: `DrawCmd`,
//! `DrawLayer`, `SkinnedDrawCmd`), `device` (the constructors, the adapter,
//! the target, the uploads), `pipelines` (`finish_init` and `PipelineDesc`:
//! every pipeline), `frame` (`render_frame`: the draw order, the instance and
//! palette buffers, the passes) and `capture` (the headless readback and the
//! PNG encoders), plus `specular` (queue SPEC: the specular second pass's
//! table, its per-frame parameters and its tex-gen's CPU twin) and `grass`
//! (queue FOLGG: the grass patches' per-view sprite buffer and pass) and `bolt`
//! (card FXB: the laser bolts' two ribbons), `particles` (card FXP2: the
//! particle effects' shapes and the far-to-near list they share with the
//! bolts), `terrain_light` (card FXBL: BF2's omni lights projected onto
//! the terrain), `point_light` (card BPNT: BF2's local lights on models —
//! the list, the per-model gather, the shader's table), `leaf` (card LEAF:
//! the leaf patches, on the grass's buffers and pipeline), `filter` (card
//! BFLT: the DomeInfo frame filter), `underwater` (PC BF2's tint over the
//! view under the water plane), `light_beam` (card CPHOL: the
//! "lightbeam" particle's eye-facing fan), `affine` (BF2's screen-space
//! vertex-colour blend: the guard band, the layer bit and their CPU twin)
//! and `hud` (card BHUD2: the HUD pass). `hud` and `affine` are public
//! modules (`render::hud`, `render::affine`); every other part is reached
//! through its re-exports. This file
//! keeps what the parts share — `Renderer` itself
//! (the parts are child modules, so they read its private fields without
//! widening), its `Target`, the shader's `Globals` and `PALETTE_STRIDE` —
//! plus `RenderError` and `TIME_WRAP`.

pub mod affine;
pub mod bc;
mod bindings;
mod bloom;
mod bloom_physical;
mod bolt;
mod camera;
mod capture;
mod character_shadow;
mod device;
mod draw;
mod drawable;
mod dust;
mod energy_dome;
mod falling;
mod filter;
mod fog_cloud;
mod frame;
mod frame_ab;
mod frustum;
mod gpu_timer;
mod grass;
mod hdr;
pub mod hud;
mod leaf;
mod light_beam;
mod lighting;
mod look;
pub mod made;
mod mesh;
mod msaa;
pub mod normal_matrix;
mod particle_blur;
mod particles;
mod pass_key;
mod pipelines;
mod pixel_lights;
mod point_light;
mod rand;
mod resources;
mod scene_state;
mod shadow;
mod soft_particles;
mod ssao;
mod sun_cascades;
mod sun_flare;
mod sun_shadow;
pub use scene_state::SceneState;
pub use shadow::ShadowMesh;
mod pack_look;
mod reticle;
mod sky;
mod specular;
mod stars;
mod terrain_light;
mod texture;
pub mod tonemap;
mod underwater;
mod visor;
mod water_enhanced;
mod water_reflect;
mod world_pipelines;
mod world_scale;
mod world_wgsl;

pub use bc::BcFormat;
pub use bloom::Bloom;
pub use bolt::{BeamRibbons, BoltDraw, RibbonVertex};
pub use camera::Camera;
pub use capture::{encode_png, encode_png_rgb};
pub use device::HEADLESS_FORMAT;
pub use draw::{
    fragment_kept, DrawCmd, DrawLayer, DrawOrder, Fade, LightPath, LodSide, LodSwitch,
    SkinnedDrawCmd, IFACE_AMBIENT, IFACE_DIR_CAMERA,
};
pub use dust::{Dust, DustConfig};
pub use energy_dome::{EnergyDome, EnergyDomeLook, EnergyDomeMesh, EnergyDomeVertex};
pub use falling::{ForestBirdType, LeafActor, LeafEmitter};
pub use filter::{box_side, FrameFilter};
pub use fog_cloud::FogCloud;
pub use frame::{Frame, FrameStats, FrameTarget, OverlayFn, ViewFov, ViewProjection, ViewSlot};
pub use frame_ab::{FrameAb, TIER_NAMES};
pub use grass::{sprite_quad, sway, GrassClass, GrassPatch, GrassSprite, ViewAxes};
pub use leaf::{LeafClass, LeafObject, LeafSprite};
pub use light_beam::{Beam, Cross, TOP_ALPHA as BEAM_TOP_ALPHA};
pub use lighting::{
    decode as srgb_decode, encode as srgb_encode, light_sum, CharacterLightRegion,
    CharacterLightVolume, DirLight, FarFade, Fog, Lighting, WaterDiffuse, WaterShading,
};
pub use look::{Aa, Ao, BloomStyle, Look, Water};
pub use mesh::{
    MeshData, MeshHandle, SkinnedMeshData, SkinnedMeshHandle, SkinnedVertex, Vertex, MAX_JOINTS,
};
pub use pack_look::{grade_residuals, PackLook};
pub use particles::{ParticleDraw, ParticleShape};
pub use pass_key::{pass_supported, PassKey};
pub use point_light::{point_sum, LitSphere, PointLight, SpotCone, MAX_POINT_LIGHTS};
pub use reticle::{ReticlePass, WorldReticle};
pub use sky::{
    mirror_squash, spin as sky_spin, Placement, SkyFlight, SkyMode, SkyShell, MIRROR_LIFT,
};
pub use specular::spec_texcoord;
pub use stars::{half_size as star_half_size, star_rgb, Star, StarField};
pub use sun_flare::SunFlare;
pub use terrain_light::{
    LitPatch, TerrainLight, TerrainLights, LIGHTS_PER_PATCH, MAX_LIT_PATCHES, MAX_TERRAIN_LIGHTS,
};
pub use texture::{BumpDesc, DetailDesc, EnvDesc, SamplerMode, TextureDesc, TextureHandle, WrapV};
pub use underwater::UnderwaterTint;
pub use visor::{Visor, VisorEye, VisorPass};
pub use world_wgsl::WORLD_WGSL;

use mesh::GpuMesh;
use std::sync::Arc;
use texture::GpuTexture;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no suitable GPU adapter: {0}")]
    Adapter(String),
    #[error("device creation failed: {0}")]
    Device(String),
    #[error("surface error: {0}")]
    Surface(String),
    #[error("bad mesh data: {0}")]
    BadMesh(String),
    #[error("bad texture data: {0}")]
    BadTexture(String),
    #[error("invalid handle: {0}")]
    BadHandle(String),
    #[error("operation requires a headless renderer")]
    HeadlessOnly,
    #[error("readback failed: {0}")]
    Readback(String),
    #[error("png encode failed: {0}")]
    Png(String),
}

/// Bytes per skinned draw in the palette buffer (a multiple of 256, the
/// dynamic-offset alignment).
const PALETTE_STRIDE: usize = MAX_JOINTS * 64;

/// GPU-side globals, layout mirrored in shader_base.wgsl `Globals` (368 bytes —
/// `globals_matches_the_wgsl_uniform_size` pins it).
/// Pattern from an earlier wgpu project's `CameraUniform` (camera_m.rs): repr(C) + explicit pads.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 3],
    /// [`affine::guard`]'s x, for the shader's `affine_w`.
    guard_x: f32,
    sun_dir: [f32; 3],
    /// 1 = BF1's `((1 + n·l)/2)⁴` sun term ([`Lighting::sun_d4`]), else 0.
    sun_d4: f32,
    sun_color: [f32; 3],
    /// [`affine::guard`]'s y.
    guard_y: f32,
    ambient_sky: [f32; 3],
    /// BF2 material animation seconds, wrapped at 255.
    material_time: f32,
    ambient_ground: [f32; 3],
    /// 0 = fog off, 1 = fog on (a bool in a uniform is a float).
    fog_on: f32,
    fog_color: [f32; 3],
    fog_near: f32,
    fog_far: f32,
    /// Seconds, WRAPPED — see [`Renderer::time`].
    time: f32,
    /// [`FarFade`]'s b and c, metres. `fade_end <= fade_begin` (0, 0 when the
    /// map has no fade) is the OFF state the shader tests — the pair sits in
    /// what used to be two pad floats, so the uniform's size is unchanged.
    fade_begin: f32,
    fade_end: f32,
    /// [`Lighting::water_fog_begin`], metres. **0 = the water is never
    /// fogged**, which is the state every non-water map is in and the one the
    /// shader tests; no map's water crossover is 0 (it is `NearSceneRange`'s
    /// c, ≥ 20 m on all twelve water maps).
    water_fog_begin: f32,
    /// [`Lighting::water_lit`]: the weight of the sun's diffuse term on a water
    /// draw; **0 = unlit**, the state the shader tests.
    water_lit: f32,
    /// [`Lighting::water_dim`]: begin (metres of planar depth) and the loss
    /// per metre past it. Rate 0 = no dim.
    water_dim_begin: f32,
    water_dim_rate: f32,
    /// [`DirLight`]'s direction; zero colour when the map has no Light2.
    light2_dir: [f32; 3],
    /// 1 = the sun is `Static()` ([`Lighting::sun_static`]), else 0.
    sun_static: f32,
    light2_color: [f32; 3],
    /// 1 = Light2 is `Static()`, else 0.
    light2_static: f32,
    /// [`WaterShading`], field for field, each vec3 padded to a row.
    water_eye_shift: [f32; 3],
    /// [`Lighting::glow_gain`].
    glow_gain: f32,
    water_specular: [f32; 4],
    speckle_ambient: [f32; 4],
    speckle_specular: [f32; 4],
    speckle_axis: [f32; 3],
    water_gain: f32,
    speckle_light: [f32; 3],
    speckle_far_begin: f32,
    speckle_shift: [f32; 3],
    speckle_far_end: f32,
    water_grid_origin: [f32; 2],
    water_grid_step: [f32; 2],
    water_grid_dims: [u32; 2],
    water_grid_range: [f32; 2],
    water_grid_colors: [[u32; 4]; 16],
    water_fog_color: [f32; 3],
    water_fog_on: f32,
    water_fog_range: [f32; 2],
    /// Horizontal reflection clip plane Y and enable flag (`1.0` during planar reflection pass).
    water_clip_y: f32,
    water_clip_on: f32,
    /// [`Lighting::character_ambient`], read by [`LightPath::Character`]
    /// draws when `character_ambient_on` is 1.
    character_ambient: [f32; 3],
    character_ambient_on: f32,
    /// [`IFACE_DIR_CAMERA`] in the world, for [`LightPath::Iface`] draws.
    iface_dir: [f32; 3],
    _pad11: f32,
    iface_view_proj: [[f32; 4]; 4],
    /// The inverse view's turn: camera axes in the world, for a
    /// [`DrawCmd::framed`] draw's normal.
    eye_axes: [[f32; 4]; 4],
}

enum Target {
    Window {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
        /// Read for its size when the surface goes out of date.
        window: Arc<winit::window::Window>,
    },
    Headless {
        texture: wgpu::Texture,
        view: wgpu::TextureView,
        width: u32,
        height: u32,
        /// The non-sRGB view format the texture lists, where the adapter
        /// takes texture view formats (Target::display_format).
        display: Option<wgpu::TextureFormat>,
    },
}

pub struct Renderer {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    target: Target,
    capture_flat: bool,
    flat_frame: Option<FrameTarget>,
    /// Color format of the render target (surface or headless texture).
    format: wgpu::TextureFormat,
    depth_view: wgpu::TextureView,
    shadows: shadow::ShadowState,
    sun_shadow: Option<sun_shadow::SunShadow>,
    /// The world pass's pipelines for the key it draws with now
    /// (`world_pipelines.rs`); built at start-up for the frame's key.
    world: world_pipelines::WorldPipelines,
    /// The shaders and layouts every key's set is built from.
    world_shaders: world_pipelines::WorldShaders,
    /// The sets for other keys, built on first use and kept
    /// ([`Renderer::prepare_pass`]).
    world_sets: std::collections::HashMap<PassKey, world_pipelines::WorldPipelines>,
    /// The map's sky shells, redrawn around the camera every frame.
    sky: Vec<SkyShell>,
    sky_seed: u32,
    /// What the last frame actually submitted. Read by `--bench`: the number
    /// that moves when culling or batching changes is DRAW CALLS, not the
    /// length of the draw list.
    frame_stats: FrameStats,
    /// GPU time per section of the frame, when `OPENBF_GPU_TIMING=1` and the
    /// adapter has timestamp queries (`gpu_timer.rs`); read by
    /// [`Renderer::gpu_sections`].
    gpu_timer: Option<gpu_timer::GpuTimer>,
    /// Measurement only: time every split view of a present, not just the first. Set by the
    /// bench (`--bench-views`) and by the window under `OPENBF_GPU_TIMING=1`; it does nothing
    /// without the GPU timer. [`Renderer::gpu_sections`] then sums a whole present's views and
    /// [`Renderer::gpu_view_sections`] is the newest single view.
    pub time_every_view: bool,
    /// The window's frame between the views of one present (`render_view`): acquired by the
    /// first view, presented by the last (issue #194).
    held_frame: Option<(wgpu::SurfaceTexture, wgpu::TextureView)>,
    /// CPU ms the last present waited to acquire the window's frame (the vsync /
    /// frame-latency wait), measured by its first view only; 0 headless.
    acquire_ms: f64,
    acquire_timeouts: frame::AcquireTimeouts,
    /// Tests only: a wait added to each present's acquire, as a window's vsync would (the
    /// headless tests of [`Renderer::acquire_ms`]; the `test-support` feature only).
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub acquire_delay: Option<std::time::Duration>,
    /// Tests only: frames are skipped as when the window gives no image.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub skip_frames: bool,
    /// Frustum culling on/off. On by default; `--no-cull` in the bench turns
    /// it off so the two can be compared on the same scene.
    pub cull: bool,
    /// How the next frame differs from the game's own (`frame_ab`, the
    /// bench's pricing states).
    pub frame_ab: FrameAb,
    /// The fraction of the window the world draws at (`world_scale`).
    world_scale_now: f32,
    far_range: f32,
    world_scale: world_scale::WorldScale,
    globals_buf: wgpu::Buffer,
    globals_bg: wgpu::BindGroup,
    /// BF2's local lights (`point_light.rs`, card BPNT): the shader's table
    /// (binding 1 of the globals group), the frame's lights
    /// ([`Renderer::set_point_lights`]) and whether the table holds none.
    points_buf: wgpu::Buffer,
    point_lights: Vec<PointLight>,
    point_table_clear: bool,
    texture_bgl: wgpu::BindGroupLayout,
    /// The cube bound for a texture without one ([`EnvDesc`]).
    no_env: wgpu::TextureView,
    /// Upload BC textures as blocks: the device has
    /// TEXTURE_COMPRESSION_BC and decoding is not forced
    /// ([`Renderer::set_bc_cpu_decode`]).
    bc_upload: bool,
    meshes: Vec<GpuMesh>,
    textures: Vec<GpuTexture>,
    /// 1x1 white texture serving `DrawCmd { texture: None, .. }`.
    white: GpuTexture,
    instance_buf: wgpu::Buffer,
    instance_capacity: usize,
    // Skinned path: meshes, per-draw palettes in a dynamic-offset uniform
    // (PALETTE_STRIDE bytes per draw), own instance buffer.
    skinned_meshes: Vec<GpuMesh>,
    palette_bgl: wgpu::BindGroupLayout,
    palette_buf: wgpu::Buffer,
    palette_bg: wgpu::BindGroup,
    /// Skinned draws the palette/instance buffers can hold.
    palette_capacity: usize,
    skinned_instance_buf: wgpu::Buffer,
    /// The specular pass's group-3 layout; its table's bind group is
    /// `None` until [`Renderer::set_specular_table`] installs one.
    spec_bgl: wgpu::BindGroupLayout,
    /// The grass classes and patches, empty until [`Renderer::set_grass`].
    grass: grass::GrassState,
    leaves: leaf::LeafState,
    falling: falling::FallingState,
    /// This frame's bolts ([`Renderer::set_bolts`]).
    bolts: bolt::BoltState,
    /// The sky's star field ([`Renderer::set_stars`]).
    stars: stars::StarState,
    /// This frame's particle effects (`particles.rs`, card FXP2), set by
    /// [`Renderer::set_particles`]; drawn with the bolts' pipelines.
    particles: particles::ParticleState,
    /// The terrain light pass's group-1 layout and this frame's lights
    /// ([`Renderer::set_terrain_lights`]).
    terrain_light_bgl: wgpu::BindGroupLayout,
    terrain_lights: terrain_light::TerrainLightState,
    /// The DomeInfo frame filter (`filter.rs`, card BFLT): its pipeline,
    /// this map's values ([`Renderer::set_frame_filter`]) and the frame copy.
    filter: filter::FilterState,
    softness: filter::FilterState,
    sun_flare: Option<sun_flare::State>,
    /// The energy shell drawn in this view ([`Renderer::set_energy_dome`])
    /// and its pipeline and buffers, made on first use (`energy_dome.rs`).
    energy_dome: Option<EnergyDome>,
    energy_dome_state: Option<energy_dome::State>,
    /// Soft particles' pipelines and uniform, made when a look first asks
    /// for them (`soft_particles.rs`); refused once where they cannot draw.
    soft_state: Option<soft_particles::State>,
    soft_refused: bool,
    /// The globals layout, kept for the soft particle pipelines.
    globals_bgl_soft: wgpu::BindGroupLayout,
    /// Enhanced water's pipelines and targets, made when a look first asks
    /// for it (`water_enhanced.rs`); refused once where it cannot draw.
    water_hi: Option<water_enhanced::State>,
    water_hi_refused: bool,
    /// The texture of the ocean foam layer drawn over the water, which
    /// Enhanced water draws without absorption ([`Renderer::set_water_foam`]).
    water_foam: Option<TextureHandle>,
    /// PC BF2's underwater tint (`underwater.rs`): its pipelines and this
    /// frame's level and colour ([`Renderer::set_underwater`]).
    underwater: underwater::UnderwaterState,
    bloom: bloom::BloomState,
    /// The graphics tier's look ([`Renderer::set_look`], `look.rs`).
    look: look::Look,
    particle_blur: particle_blur::ParticleBlur,
    water_reflect: water_reflect::WaterReflectState,
    spec_buf: wgpu::Buffer,
    spec_bg: Option<wgpu::BindGroup>,
    /// The `specular` table's view and sampler ([`Renderer::set_specular_table`]).
    spec_table: Option<(wgpu::TextureView, wgpu::Sampler)>,
    /// The PC cube's +Y face ([`Renderer::set_pc_spec_cube`]).
    pc_spec_cube: Option<wgpu::TextureView>,
    /// The disc's mirrored specular light (`analysis/re-specular-pass.md` §4,
    /// `[O]`): on by default; off takes the consistent `d = L·R`. PROVISIONAL
    /// — how the mismatch LOOKS on the PS2 wants an in-map capture.
    pub spec_mirror: bool,
    pub lighting: Lighting,
    lightning: Option<(Lighting, f32)>,
    character_light_regions: Vec<CharacterLightRegion>,
    /// Animation clock in seconds: the water surface's UV scroll, the water's
    /// speckle, the mirrored sky shell's squash ([`mirror_squash`]) and the
    /// grass and leaf sway.
    ///
    /// **Wrapped at [`TIME_WRAP`]** by the caller, because
    /// `uv + velocity * time` loses precision once `time` grows: an f32 has ~7
    /// significant digits, so an hour-long session at 0.1 UV/s would quantise
    /// the scroll visibly. The wrap period is chosen so it is SEAMLESS for the
    /// shipped data: every water scroll the bake writes (`fx__ Velocity /
    /// INFO5` — 0.1, 0.05, 0.02, 0.0125, 0.01, 0.001 and zero UV/s over the
    /// twelve water maps) times 2000 s is a whole number of texture repeats,
    /// so the reset lands exactly where the scroll already was. That holds
    /// for the scrolls only: the sky's squash and the grass and leaf sway
    /// restart their phase at the wrap, a one-frame jump every 2000 s (said
    /// at [`mirror_squash`], `grass::sway` and `leaf::sway`).
    ///
    /// Default 0.0 — headless captures and the goldens leave it there, so a
    /// still frame is reproducible.
    pub time: f32,
    /// Unwrapped render-side water seconds. FFT frequencies have no common
    /// `TIME_WRAP` period; f64 keeps their phase continuous in long sessions.
    /// Default zero preserves still captures. The simulation never reads it.
    pub water_time: f64,
    /// Atmosphere animation clock for capital ships, fog clouds and dome spin.
    /// When `None`, defaults to `water_time` (e.g. in headless replays).
    /// In windowed play, advanced only when the game is unpaused so pausing
    /// freezes distant ships, fog clouds and dome rotation.
    pub atmosphere_time: Option<f64>,
    /// Which GPU this renderer actually got. Reported by `--bench`, because a
    /// timing number without the adapter beside it means nothing.
    adapter_info: wgpu::AdapterInfo,
    /// The adapter, asked which pass keys it can draw ([`Renderer::supports`]).
    adapter: wgpu::Adapter,
    /// The adapter filters anisotropically ([`Renderer::anisotropy`]).
    aniso_ok: bool,
    /// The adapter allows texture view formats, which FXAA needs
    /// ([`Renderer::aa`]).
    view_formats_ok: bool,
    /// Shaders may load texels of a depth texture, which the sun shadow
    /// map, the sun flare and the energy dome's soft contact need
    /// (AdapterCaps::depth_load).
    depth_load_ok: bool,
    /// MSAA's depth resolve and 4-sample targets, made when a look first
    /// asks for 4 samples and the adapter can (`msaa.rs`).
    msaa: Option<msaa::MsaaState>,
    /// The adapter could not draw 4 samples; said once, not tried again.
    msaa_refused: bool,
    /// Point lights per pixel could not be built; said once, not tried
    /// again (`pixel_lights.rs`).
    pixel_lights_refused: bool,
    /// The tone map of the HDR world (`tonemap.rs`), made when a look first
    /// asks for HDR and the adapter can (`hdr.rs`).
    tonemap: Option<tonemap::TonemapState>,
    /// The current map's pack look data (`pack_look.rs`).
    pack_look: pack_look::PackLook,
    /// The physical bloom's chain (`bloom_physical.rs`), made on its first frame.
    physical_bloom: Option<bloom_physical::PhysicalBloom>,
    /// The adapter could not draw the HDR world; said once, not tried again.
    hdr_refused: bool,
    /// Ambient occlusion's pass and histories (`ssao.rs`), made when a look
    /// first asks for it; refused once where it cannot draw.
    ssao: Option<ssao::SsaoState>,
    ssao_refused: bool,
    /// The world's AO uniform (globals group binding 3, `ssao.rs`).
    ao_view_buf: wgpu::Buffer,
    /// Tests only: the last HDR world target ([`Renderer::read_hdr_world`]).
    #[cfg(feature = "test-support")]
    last_hdr_world: Option<wgpu::Texture>,
    /// Held until every field above has dropped its share of the device, so
    /// this field stays last.
    _gpu_turn: device::GpuTurn,
}

/// Wrap period for [`Renderer::time`], in seconds. See that field for why
/// 2000 is seamless for every water scroll the two discs author (1000 was
/// not: BF1 KAS2's 0.0125 UV/s left the reset half a repeat out, a visible
/// jump every 1000 s of play).
pub const TIME_WRAP: f32 = 2000.0;

/// One frame of the renderer's two clocks: [`Renderer::time`] wraps at
/// [`TIME_WRAP`], [`Renderer::water_time`] does not. Returns the new
/// `(time, water_time)`.
pub fn advance_clocks(time: f32, water_time: f64, dt: f32) -> (f32, f64) {
    ((time + dt) % TIME_WRAP, water_time + f64::from(dt))
}

/// BF2 rates are integer bytes / 255: this period wraps by whole repeats.
/// Takes the unwrapped water clock, so the [`TIME_WRAP`] reset of `time` cannot jump a material.
pub fn material_scroll_time(seconds: f64) -> f32 {
    seconds.rem_euclid(255.0) as f32
}

impl Renderer {
    /// The current atmosphere animation clock: `atmosphere_time` if set,
    /// otherwise `water_time`.
    pub fn atmosphere_time(&self) -> f64 {
        self.atmosphere_time.unwrap_or(self.water_time)
    }

    pub fn set_lightning(&mut self, flash: Option<(Lighting, f32)>) {
        self.lightning = flash;
    }

    /// Drop the map's look: everything drawn without a draw command (the
    /// sky, stars, grass, leaves, lights, effects, filter) and its lighting.
    /// A frame after this is the clear colour plus its draws, as before any
    /// map was loaded (the shell after a battle). What it clears is also what
    /// `take_scene` lifts out (`scene_state.rs`): keep the two in step.
    pub fn clear_scene(&mut self) {
        self.sun_shadow = None;
        self.atmosphere_time = None;
        self.lightning = None;
        self.water_foam = None;
        self.set_sky(Vec::new());
        self.set_stars(None, 0);
        self.set_grass(Vec::new(), Vec::new());
        self.set_leaves(Vec::new(), Vec::new(), None);
        self.set_point_lights(Vec::new());
        self.character_light_regions.clear();
        self.set_bolts(Vec::new());
        self.set_particles(Vec::new());
        self.set_fog_cloud(None);
        self.set_dust(Vec::new());
        self.set_sun_flare(None);
        self.set_energy_dome(None);
        self.set_underwater(None);
        self.set_sky_particles(Vec::new());
        self.set_terrain_lights(Default::default());
        self.set_frame_filter(None);
        self.set_softness(None);
        self.set_bloom(None);
        self.set_leaf_fall(Vec::new(), None, None);
        self.lighting = Lighting::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_clock_is_continuous_at_the_water_clock_wrap() {
        for byte in [1, 50, 200, 255] {
            let rate = -f64::from(byte) / 255.0;
            for t in [254.99, 255.01, 1999.99, 2000.01, 36000.0] {
                let expected = (rate * t).rem_euclid(1.0);
                let got = (rate * f64::from(material_scroll_time(t))).rem_euclid(1.0);
                let error = (expected - got).abs();
                assert!(
                    error.min(1.0 - error) < 0.00002,
                    "{byte} at {t}: {got} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn globals_matches_the_wgsl_uniform_size() {
        assert_eq!(std::mem::size_of::<Globals>(), 816);
        assert_eq!(std::mem::size_of::<Globals>() % 16, 0);
    }
}
