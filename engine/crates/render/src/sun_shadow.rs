//! Camera-local directional shadows from scenery depth and character stencil.
//! The opaque scene receives the shadow before soldiers and water draw.

use crate::bindings;
use crate::frame::draw_mesh;
use crate::mesh::Instance;
use crate::{DrawCmd, DrawLayer, PassKey, Renderer, Vertex};
use glam::{Mat4, Vec3};

// OURS: fit nearby battle geometry with ~1.6 cm texels and fade before the
// edge of coverage. measure: fixed-camera BF1 PC shadow distance and luma.
pub(crate) const HALF_SPAN: f32 = 32.0;
pub(crate) const LIGHT_DEPTH: f32 = 192.0;
pub(crate) const FADE_START: f32 = 24.0;
pub(crate) const FADE_END: f32 = 31.0;
pub(crate) const RECEIVER_BIAS: f32 = 0.055;
// OURS: nearby lit and shadowed floor patches in the supplied PC screenshot
// had median display luma of about 185 and 125. measure: a locked-camera pair.
const SHADOW_TRANSMITTANCE: f32 = 0.68;
const FULL_SIZE: u32 = 4096;
// OURS: a split cell at most half the window each way draws a 2048 map over the same span
// (3.1 cm texels): the same texels per screen pixel as one full-window view at 4096, for about
// half the depth pass's cost per view. measure: littlemallard 4-view bench, PERF-3 note.
const CELL_SIZE: u32 = 2048;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth16Unorm;

/// Does a split view of `cell` (`[x, y, width, height]`) in a `window` draw the cell-size
/// shadow map? Only a cell at most half the window in each dimension: the 2x2 cells of 3 and
/// 4 views. Two views (each a full-width or full-height half) and one view keep the full map.
pub(crate) fn cell_map(cell: [u32; 4], window: (u32, u32)) -> bool {
    cell[2] * 2 <= window.0 && cell[3] * 2 <= window.1
}

/// One depth map the casters draw into, and its edge in texels.
pub(crate) struct ShadowMap {
    pub(crate) size: u32,
    pub(crate) depth: wgpu::TextureView,
}

impl ShadowMap {
    pub(crate) fn new(device: &wgpu::Device, label: &str, size: u32) -> Self {
        let depth = crate::resources::texture_2d(
            device,
            label,
            [size, size],
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            &[],
        )
        .create_view(&Default::default());
        Self { size, depth }
    }
}

