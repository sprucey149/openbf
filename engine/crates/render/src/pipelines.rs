//! The renderer's construction: `finish_init`, the shared tail of both
//! constructors (`device.rs`), builds the bind group layouts, the globals
//! buffer, the world pass's pipelines for the frame's key
//! (`world_pipelines.rs`), the passes after it, then the depth target, the
//! white texture and the first instance and palette buffers. Here too:
//! `PipelineDesc`, the one pipeline shape they all share.

use crate::bindings;
use crate::device::create_depth_texture;
use crate::frame::{create_instance_buffer, create_palette_buffer};
use crate::mesh::Instance;
use crate::pass_key::PassKey;
use crate::texture::GpuTexture;
use crate::{
    FrameStats, Globals, Lighting, RenderError, Renderer, SamplerMode, Target, TextureDesc, Vertex,
    WrapV, PALETTE_STRIDE,
};
use std::sync::Arc;

impl Renderer {
    /// Shared tail of both constructors: layouts, pipeline, globals, white texture.
    pub(super) fn finish_init(
        device: wgpu::Device,
        queue: wgpu::Queue,
        target: Target,
        format: wgpu::TextureFormat,
        adapter_info: wgpu::AdapterInfo,
        adapter: wgpu::Adapter,
        gpu_turn: crate::device::GpuTurn,
    ) -> Result<Self, RenderError> {
        let caps = crate::device::AdapterCaps::of(&adapter);
        // Bind group layouts: group 0 = globals uniform, group 1 = texture+sampler.
        // Shape from an earlier wgpu project's pipeline_m.rs `BindGroupLayouts`.
        let ssao_entries = crate::ssao::layout_entries();
        let globals_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals bgl"),
            entries: &[
                bindings::uniform_layout(
                    0,
                    wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    false,
                    None,
                ),
                // BF2's local lights (`point_light.rs`): the view's table,
                // read by the world and skinned vertex shaders, and by the
                // fragment shaders at High (`pixel_lights.rs`).
                bindings::uniform_layout(
                    1,
                    wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    false,
                    None,
                ),
                // The view's ambient occlusion and its uniform (`ssao.rs`).
                ssao_entries[0],
                ssao_entries[1],
            ],
        });
        let texture_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture bgl"),
            entries: &[
                bindings::texture_layout(0, true),
                bindings::sampler_layout(1),
                // Detail map (PS2 `<name>_dtl` companion). Materials without
                // one bind the base view here and switch it off in params.
                bindings::texture_layout(2, true),
                // The vertex stage reads `material.bump` (`vertex_lighting`).
                bindings::uniform_layout(
                    3,
                    wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    false,
                    None,
                ),
                bindings::texture_layout(4, true),
                // PC normal map (`crate::BumpDesc`); the base view without one.
                bindings::texture_layout(5, true),
                // PC environment cube (`crate::EnvDesc`); the blank one without.
                bindings::cube_layout(6),
            ],
        });

        let palette_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("palette bgl"),
            entries: &[bindings::uniform_layout(
                0,
                wgpu::ShaderStages::VERTEX,
                true,
                wgpu::BufferSize::new(PALETTE_STRIDE as u64),
            )],
        });

        let globals_buf = crate::resources::buffer(
            &device,
            "globals",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        // Zero-filled: no light until a frame files one.
        let points_buf = crate::resources::buffer(
            &device,
            "point lights",
            crate::point_light::POINT_TABLE_BYTES,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let (ao_blank, ao_view_buf) = crate::ssao::blank(&device);
        let globals_bg = crate::ssao::globals_group(
            &device,
            &globals_bgl,
            &globals_buf,
            &points_buf,
            &ao_blank,
            &ao_view_buf,
        );
        // The world pass's pipelines (`world_pipelines.rs`): their shaders
        // and layouts once, then the set for the frame's key. Attribution
        // and the shape they share: [`PipelineDesc`].
        let spec_bgl = crate::specular::spec_bind_group_layout(&device);
        let terrain_light_bgl = crate::terrain_light::terrain_light_bind_group_layout(&device);
        let world_shaders = crate::world_pipelines::WorldShaders::new(
            &device,
            &globals_bgl,
            &texture_bgl,
            &palette_bgl,
            &spec_bgl,
            &terrain_light_bgl,
        );
        let display_format = target.display_format();
        let display_target = display_format.unwrap_or(format);
        let world = crate::world_pipelines::WorldPipelines::build(
            &device,
            &world_shaders,
            PassKey::single(&device, format),
            display_format,
        );
        let (shader, pipeline_layout) = (&world_shaders.shader, &world_shaders.pipeline_layout);
        let vb = [Vertex::layout(), Instance::rigid_layout()];
        let grass_vb = [
            crate::grass::GrassVertex::layout(),
            crate::grass::GrassInstance::layout(),
        ];
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };

        let world_scale = crate::world_scale::WorldScale::new(&device, format, caps.view_formats);
        let spec_buf = crate::resources::buffer(
            &device,
            "specular params",
            std::mem::size_of::<crate::specular::SpecParams>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );

        let copyable = match &target {
            Target::Window { config, .. } => config.usage.contains(wgpu::TextureUsages::COPY_SRC),
            Target::Headless { .. } => true,
        };
        let water_reflect = crate::water_reflect::WaterReflectState::new(
            &device,
            &globals_bgl,
            &texture_bgl,
            &palette_bgl,
            &points_buf,
            (&ao_blank, &ao_view_buf),
            format,
            display_target,
            display_format.is_some(),
            caps.view_formats,
        );
        // The DomeInfo frame filter (card BFLT, `filter.rs`): its own
        // full-screen pipeline over a copy of the finished 3D frame.
        let filter = crate::filter::FilterState::new(&device, format, copyable);
        let softness = crate::filter::FilterState::new(&device, format, copyable);
        let underwater = crate::underwater::UnderwaterState::new(&device, format);
        let particle_blur = crate::particle_blur::ParticleBlur::new(
            &device,
            format,
            &globals_bgl,
            &texture_bgl,
            caps.view_formats,
        );
        let gather_world = |fs, blend| {
            crate::bloom::gather(
                &device,
                shader,
                PipelineDesc {
                    blend,
                    ..PipelineDesc::world("bloom surface", pipeline_layout, &vb)
                },
                fs,
            )
        };
        let gather = crate::bloom::Gather {
            sky: [None, Some(wgpu::BlendState::ALPHA_BLENDING)].map(|blend| {
                crate::bloom::gather(
                    &device,
                    shader,
                    PipelineDesc {
                        vs: "vs_sky_bloom",
                        blend,
                        ..PipelineDesc::world("bloom sky", pipeline_layout, &vb)
                    },
                    "fs_sky_bloom",
                )
            }),
            world: gather_world("fs_bloom", None),
            mask: gather_world("fs_bloom_mask", None),
            blend: gather_world("fs_bloom", Some(additive)),
            particle: crate::bloom::gather(
                &device,
                &world_shaders.bolt_shader,
                PipelineDesc {
                    vs: "vs_grass",
                    blend: Some(additive),
                    ..PipelineDesc::world("bloom particle", pipeline_layout, &grass_vb)
                },
                "fs_bloom_particle",
            ),
        };
        let bloom = crate::bloom::BloomState::new(&device, format, copyable, gather);

        let (w, h) = match &target {
            Target::Window { config, .. } => (config.width, config.height),
            Target::Headless { width, height, .. } => (*width, *height),
        };
        let depth_view = create_depth_texture(&device, w, h);

        let no_env = crate::texture::blank_cube(&device);
        let white = GpuTexture::upload(
            &device,
            &queue,
            &texture_bgl,
            &no_env,
            &TextureDesc {
                width: 1,
                height: 1,
                mips: &[&[255, 255, 255, 255]],
                sampler: SamplerMode::Nearest,
                wrap_v: WrapV::Repeat,
                srgb: false,
                detail: None,
                bump: None,
                env: None,
                scroll: [0.0, 0.0],
                uv_scale: [1.0, 1.0],
                label: Some("white"),
                blocks: None,
                display_bytes: false,
            },
            crate::texture::UploadCaps {
                bc_gpu: false,
                view_formats: caps.view_formats,
            },
            1,
        )?;

        let bc_upload = crate::device::bc_upload_wanted(&device);
        let instance_capacity = 256;
        let instance_buf = create_instance_buffer(&device, instance_capacity);
        let palette_capacity = 16;
        let (palette_buf, palette_bg) =
            create_palette_buffer(&device, &palette_bgl, palette_capacity);
        let skinned_instance_buf = create_instance_buffer(&device, palette_capacity);
        let gpu_timer = crate::gpu_timer::GpuTimer::new(&device, &queue);

        Ok(Self {
            sun_shadow: None,
            shadows: crate::shadow::ShadowState::new(&device, format, display_format),

            format,
            device: Arc::new(device),
            queue: Arc::new(queue),
            target,
            capture_flat: false,
            flat_frame: None,
            depth_view,
            globals_buf,
            globals_bg,
            points_buf,
            point_lights: Vec::new(),
            point_table_clear: true,
            texture_bgl,
            no_env,
            bc_upload,
            meshes: Vec::new(),
            textures: Vec::new(),
            white,
            instance_buf,
            instance_capacity,
            world,
            world_shaders,
            world_sets: Default::default(),
            sky: Vec::new(),
            sky_seed: 0,
            frame_stats: FrameStats::default(),
            gpu_timer,
            time_every_view: false,
            held_frame: None,
            acquire_ms: 0.0,
            acquire_timeouts: Default::default(),
            #[cfg(feature = "test-support")]
            acquire_delay: None,
            #[cfg(feature = "test-support")]
            skip_frames: false,
            cull: true,
            frame_ab: crate::FrameAb::default(),
            world_scale_now: 1.0,
            far_range: 0.0,
            world_scale,
            skinned_meshes: Vec::new(),
            palette_bgl,
            palette_buf,
            palette_bg,
            palette_capacity,
            skinned_instance_buf,
            spec_bgl,
            grass: Default::default(),
            leaves: Default::default(),
            falling: Default::default(),
            bolts: Default::default(),
            stars: Default::default(),
            particles: Default::default(),
            terrain_light_bgl,
            terrain_lights: crate::terrain_light::TerrainLightState {
                copyable,
                ..Default::default()
            },
            filter,
            softness,
            sun_flare: None,
            energy_dome: None,
            energy_dome_state: None,
            soft_state: None,
            soft_refused: false,
            water_hi: None,
            water_hi_refused: false,
            water_foam: None,
            globals_bgl_soft: globals_bgl.clone(),
            underwater,
            bloom,
            look: Default::default(),
            particle_blur,
            water_reflect,
            spec_buf,
            spec_bg: None,
            spec_table: None,
            pc_spec_cube: None,
            spec_mirror: true,
            lighting: Lighting::default(),
            character_light_regions: Vec::new(),
            time: 0.0,
            water_time: 0.0,
            atmosphere_time: None,
            lightning: None,
            adapter_info,
            adapter,
            aniso_ok: caps.aniso,
            view_formats_ok: caps.view_formats,
            depth_load_ok: caps.depth_load,
            msaa: None,
            msaa_refused: false,
            pixel_lights_refused: false,
            tonemap: None,
            pack_look: Default::default(),
            physical_bloom: None,
            hdr_refused: false,
            ssao: None,
            ssao_refused: false,
            ao_view_buf,
            #[cfg(feature = "test-support")]
            last_hdr_world: None,
            _gpu_turn: gpu_turn,
        })
    }
}

