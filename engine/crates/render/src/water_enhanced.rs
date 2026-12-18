//! Enhanced water (issue #198, High and Ultra, `Look::water`).
//!
//! - Where the map has the normal-mapped water with the PC planar
//!   reflection (`water_reflect.rs`), the reflection target is the view's
//!   full size instead of half.
//! - The reflection's weight follows Schlick's Fresnel from the view angle
//!   (base reflectance [`F0`]) inside the map's authored Fresnel band; flat
//!   water (PS2 and Xbox bakes without the reflection) weights its authored
//!   specular colour the same way.
//! - A soft shoreline: the surface's alpha rises over the first [`SHORE_M`]
//!   metres of water depth under it.
//! - Depth absorption: what is seen through the water fades over the path
//!   through it ([`ABSORB_M`]) toward the map's own water fog colour where
//!   it authors one (`Lighting::water_fog`), else toward the water's own
//!   colour: the flat water grows opaque, and the PC reflection path, which
//!   has no colour of its own, absorbs nothing. Never toward the world's
//!   distance fog: that colour is authored for a kilometre away, and BF1
//!   Kashyyyk 2's is pure red (255, 0, 0 from 1000 m), which turned its
//!   whole sea red. A map with no fog at all absorbs nothing, as before.
//!
//! The water depth comes from the scene depth, copied into an R32Float
//! target by one full-screen pass just before the first water run (the
//! water writes depth, so it cannot read the attachment it draws into).
//! Under 4x MSAA the copy reads the two samples mirrored about the pixel
//! centre (their mean, or the nearer at an edge). A pixel with nothing drawn
//! behind the surface (a cleared depth), and every pixel seen from under the
//! surface, keep the Classic look.
//!
//! The Classic entry points and pipelines are untouched; Enhanced draws
//! through its own (`water_enhanced.wgsl`), so Medium draws as before. The
//! map's colours, speckle and fog stay inputs; Enhanced does not change them.
//! An ocean's foam layer is a second draw of the same surface; it draws
//! with absorption off (`Renderer::set_water_foam`), so what lies behind
//! the water is absorbed once.
//!
//! Off on OpenGL (one line, Classic from then on): the depth copy loads a
//! depth texture, which the GL path has not been checked with here.
//!
//! Cost: one full-screen copy per view that draws water, the depth load and
//! a few ALU per water pixel, and a reflection pass at four times the pixels
//! on maps with the PC reflection.

use crate::bindings;
use crate::look::Water;
use crate::pass_key::PassKey;
use crate::pipelines::PipelineDesc;
use crate::Renderer;
use glam::Mat4;

/// Base reflectance at normal incidence: water against air, n = 1.33,
/// ((n - 1) / (n + 1))^2. OURS, PROVISIONAL, measure: High against Medium
/// water at a steep and a grazing view on bf2_nab2 (PC reflection) and
/// bf2_dag1 (flat), captured with OPENBF_FRAMEAB=tier:high~water:classic.
pub(crate) const F0: f32 = 0.02;

/// Water depth (m) over which the surface fades in from the shoreline.
/// OURS, PROVISIONAL, measure: a capture of a shoreline at High against
/// Medium on bf1_nab2 and bf2_kam1 (the line should soften, not vanish).
pub(crate) const SHORE_M: f32 = 0.5;

/// Path length (m) through the water over which the light from behind falls
/// to 1/e. OURS, PROVISIONAL, measure: captures of deep and shallow water
/// at High against Medium on bf2_nab2 and bf2_kam1, judged by the maintainer.
pub(crate) const ABSORB_M: f32 = 8.0;

/// Schlick's Fresnel term: `f0` at normal incidence (`cos_v` 1), rising to 1
/// at grazing (`cos_v` 0). The shader's `hi_schlick` is the same law.
#[cfg(test)]
fn schlick(f0: f32, cos_v: f32) -> f32 {
    let m = 1.0 - cos_v.clamp(0.0, 1.0);
    f0 + (1.0 - f0) * m.powi(5)
}

/// The shader's `WaterHi`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    depth: [f32; 4],
    fresnel: [f32; 4],
    /// rgb: the water fog colour to absorb toward; w: 1 with one, 0 without.
    absorb: [f32; 4],
}