pub(crate) fn caster_key(draw: &DrawCmd) -> (bool, u32, Option<u32>) {
    let masked = draw.layer == DrawLayer::Mask;
    (
        masked,
        draw.mesh.0,
        draw.texture.filter(|_| masked).map(|t| t.0),
    )
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ShadowView {
    light_clip: [[f32; 4]; 4],
    world_from_clip: [[f32; 4]; 4],
    eye_and_time: [f32; 4],
    params: [f32; 4],
}

/// A caster's instance: its matrix, colour and light path.
pub(crate) fn caster_instance(d: &DrawCmd) -> Instance {
    Instance {
        model: d.model.to_cols_array_2d(),
        color: d.color,
        light: d.light as u32,
        ..bytemuck::Zeroable::zeroed()
    }
}

/// The casters' view uniform for a far map (`sun_cascades.rs`): they read
/// only the clip and the time.
pub(crate) fn caster_view_bytes(light_clip: Mat4, eye: Vec3, time: f32) -> Vec<u8> {
    let view = ShadowView {
        light_clip: light_clip.to_cols_array_2d(),
        world_from_clip: Mat4::IDENTITY.to_cols_array_2d(),
        eye_and_time: eye.extend(time).to_array(),
        params: [0.0; 4],
    };
    bytemuck::bytes_of(&view).to_vec()
}

/// The composite's three pipelines for one colour key: plain, and the two
/// stencil halves used when character volumes are drawn.
pub(crate) struct Receivers {
    composite: wgpu::RenderPipeline,
    outside_volume: wgpu::RenderPipeline,
    inside_volume: wgpu::RenderPipeline,
}

impl Receivers {
    fn build(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        key: PassKey,
    ) -> Self {
        Self::build_named(
            device,
            shader,
            layout,
            key,
            "sun shadow composite",
            "fs_composite",
        )
    }

    /// The three with `fs` for the plain and outside-volume pipelines (the
    /// cascades, `sun_cascades.rs`); inside a volume stays `fs_stencil`.
    pub(crate) fn build_named(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        key: PassKey,
        label: &'static str,
        fs: &'static str,
    ) -> Self {
        let composite_desc = crate::pipelines::PipelineDesc {
            label,
            layout,
            vs: "vs_composite",
            buffers: &[],
            fs,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            depth_compare: None,
        };
        let composite = composite_desc.build_key(device, shader, key);
        let stencil_pipeline = |compare, fs| {
            let face = wgpu::StencilFaceState {
                compare,
                ..Default::default()
            };
            crate::pipelines::PipelineDesc {
                fs,
                depth_compare: Some(wgpu::CompareFunction::Always),
                ..composite_desc
            }
            .build_key_with_stencil(
                device,
                shader,
                key,
                &[],
                wgpu::ColorWrites::COLOR,
                wgpu::StencilState {
                    front: face,
                    back: face,
                    read_mask: 255,
                    write_mask: 0,
                },
            )
        };
        Self {
            composite,
            outside_volume: stencil_pipeline(wgpu::CompareFunction::Equal, fs),
            inside_volume: stencil_pipeline(wgpu::CompareFunction::NotEqual, "fs_stencil"),
        }
    }
}

pub(crate) struct SunShadow {
    full: ShadowMap,
    /// The split cells' map ([`cell_map`]), made on the first such view.
    cell: std::sync::OnceLock<ShadowMap>,
    uniform: wgpu::Buffer,
    camera: wgpu::BindGroup,
    rigid: wgpu::RenderPipeline,
    mask: wgpu::RenderPipeline,
    /// The receiver pipelines into a one-sample frame, and into the 4-sample
    /// world target of MSAA (built on first use, [`SunShadow::receivers`]).
    receivers: Receivers,
    receivers_ms: std::sync::OnceLock<Receivers>,
    /// Into the HDR world (`hdr.rs`) at 1 and 4 samples, built on first use.
    receivers_hdr: [std::sync::OnceLock<Receivers>; 2],
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    composite_layout: wgpu::BindGroupLayout,
    compare: wgpu::Sampler,
    display_format: wgpu::TextureFormat,
    camera_layout: wgpu::BindGroupLayout,
    /// High's and Ultra's far maps and composite (`sun_cascades.rs`).
    pub(crate) cascades: crate::sun_cascades::CascadeState,
}

impl SunShadow {
    fn new(r: &Renderer) -> Self {
        let device = &r.device;
        let size = FULL_SIZE.min(device.limits().max_texture_dimension_2d);
        let full = ShadowMap::new(device, "sun shadow depth", size);
        let uniform = crate::resources::buffer(
            device,
            "sun shadow view",
            std::mem::size_of::<ShadowView>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sun shadows"),
            source: wgpu::ShaderSource::Wgsl(include_str!("sun_shadow.wgsl").into()),
        });
        let uniform_entry =
            bindings::uniform_layout(0, wgpu::ShaderStages::VERTEX_FRAGMENT, false, None);
        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sun shadow camera"),
            entries: &[uniform_entry],
        });
        let camera = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sun shadow camera"),
            layout: &camera_layout,
            entries: &[bindings::entire_buffer(0, &uniform)],
        });
        let caster_layout = |groups: &[&wgpu::BindGroupLayout]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("sun shadow caster"),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        let caster = |layout: &wgpu::PipelineLayout, vs, buffers: &[_], masked: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sun shadow caster"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers,
                    compilation_options: Default::default(),
                },
                fragment: masked.then_some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_mask"),
                    targets: &[],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: 0,
                        slope_scale: 1.5,
                        clamp: 0.0,
                    },
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let rigid_buffers = [Vertex::layout(), Instance::rigid_layout()];
        let rigid = caster(
            &caster_layout(&[&camera_layout]),
            "vs_rigid",
            &rigid_buffers,
            false,
        );
        let mask = caster(
            &caster_layout(&[&camera_layout, &r.texture_bgl]),
            "vs_rigid",
            &rigid_buffers,
            true,
        );
        let depth_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sun shadow receiver"),
            entries: &[
                uniform_entry,
                depth_entry(1),
                depth_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun shadow edge coverage"),
            compare: Some(wgpu::CompareFunction::LessEqual),
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let display_format = r.world.display.unwrap_or(r.format);
        let layout = caster_layout(&[&composite_layout]);
        let one = PassKey::single(device, display_format);
        let receivers = Receivers::build(device, &shader, &layout, one);
        Self {
            full,
            cell: std::sync::OnceLock::new(),
            uniform,
            camera,
            rigid,
            mask,
            receivers,
            receivers_ms: std::sync::OnceLock::new(),
            receivers_hdr: Default::default(),
            shader,
            layout,
            composite_layout,
            compare,
            display_format,
            camera_layout,
            cascades: Default::default(),
        }
    }

    pub(crate) fn view_bytes(&self) -> u64 {
        std::mem::size_of::<ShadowView>() as u64
    }

    pub(crate) fn camera_layout(&self) -> &wgpu::BindGroupLayout {
        &self.camera_layout
    }

    pub(crate) fn display_format(&self) -> wgpu::TextureFormat {
        self.display_format
    }

    pub(crate) fn uniform(&self) -> &wgpu::Buffer {
        &self.uniform
    }

    pub(crate) fn compare(&self) -> &wgpu::Sampler {
        &self.compare
    }

    /// The receiver pipelines for a colour target of `samples` samples
    /// (`msaa.rs`); the 4-sample set is built on first use.
    pub(crate) fn receivers(&self, device: &wgpu::Device, samples: u32) -> &Receivers {
        if samples == 1 {
            return &self.receivers;
        }
        self.receivers_ms.get_or_init(|| {
            let key = PassKey::single(device, self.display_format).with_samples(samples);
            Receivers::build(device, &self.shader, &self.layout, key)
        })
    }

    pub(crate) fn map_size(&self, cell: bool) -> u32 {
        if cell {
            CELL_SIZE.min(self.full.size)
        } else {
            self.full.size
        }
    }

    fn map(&self, device: &wgpu::Device, cell: bool) -> &ShadowMap {
        if cell {
            self.cell.get_or_init(|| {
                ShadowMap::new(device, "sun shadow depth (split cell)", self.map_size(true))
            })
        } else {
            &self.full
        }
    }

    /// The light's clip for a view at `eye`, snapped to the texels of the map it draws:
    /// the split cells' map when `cell` ([`cell_map`]), else the full one.
    pub fn light_clip(&self, eye: Vec3, direction: Vec3, cell: bool) -> Mat4 {
        crate::sun_cascades::light_clip(
            eye,
            direction,
            self.map_size(cell),
            HALF_SPAN,
            LIGHT_DEPTH,
            LIGHT_DEPTH * 0.75,
        )
    }

    pub fn prepare(&self, r: &Renderer, light_clip: Mat4, view_proj: Mat4, eye: Vec3, time: f32) {
        // The HDR world blends in linear light, as an sRGB target does.
        let linear = r.world.key.color == crate::tonemap::HDR_FORMAT;
        let opacity = if self.display_format.is_srgb() || linear {
            1.0 - SHADOW_TRANSMITTANCE.powf(2.2)
        } else {
            1.0 - SHADOW_TRANSMITTANCE
        };
        let view = ShadowView {
            light_clip: light_clip.to_cols_array_2d(),
            world_from_clip: view_proj.inverse().to_cols_array_2d(),
            eye_and_time: eye.extend(time).to_array(),
            params: [FADE_START, FADE_END, RECEIVER_BIAS / LIGHT_DEPTH, opacity],
        };
        r.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&view));
    }

    pub fn draw_casters(
        &self,
        r: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        draws: &[DrawCmd],
        casters: &[usize],
        first_instance: usize,
        cell: bool,
    ) -> u32 {
        let map = &self.map(&r.device, cell).depth;
        self.draw_into(
            r,
            encoder,
            map,
            &self.camera,
            draws,
            casters,
            first_instance,
        )
    }

    /// Draw `casters` (sorted by [`caster_key`], their instances from
    /// `first_instance`) into `map`, seen through `camera`'s light clip.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_into(
        &self,
        r: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        map: &wgpu::TextureView,
        camera: &wgpu::BindGroup,
        draws: &[DrawCmd],
        casters: &[usize],
        first_instance: usize,
    ) -> u32 {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun shadow depth"),
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: map,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        let mut draw_calls = 0;
        pass.set_bind_group(0, camera, &[]);
        pass.set_vertex_buffer(1, r.instance_buf.slice(..));
        let key = |i: usize| caster_key(&draws[i]);
        let mut first = 0;
        let mut last_masked = None;
        for run in casters.chunk_by(|a, b| key(*a) == key(*b)) {
            let (masked, mesh, _) = key(run[0]);
            if last_masked != Some(masked) {
                pass.set_pipeline(if masked { &self.mask } else { &self.rigid });
                last_masked = Some(masked);
            }
            if masked {
                pass.set_bind_group(1, r.tex_bg(draws[run[0]].texture), &[]);
            }
            let from = (first_instance + first) as u32;
            first += run.len();
            draw_mesh(
                &mut pass,
                &r.meshes[mesh as usize],
                from..(first_instance + first) as u32,
            );
            draw_calls += 1;
        }
        draw_calls
    }

    pub fn composite(
        &self,
        r: &Renderer,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::Texture,
        depth_view: &wgpu::TextureView,
        sampled_depth: &wgpu::TextureView,
        cell: bool,
    ) -> u32 {
        let stencil = !r.shadows.is_empty();
        let samples = frame.sample_count();
        let kit = self.cascades.kit();
        // The HDR world has no display view and blends in linear light.
        let hdr = frame.format() == crate::tonemap::HDR_FORMAT;
        let receivers = match (kit, hdr) {
            (Some(k), false) => k.receivers(&r.device, self, samples),
            (None, false) => self.receivers(&r.device, samples),
            (Some(k), true) => k.receivers_hdr(&r.device, samples),
            (None, true) => self.receivers_hdr[usize::from(samples > 1)].get_or_init(|| {
                let key = PassKey::single(&r.device, frame.format()).with_samples(samples);
                Receivers::build(&r.device, &self.shader, &self.layout, key)
            }),
        };
        let scene_depth = sampled_depth
            .texture()
            .create_view(&wgpu::TextureViewDescriptor {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            });
        let near = &self.map(&r.device, cell).depth;
        let cascaded = self.cascades.group(&r.device, self, &scene_depth, near);
        let group = cascaded.unwrap_or_else(|| {
            r.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sun shadow receiver"),
                layout: &self.composite_layout,
                entries: &[
                    bindings::entire_buffer(0, &self.uniform),
                    bindings::texture_view(1, &scene_depth),
                    bindings::texture_view(2, near),
                    bindings::sampler(3, &self.compare),
                ],
            })
        });
        let display = frame.create_view(&wgpu::TextureViewDescriptor {
            format: Some(if hdr {
                frame.format()
            } else {
                self.display_format
            }),
            ..Default::default()
        });
        if stencil {
            let view = frame.create_view(&Default::default());
            r.shadows.write_stencil(encoder, &view, depth_view);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun shadow composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &display,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: stencil.then_some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: None,
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &group, &[]);
        if stencil {
            pass.set_stencil_reference(0);
            pass.set_pipeline(&receivers.outside_volume);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&receivers.inside_volume);
        } else {
            pass.set_pipeline(&receivers.composite);
        }
        pass.draw(0..3, 0..1);
        if stencil {
            3
        } else {
            1
        }
    }
}