// ── Internals ────────────────────────────────────────────────────────────────

/// Every pipeline writes the frame's COLOUR only: its alpha plane stays at
/// the pass's clear value, 1.0 (`frame.rs`), so the frame is opaque.
///
/// A draw's alpha is a blend weight, not coverage: since card DSHN a pass
/// sheet keeps its disc gloss alpha (SBD mean 34/255), and the opaque base
/// pass used to write it into the frame — the droid goldens carried alpha
/// < 200 on 7.6 % of their pixels, and a compositing surface could show the
/// desktop through them (card FALPH). No blend here reads the destination's
/// alpha (the factors are `SrcAlpha`, `OneMinusSrcAlpha`, `One` and `Zero`
/// only), so masking it moves no colour. The egui overlay (`ui::overlay`)
/// blends alpha as `(1 − Ad)·As + Ad`, which is 1 over an opaque frame.
pub(crate) const FRAME_WRITES: wgpu::ColorWrites = wgpu::ColorWrites::COLOR;

/// The one render-pipeline shape this crate builds, with the fields that
/// actually differ between passes lifted out.
///
/// Every pipeline here — opaque, mask, blend, the two sky shells, skinned —
/// was a separate 40-line `RenderPipelineDescriptor` differing in at most four
/// of those fields; the rest (one color target at the target format with
/// [`FRAME_WRITES`], a `TriangleList` with **no culling** because baked map
/// geometry has mixed winding, optional `Depth24PlusStencil8` with default stencil
/// and bias, the sample count of its [`PassKey`]) is identical on purpose and is written
/// once here. A new pass is [`PipelineDesc::world`] plus the fields it moves.
///
/// Base shape adapted from an earlier wgpu project's `pipeline_m.rs` `MeshPipeline::new`, plus the
/// instance-rate buffer for per-draw model/color.
pub(crate) struct PipelineDesc<'a> {
    pub(crate) label: &'a str,
    pub(crate) layout: &'a wgpu::PipelineLayout,
    /// Vertex entry point in the pipeline's module.
    pub(crate) vs: &'a str,
    /// Vertex + instance buffer layouts, in bind order.
    pub(crate) buffers: &'a [wgpu::VertexBufferLayout<'a>],
    /// Fragment entry point in the pipeline's module.
    pub(crate) fs: &'a str,
    /// `None` = opaque write; `Some(..)` = composited.
    pub(crate) blend: Option<wgpu::BlendState>,
    pub(crate) depth_write: bool,
    /// `None` disables the depth attachment; otherwise use Depth24PlusStencil8.
    pub(crate) depth_compare: Option<wgpu::CompareFunction>,
}