/// The params for a view; `absorb` false for a layer drawn over the water
/// (the foam), which must not absorb the scene a second time. `water_fog`
/// is the map's own water fog colour, if it authors one.
fn params(view_proj: Mat4, absorb: bool, water_fog: Option<[f32; 3]>) -> Params {
    let [k, b] = crate::energy_dome::depth_to_w(view_proj);
    let rate = if absorb { 1.0 / ABSORB_M } else { 0.0 };
    let [r, g, bl] = water_fog.unwrap_or([0.0; 3]);
    Params {
        depth: [k, b, 1.0 / SHORE_M, rate],
        fresnel: [F0, 0.0, 0.0, 0.0],
        absorb: [r, g, bl, f32::from(u8::from(water_fog.is_some()))],
    }
}

/// The scene depth copy for one view size.
struct DepthTarget {
    size: [u32; 2],
    view: wgpu::TextureView,
    /// The flat-water groups over it (group 2): the base, and a layer over
    /// it (no absorption).
    flat: [wgpu::BindGroup; 2],
}

pub(crate) struct State {
    shader: wgpu::ShaderModule,
    flat_bgl: wgpu::BindGroupLayout,
    normal_bgl: wgpu::BindGroupLayout,
    flat_layout: wgpu::PipelineLayout,
    normal_layout: wgpu::PipelineLayout,
    copy_bgl: [wgpu::BindGroupLayout; 2],
    /// The depth copy from a 1-sample and a 4-sample depth.
    copy: [wgpu::RenderPipeline; 2],
    /// The base's params and the layer-over's.
    params: [wgpu::Buffer; 2],
    /// Flat-water pipelines by (key, display format, far cull on).
    flat: Vec<(
        PassKey,
        Option<wgpu::TextureFormat>,
        bool,
        wgpu::RenderPipeline,
    )>,
    /// Normal-mapped pipelines by sample count and target format.
    normal: Vec<((u32, wgpu::TextureFormat), wgpu::RenderPipeline)>,
    targets: Vec<DepthTarget>,
}

const COPY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

fn depth_entry(binding: u32, multisampled: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled,
        },
        count: None,
    }
}