impl Renderer {
    /// Use hard directional shadows in place of the authored vehicle volume pass.
    pub fn set_sun_shadows(&mut self, enabled: bool) {
        // Off where the composite cannot load the scene depth (OpenGL).
        let enabled = enabled && self.depth_load_ok;
        if self.sun_shadow.is_some() != enabled {
            self.sun_shadow = enabled.then(|| SunShadow::new(self));
            // Under MSAA, build the 4-sample receivers now, not mid-frame.
            if let (Some(s), true) = (&self.sun_shadow, self.msaa.is_some()) {
                s.receivers(&self.device, 4);
            }
            // And the cascade kit, when the look already asks for it.
            self.prepare_cascades();
        }
    }

    pub fn sun_shadows_enabled(&self) -> bool {
        self.sun_shadow.is_some() && self.lighting.sun_dir.try_normalize().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::cell_map;

    #[test]
    fn only_quarter_cells_draw_the_cell_map() {
        // A 3840x2161 window (the couch TV at scale 1.70), split as `split_layout::cells`
        // lays it out with its 2-pixel border.
        let window = (3840, 2161);
        assert!(!cell_map([0, 0, 3840, 2161], window), "one view");
        assert!(
            !cell_map([0, 0, 1919, 2161], window),
            "two views side by side"
        );
        assert!(
            !cell_map([0, 0, 3840, 1079], window),
            "two views one over the other"
        );
        // Three and four views are the 2x2 grid's cells.
        assert!(cell_map([0, 0, 1919, 1079], window), "a 2x2 cell");
        assert!(
            cell_map([1921, 1081, 1919, 1079], window),
            "the last 2x2 cell"
        );
        // An even half, no border, still qualifies; one pixel more does not.
        assert!(cell_map([0, 0, 1920, 1080], (3840, 2160)));
        assert!(!cell_map([0, 0, 1921, 1080], (3840, 2160)));
    }
}