impl<'a> PipelineDesc<'a> {
    /// The world pass: `vs_main` -> `fs_main`, opaque, depth test `Less` with
    /// writes ON. An opaque draw composites nothing, so the order its draws
    /// arrive in is free; every other pipeline starts from this one and moves
    /// the entry point, the blend or the depth state.
    pub(crate) fn world(
        label: &'a str,
        layout: &'a wgpu::PipelineLayout,
        buffers: &'a [wgpu::VertexBufferLayout<'a>],
    ) -> Self {
        Self {
            label,
            layout,
            vs: "vs_main",
            buffers,
            fs: "fs_main",
            blend: None,
            depth_write: true,
            depth_compare: Some(wgpu::CompareFunction::Greater),
        }
    }

    /// This pipeline into `format`, one sample, over the device's depth.
    pub(crate) fn build(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        self.build_key(device, shader, PassKey::single(device, format))
    }

    /// This pipeline for a world pass of `key`.
    pub(crate) fn build_key(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        key: PassKey,
    ) -> wgpu::RenderPipeline {
        self.build_key_with(device, shader, key, &[])
    }

    /// This pipeline with the fragment stage's override `constants`.
    pub(crate) fn build_key_with(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        key: PassKey,
        constants: &[(&str, f64)],
    ) -> wgpu::RenderPipeline {
        self.build_key_with_stencil(
            device,
            shader,
            key,
            constants,
            FRAME_WRITES,
            wgpu::StencilState::default(),
        )
    }

    pub(crate) fn build_with_stencil(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        constants: &[(&str, f64)],
        write_mask: wgpu::ColorWrites,
        stencil: wgpu::StencilState,
    ) -> wgpu::RenderPipeline {
        let key = PassKey::single(device, format);
        self.build_key_with_stencil(device, shader, key, constants, write_mask, stencil)
    }

    /// The one descriptor every pipeline here is built from.
    pub(crate) fn build_key_with_stencil(
        &self,
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        key: PassKey,
        constants: &[(&str, f64)],
        write_mask: wgpu::ColorWrites,
        stencil: wgpu::StencilState,
    ) -> wgpu::RenderPipeline {
        // A pixel-light key takes the lit entry points' `_px` twins.
        let (vs, fs) = match key.pixel_lights {
            true => crate::pixel_lights::entries(self.vs, self.fs),
            false => (self.vs, self.fs),
        };
        // An HDR key's pipelines keep light above white (`hdr.rs`); an AO
        // key's take the ambient occlusion (`ssao.rs`).
        // A blend made in linear light elsewhere takes its HDR form.
        let (blend, mode) = match key.hdr.then(|| crate::hdr::blend_mode(fs, self.blend)) {
            Some(Some(mode)) => (
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                Some(mode),
            ),
            _ => (self.blend, None),
        };
        let extra = [("HDR", key.hdr), ("AO", key.ao)];
        let with_keys: Vec<(&str, f64)>;
        let constants = if key.hdr || key.ao {
            with_keys = constants
                .iter()
                .copied()
                .chain(extra.into_iter().filter(|e| e.1).map(|e| (e.0, 1.0)))
                .chain(mode.map(|m| ("HDR_BLEND", m)))
                .chain((mode.is_some() && fs.starts_with("fs_sky")).then_some(("HDR_SKY", 1.0)))
                .collect();
            &with_keys[..]
        } else {
            constants
        };
        crate::made::render_pipeline(
            device,
            &wgpu::RenderPipelineDescriptor {
                label: Some(self.label),
                layout: Some(self.layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(vs),
                    buffers: self.buffers,
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(fs),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: key.color,
                        blend,
                        write_mask,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        ..Default::default()
                    },
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    // No culling for v0: baked map geometry has mixed winding.
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: self
                    .depth_compare
                    .map(|depth_compare| wgpu::DepthStencilState {
                        format: key.depth,
                        depth_write_enabled: self.depth_write,
                        depth_compare,
                        stencil,
                        bias: wgpu::DepthBiasState::default(),
                    }),
                multisample: key.multisample(),
                multiview: None,
                cache: None,
            },
        )
    }
}