impl State {
    fn new(r: &Renderer) -> Self {
        let device = &r.device;
        let hi = |binding| {
            [
                bindings::texture_layout(binding, false),
                bindings::uniform_layout(binding + 1, wgpu::ShaderStages::FRAGMENT, false, None),
            ]
        };
        let flat_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water hi flat layout"),
            entries: &hi(6),
        });
        let [d, u] = hi(6);
        let normal_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water hi normal layout"),
            entries: &[
                bindings::texture_layout(3, true),
                bindings::texture_layout(4, true),
                bindings::sampler_layout(5),
                d,
                u,
            ],
        });
        let layout = |label, groups: &[&wgpu::BindGroupLayout]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        let (g, t) = (&r.globals_bgl_soft, &r.texture_bgl);
        let flat_layout = layout("water hi flat pipeline layout", &[g, t, &flat_bgl]);
        let normal_layout = layout(
            "water hi normal pipeline layout",
            &[g, t, &r.palette_bgl, &normal_bgl],
        );
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("water hi shader"),
                source: wgpu::ShaderSource::Wgsl(
                    crate::world_wgsl::world_wgsl!("water_normal.wgsl", "water_enhanced.wgsl")
                        .into(),
                ),
            },
        );
        let copy_shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("water depth copy shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("water_depth_copy.wgsl").into()),
            },
        );
        let copy_bgl = [(0, false), (1, true)].map(|(binding, ms)| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("water depth copy layout"),
                entries: &[depth_entry(binding, ms)],
            })
        });
        let copy = [0, 1].map(|i| {
            let pl = layout("water depth copy pipeline layout", &[&copy_bgl[i]]);
            crate::made::render_pipeline(
                device,
                &wgpu::RenderPipelineDescriptor {
                    label: Some("water depth copy"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &copy_shader,
                        entry_point: Some("vs_hi_copy"),
                        buffers: &[],
                        compilation_options: Default::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &copy_shader,
                        entry_point: Some(["fs_hi_copy", "fs_hi_copy_ms"][i]),
                        targets: &[Some(COPY_FORMAT.into())],
                        compilation_options: Default::default(),
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview: None,
                    cache: None,
                },
            )
        });
        let params = ["water hi params", "water hi over params"].map(|label| {
            crate::resources::buffer(
                device,
                label,
                std::mem::size_of::<Params>() as u64,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            )
        });
        Self {
            shader,
            flat_bgl,
            normal_bgl,
            flat_layout,
            normal_layout,
            copy_bgl,
            copy,
            params,
            flat: Vec::new(),
            normal: Vec::new(),
            targets: Vec::new(),
        }
    }

    /// The flat-water pipeline for a map pass of `key` drawing through
    /// `display` (or linear): the Classic water pipeline's state. Without
    /// `culls` the shader's far cull is compiled out, as in Classic's
    /// no-discard twin, for a run that cannot discard (keeps early depth).
    fn flat_pipe(
        &mut self,
        device: &wgpu::Device,
        key: PassKey,
        display: Option<wgpu::TextureFormat>,
        culls: bool,
    ) -> wgpu::RenderPipeline {
        if let Some(p) = self
            .flat
            .iter()
            .find(|p| p.0 == key && p.1 == display && p.2 == culls)
        {
            return p.3.clone();
        }
        let vb = [
            crate::Vertex::layout(),
            crate::mesh::Instance::rigid_layout(),
        ];
        let fs = match display {
            Some(_) => "fs_water_hi_display",
            None => "fs_water_hi",
        };
        let desc = PipelineDesc {
            fs,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..PipelineDesc::world("map water hi pipeline", &self.flat_layout, &vb)
        };
        let pass = key
            .with_color(display.unwrap_or(key.color))
            .with_pixel_lights(false);
        let pipe = match culls {
            true => desc.build_key(device, &self.shader, pass),
            false => desc.build_key_with(device, &self.shader, pass, &[("CULLS", 0.0)]),
        };
        self.flat.push((key, display, culls, pipe.clone()));
        pipe
    }

    /// The normal-mapped pipeline at `samples`: `water_reflect`'s surface
    /// state with the Enhanced entry point.
    fn normal_pipe(
        &mut self,
        device: &wgpu::Device,
        samples: u32,
        (format, display): (wgpu::TextureFormat, bool),
    ) -> wgpu::RenderPipeline {
        if let Some(p) = self.normal.iter().find(|p| p.0 == (samples, format)) {
            return p.1.clone();
        }
        let vb = [
            crate::Vertex::layout(),
            crate::mesh::Instance::rigid_layout(),
        ];
        let fs = match display {
            true => "fs_water_normal_hi_display",
            false => "fs_water_normal_hi",
        };
        // Into the HDR world the shader keeps light above white (`hdr.rs`).
        let key = PassKey::single(device, format)
            .with_samples(samples)
            .with_hdr(format == crate::tonemap::HDR_FORMAT);
        let pipe = PipelineDesc {
            label: "map water normal hi pipeline",
            layout: &self.normal_layout,
            vs: "vs_main",
            buffers: &vb,
            fs,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: true,
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        }
        .build_key(device, &self.shader, key);
        self.normal.push(((samples, format), pipe.clone()));
        pipe
    }

    fn target(&mut self, device: &wgpu::Device, size: [u32; 2]) -> &DepthTarget {
        if !crate::resources::touch_cached(&mut self.targets, |t| t.size == size) {
            let tex = crate::resources::texture_2d(
                device,
                "water scene depth copy",
                size,
                COPY_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                &[],
            );
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let flat = [0, 1].map(|i| {
                crate::made::bind_group(
                    device,
                    &wgpu::BindGroupDescriptor {
                        label: Some("water hi flat group"),
                        layout: &self.flat_bgl,
                        entries: &[
                            bindings::texture_view(6, &view),
                            bindings::entire_buffer(7, &self.params[i]),
                        ],
                    },
                )
            });
            crate::resources::push_cached(&mut self.targets, DepthTarget { size, view, flat });
        }
        self.targets.last().expect("just cached")
    }
}

/// What one view needs to draw Enhanced water.
pub(crate) struct Frame {
    depth: wgpu::TextureView,
    /// The flat-water groups: the base, and the layer over it.
    flat_group: [wgpu::BindGroup; 2],
    /// The flat-water pipelines without and with the far cull, each at 1
    /// sample and at the map key's samples.
    flat: [[wgpu::RenderPipeline; 2]; 2],
    /// The normal-mapped pipelines (same order) and their group, on a map
    /// with the PC reflection.
    normal: Option<([wgpu::RenderPipeline; 2], wgpu::BindGroup)>,
    copied: bool,
}

impl Frame {
    /// The flat-water pipeline for a pass of `samples`, with the far cull
    /// when the run `may_discard`.
    pub fn flat(&self, samples: u32, may_discard: bool) -> &wgpu::RenderPipeline {
        &self.flat[usize::from(may_discard)][usize::from(samples > 1)]
    }

    /// The flat-water group for a draw: `over` for the layer drawn over the
    /// water (no absorption).
    pub fn flat_group(&self, over: bool) -> &wgpu::BindGroup {
        &self.flat_group[usize::from(over)]
    }

    /// The normal-mapped pipeline for a pass of `samples` and its group.
    pub fn normal(&self, samples: u32) -> Option<(&wgpu::RenderPipeline, &wgpu::BindGroup)> {
        self.normal
            .as_ref()
            .map(|(p, g)| (&p[usize::from(samples > 1)], g))
    }
}

/// Why Enhanced water cannot draw on an adapter, or none.
fn refusal(backend: wgpu::Backend) -> Option<&'static str> {
    (backend == wgpu::Backend::Gl).then_some("OpenGL: the scene depth copy is unchecked")
}

impl Renderer {
    /// How the water draws: the look's, or Classic where Enhanced cannot.
    pub fn water(&self) -> Water {
        match self.look.water {
            Water::Enhanced
                if !self.water_hi_refused && refusal(self.adapter_info.backend).is_none() =>
            {
                Water::Enhanced
            }
            _ => Water::Classic,
        }
    }

    /// Name the texture of the ocean's foam layer, the second draw of the
    /// water surface (`None` on a map without one; cleared with the scene).
    /// Enhanced water draws it without absorption, so the scene behind the
    /// water is absorbed once, by the base draw.
    pub fn set_water_foam(&mut self, texture: Option<crate::TextureHandle>) {
        self.water_foam = texture;
    }

    /// Whether a water draw of `texture` is the foam layer.
    pub(crate) fn is_water_foam(&self, texture: Option<crate::TextureHandle>) -> bool {
        texture.is_some() && texture == self.water_foam
    }

    /// The size of the reflection target the last frame drew into, if it
    /// drew one (tests read it).
    pub fn water_reflect_size(&self) -> Option<[u32; 2]> {
        self.water_reflect.last_reflect_size
    }

    /// Build Enhanced water's pipelines ahead of the first frame that draws
    /// it (from `set_look`): both sample counts the governor may switch
    /// between. A build that fails turns it off, said once.
    pub(crate) fn prepare_water(&mut self) {
        if self.look.water != Water::Enhanced || self.water_hi_refused {
            return;
        }
        if let Some(why) = refusal(self.adapter_info.backend) {
            eprintln!("render: enhanced water is off ({why}); the water draws Classic");
            self.water_hi_refused = true;
            return;
        }
        let key = self.map_key().with_ao(false);
        let display = self.world.display;
        let surface = self.water_reflect.surface_target();
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut state = self.water_hi.take().unwrap_or_else(|| State::new(self));
        for samples in [key.samples, 1] {
            for culls in [false, true] {
                state.flat_pipe(&self.device, key.with_samples(samples), display, culls);
            }
            state.normal_pipe(&self.device, samples, surface);
        }
        self.water_hi = Some(state);
        if let Some(e) = pollster::block_on(self.device.pop_error_scope()) {
            eprintln!("render: enhanced water is off (pipelines: {e}); the water draws Classic");
            self.water_hi_refused = true;
        }
    }

    /// This view's Enhanced water, when the look draws it and `water` (the
    /// view has a water draw): its params written, the depth target ready.
    /// `reflect` is the PC reflection's targets on a map with one.
    pub(crate) fn water_hi_frame(
        &mut self,
        water: bool,
        view_proj: Mat4,
        size: [u32; 2],
        reflect: Option<&crate::water_reflect::WaterTargets>,
    ) -> Option<Frame> {
        if !water || self.water() != Water::Enhanced {
            return None;
        }
        let key = self.map_key().with_ao(false);
        let display = self.world.display;
        let surface = match self.world.key.hdr {
            true => (crate::tonemap::HDR_FORMAT, false),
            false => self.water_reflect.surface_target(),
        };
        let mut state = self.water_hi.take().unwrap_or_else(|| State::new(self));
        let both = [1, key.samples];
        let flat = [false, true].map(|culls| {
            both.map(|n| state.flat_pipe(&self.device, key.with_samples(n), display, culls))
        });
        let normal = reflect.map(|_| both.map(|n| state.normal_pipe(&self.device, n, surface)));
        // The water fog as the frame's globals take it (a lightning flash's
        // lighting when one is on), but never the world fog in its place.
        let lighting = self.lightning.map_or(self.lighting, |(l, _)| l);
        let water_fog = lighting.water_fog.map(|f| f.color);
        for (buf, absorb) in state.params.iter().zip([true, false]) {
            let p = params(view_proj, absorb, water_fog);
            self.queue.write_buffer(buf, 0, bytemuck::bytes_of(&p));
        }
        let t = state.target(&self.device, size);
        let (depth, flat_group) = (t.view.clone(), t.flat.clone());
        let normal = normal.zip(reflect).map(|(pipe, wt)| {
            let group = crate::made::bind_group(
                &self.device,
                &wgpu::BindGroupDescriptor {
                    label: Some("water hi normal group"),
                    layout: &state.normal_bgl,
                    entries: &[
                        bindings::texture_view(3, &wt.scene_view),
                        bindings::texture_view(4, &wt.reflect_sample_view),
                        bindings::sampler(5, self.water_reflect.sampler()),
                        bindings::texture_view(6, &depth),
                        bindings::entire_buffer(7, &state.params[0]),
                    ],
                },
            );
            (pipe, group)
        });
        self.water_hi = Some(state);
        Some(Frame {
            depth,
            flat_group,
            flat,
            normal,
            copied: false,
        })
    }

    /// Copy the scene depth `depth` (the map pass's attachment, 1 or 4
    /// samples) into the frame's target, once per view: true when it copied
    /// now. The pass drawing into `depth` must have ended.
    pub(crate) fn water_hi_copy(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &mut Frame,
        depth: &wgpu::TextureView,
    ) -> bool {
        let Some(state) = self.water_hi.as_ref().filter(|_| !frame.copied) else {
            return false;
        };
        frame.copied = true;
        let texture = depth.texture();
        let i = usize::from(texture.sample_count() > 1);
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("water scene depth"),
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let group = crate::made::bind_group(
            &self.device,
            &wgpu::BindGroupDescriptor {
                label: Some("water depth copy group"),
                layout: &state.copy_bgl[i],
                entries: &[bindings::texture_view(i as u32, &view)],
            },
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water depth copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &frame.depth,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&state.copy[i]);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        true
    }

    /// Whether this view still has to copy the depth before its first water
    /// run.
    pub(crate) fn water_hi_needs_copy(frame: Option<&Frame>) -> bool {
        frame.is_some_and(|f| !f.copied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schlick_is_f0_head_on_and_rises_to_one_at_grazing() {
        assert_eq!(schlick(F0, 1.0), F0, "base reflectance at normal incidence");
        assert_eq!(schlick(F0, 0.0), 1.0, "total at grazing");
        assert_eq!(schlick(0.5, 1.0), 0.5);
        // Monotonic: falls as the view turns toward the normal.
        let samples: Vec<f32> = (0..=1000).map(|i| schlick(F0, i as f32 / 1000.0)).collect();
        assert!(samples.windows(2).all(|w| w[1] <= w[0]), "monotonic");
        assert!(samples.windows(2).any(|w| w[1] < w[0]));
        // Held to 0..1 outside the range.
        assert_eq!(schlick(F0, 2.0), F0);
        assert_eq!(schlick(F0, -1.0), 1.0);
    }

    #[test]
    fn opengl_draws_classic_water() {
        assert!(refusal(wgpu::Backend::Gl).is_some());
        assert!(refusal(wgpu::Backend::Vulkan).is_none());
        assert!(refusal(wgpu::Backend::Metal).is_none());
        assert!(refusal(wgpu::Backend::Dx12).is_none());
    }
}
