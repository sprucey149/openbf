//! Screen-space ambient occlusion on High and Ultra (issue #198 step 6,
//! `Look::ao`, `analysis/plan/GRAPHICS_TIERS.md` sections 4 and 5).
//!
//! It darkens only the ambient light of dynamically lit pixels (the Lit and
//! Character paths: soldiers, vehicles, unbaked props): never baked vertex
//! light, the terrain's baked light, the sun, Light2 or the point lights.
//!
//! How (the renderer is forward and has no normal buffer):
//! - After the blend pass (and the MSAA depth resolve) a pass reads the
//!   view's depth, rebuilds each pixel's normal from it and finds the
//!   occlusion at half the world's size (Half) or full size (Full), then a
//!   depth-aware blur across and down (`ssao.wgsl`). The result, with the
//!   view depth it was found at, is the view's history.
//! - The NEXT frame's lit draws read it (`shader_ao.wgsl`): each pixel looks
//!   up where its world point was in that frame (the history's
//!   view-projection), takes the 2x2 texels around it whose depth matches
//!   (the upsample) and takes that share of its ambient term off. A history
//!   texel of another surface (a moving soldier's new edge) is left out, so
//!   such a pixel takes no occlusion for a frame rather than a wrong one.
//! - So the occlusion is one frame old, reprojected. A depth prepass of the
//!   lit draws would make it current, but it needs the scenery's depth too
//!   (a second draw of the whole opaque list, main-thread CPU the couch PC
//!   does not have); a composite after the world cannot tell the ambient
//!   share of a pixel from its baked or sun light. Picked 2026-12-16.
//! - The world reads the history through the globals group (bindings 2 and
//!   3); a look without AO binds a blank texel and its pipelines never read
//!   it (the shader's `AO` constant is false), so Medium draws as before.
//!   Each view (a split view each) keeps its history and a globals group
//!   that binds it, swapped in before its map pass: no copy. The pass
//!   writes the history again after the map pass has read it.
//! - Off on OpenGL (its programs ignore the AO constant, as for HDR) and
//!   where shaders cannot load depth texels. Said once.
//!
//! Cost: the pass (taps per AO texel: 5 depth loads for the normal and
//! one per sample, then 9 + 9 for the blur) and one 2x2 history read per
//! lit pixel. The issue #198 card has the measured numbers.

use crate::{bindings, pipelines::PipelineDesc, Ao, Renderer};
use glam::{Mat4, Vec3};

/// The history and scratch format: r the occlusion, g the view depth.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The occlusion's reach in metres. OURS, PROVISIONAL, measure: by eye at
/// High on a soldier against a wall and a vehicle on the ground (bf2_kas2,
/// bf1_hot1), against 0.5 and 1.2.
pub const RADIUS_M: f32 = 0.75;

/// The occlusion's scale (2 is the Alchemy-style sum's usual weight).
/// OURS, PROVISIONAL, measure: by eye at High, as RADIUS_M.
pub const STRENGTH: f32 = 2.0;

/// Samples per AO texel at Half and at Full. OURS, PROVISIONAL, measure:
/// the ssao GPU section with OPENBF_FRAMEAB=tier:high,tier:high~ao:off and
/// tier:ultra~ao:half on the couch PC, and the noise left after the blur.
pub const HALF_SAMPLES: u32 = 8;
pub const FULL_SAMPLES: u32 = 16;

/// A split view's histories kept at most (four views).
const MAX_HISTORIES: usize = 4;

/// Views after which a history is too old to read: two frames of four
/// views (the bench alternates looks frame by frame).
const STALE_AFTER: u64 = 2 * MAX_HISTORIES as u64;

/// Full-size pixels per AO texel and samples, for an AO look; None at Off.
pub fn shape(ao: Ao) -> Option<(u32, u32)> {
    match ao {
        Ao::Off => None,
        Ao::Half => Some((2, HALF_SAMPLES)),
        Ao::Full => Some((1, FULL_SAMPLES)),
    }
}

/// The AO texture's size for a `world` of `scale` pixels per texel.
fn ao_size(world: [u32; 2], scale: u32) -> [u32; 2] {
    world.map(|s| s.div_ceil(scale).max(1))
}

/// Why an adapter draws no AO, or none.
pub(crate) fn refusal(gl: bool, depth_load: bool) -> Option<&'static str> {
    if gl {
        Some("OpenGL: its shader programs ignore the AO constant")
    } else if !depth_load {
        Some("this adapter cannot load depth texels")
    } else {
        None
    }
}

/// The pass's uniform (`ssao.wgsl` `AoParams`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    view_proj: [[f32; 4]; 4],
    world_from_clip: [[f32; 4]; 4],
    eye: [f32; 4],
    depth: [f32; 4],
    shape: [f32; 4],
}

fn params(view_proj: Mat4, eye: Vec3, full_height: u32, scale: u32, samples: u32) -> Params {
    let [k, b] = crate::energy_dome::depth_to_w(view_proj);
    // Clip y is the projection's y scale times view y, so row 1's length is
    // that scale; half the height in pixels per unit of NDC.
    let y_scale = view_proj.row(1).truncate().length();
    Params {
        view_proj: view_proj.to_cols_array_2d(),
        world_from_clip: view_proj.inverse().to_cols_array_2d(),
        eye: eye.extend(RADIUS_M).to_array(),
        depth: [k, b, y_scale * full_height as f32 * 0.5, STRENGTH],
        shape: [scale as f32, samples as f32, 0.0, 0.0],
    }
}

/// The world shader's view of the history (`shader_base.wgsl` `AoView`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct AoView {
    prev_view_proj: [[f32; 4]; 4],
    size: [f32; 4],
}

pub(crate) const AO_VIEW_BYTES: u64 = std::mem::size_of::<AoView>() as u64;

fn ao_texture(device: &wgpu::Device, label: &str, size: [u32; 2]) -> wgpu::Texture {
    crate::resources::texture_2d(
        device,
        label,
        size,
        FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        &[],
    )
}

/// The blank history a look without AO binds, and the world's AO uniform
/// (zeros: no history).
pub(crate) fn blank(device: &wgpu::Device) -> (wgpu::TextureView, wgpu::Buffer) {
    let view = ao_texture(device, "ao blank", [1, 1]).create_view(&Default::default());
    let buf = crate::resources::buffer(
        device,
        "ao view",
        AO_VIEW_BYTES,
        wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    );
    (view, buf)
}

/// The globals group's layout entries for the history (bindings 2 and 3).
pub(crate) fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        bindings::texture_layout(2, false),
        bindings::uniform_layout(3, wgpu::ShaderStages::FRAGMENT, false, None),
    ]
}

/// A globals group: the view's globals and lights, the history `ao` and
/// the AO uniform.
pub(crate) fn globals_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    points: &wgpu::Buffer,
    ao: &wgpu::TextureView,
    ao_view: &wgpu::Buffer,
) -> wgpu::BindGroup {
    crate::made::bind_group(
        device,
        &wgpu::BindGroupDescriptor {
            label: Some("globals bg"),
            layout,
            entries: &[
                bindings::entire_buffer(0, globals),
                bindings::entire_buffer(1, points),
                bindings::texture_view(2, ao),
                bindings::entire_buffer(3, ao_view),
            ],
        },
    )
}

/// One view's last occlusion.
struct History {
    /// The split view's rectangle; None for a lone view.
    key: Option<[u32; 4]>,
    texture: wgpu::Texture,
    /// The globals group that binds `texture` (made in [`begin`]).
    globals: Option<wgpu::BindGroup>,
    view_proj: Mat4,
    /// It holds a frame.
    valid: bool,
    /// The view count (`SsaoState::tick`) it was written at.
    written: u64,
}

/// The pass's two scratch textures for one AO size, and its groups for
/// one depth texture: [depth and `middle`, depth and `scratch`].
struct Shared {
    size: [u32; 2],
    middle: wgpu::Texture,
    scratch: wgpu::Texture,
    groups: Option<(wgpu::Texture, [wgpu::BindGroup; 2])>,
}

/// The pass's pipelines, uniform and textures.
pub(crate) struct SsaoState {
    ao: wgpu::RenderPipeline,
    blur_x: wgpu::RenderPipeline,
    blur_y: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    shared: Option<Shared>,
    histories: Vec<History>,
    /// The history of the view being drawn (`ssao_begin`).
    current: Option<usize>,
    /// Views drawn, with AO or without: a history older than
    /// [`STALE_AFTER`] views is not read (AO was off meanwhile).
    tick: u64,
}

impl SsaoState {
    fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssao layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                bindings::uniform_layout(1, wgpu::ShaderStages::FRAGMENT, false, None),
                bindings::texture_layout(2, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ssao"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("ssao"),
                source: wgpu::ShaderSource::Wgsl(include_str!("ssao.wgsl").into()),
            },
        );
        let build = |label, fs| {
            PipelineDesc {
                label,
                layout: &pipeline_layout,
                vs: "vs_ao",
                buffers: &[],
                fs,
                blend: None,
                depth_write: false,
                depth_compare: None,
            }
            .build_with_stencil(
                device,
                &shader,
                FORMAT,
                &[],
                wgpu::ColorWrites::ALL,
                wgpu::StencilState::default(),
            )
        };
        Self {
            ao: build("ssao", "fs_ao"),
            blur_x: build("ssao blur across", "fs_blur_x"),
            blur_y: build("ssao blur down", "fs_blur_y"),
            layout,
            params: crate::resources::buffer(
                device,
                "ssao params",
                std::mem::size_of::<Params>() as u64,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            shared: None,
            histories: Vec::new(),
            current: None,
            tick: 0,
        }
    }

    /// The history of view `key` at `size`, made (empty) or remade when its
    /// size changed; the most recent last.
    fn history(&mut self, device: &wgpu::Device, key: Option<[u32; 4]>, size: [u32; 2]) -> usize {
        if let Some(i) = self.histories.iter().position(|h| h.key == key) {
            let h = self.histories.remove(i);
            if [h.texture.width(), h.texture.height()] == size {
                self.histories.push(h);
                return self.histories.len() - 1;
            }
        }
        if self.histories.len() >= MAX_HISTORIES {
            self.histories.remove(0);
        }
        self.histories.push(History {
            key,
            texture: ao_texture(device, "ao history", size),
            globals: None,
            view_proj: Mat4::IDENTITY,
            valid: false,
            written: 0,
        });
        self.histories.len() - 1
    }

    fn group(
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        device: &wgpu::Device,
        depth: &wgpu::TextureView,
        src: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("ssao group"),
                layout,
                entries: &[
                    bindings::texture_view(0, depth),
                    bindings::entire_buffer(1, params),
                    bindings::texture_view(2, &src.create_view(&Default::default())),
                ],
            },
        )
    }
}

/// One full-screen pass of `pipeline` into `target`.
fn screen_pass(
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::Texture,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let view = target.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ssao"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

impl Renderer {
    /// The ambient occlusion drawn: the look's, or Off where the adapter
    /// cannot (module docs) or its pipelines failed.
    pub fn ao(&self) -> Ao {
        let gl = self.adapter_info.backend == wgpu::Backend::Gl;
        if self.ssao_refused || refusal(gl, self.depth_load_ok).is_some() {
            Ao::Off
        } else {
            self.look.ao
        }
    }

    /// From `set_look`, after HDR: build the pass and the map pass's sets with and
    /// without AO, at the look's samples and at 1, so the governor's first steps
    /// (AO off, then MSAA off) build nothing mid-game. An HDR world built its own
    /// (`prepare_hdr`), so only the pass then. A refusal is said once.
    pub(crate) fn prepare_ao(&mut self) {
        if self.look.ao == Ao::Off || self.ssao_refused {
            return;
        }
        let gl = self.adapter_info.backend == wgpu::Backend::Gl;
        if let Some(why) = refusal(gl, self.depth_load_ok) {
            eprintln!("render: ambient occlusion is off ({why})");
            self.ssao_refused = true;
            return;
        }
        let key = self.map_key();
        let keys = [key, key.with_samples(1)].map(|k| [k, k.with_ao(false)]);
        let hdr = self.hdr();
        let built = keys
            .into_iter()
            .flatten()
            .filter(|_| !hdr)
            .try_for_each(|k| self.prepare_pass(k).map(|_| ()));
        let why = built.err().map(|e| e.to_string()).or_else(|| {
            if self.ssao.is_some() {
                return None;
            }
            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let state = SsaoState::new(&self.device);
            match pollster::block_on(self.device.pop_error_scope()) {
                Some(e) => Some(format!("its pass: {e}")),
                None => {
                    self.ssao = Some(state);
                    None
                }
            }
        });
        if let Some(why) = why {
            eprintln!("render: ambient occlusion is off ({why})");
            self.ssao_refused = true;
        }
    }
}

/// The renderer's fields the AO steps use, borrowed apart from the rest
/// (a frame holds its target borrowed meanwhile): [`fields!`].
pub(crate) struct Fields<'a> {
    pub ssao: &'a mut Option<SsaoState>,
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub globals_bg: &'a mut wgpu::BindGroup,
    pub layout: &'a wgpu::BindGroupLayout,
    pub globals: &'a wgpu::Buffer,
    pub points: &'a wgpu::Buffer,
    pub ao_view: &'a wgpu::Buffer,
}

/// [`Fields`] of a renderer, field by field.
macro_rules! fields {
    ($r:expr) => {
        crate::ssao::Fields {
            ssao: &mut $r.ssao,
            device: &$r.device,
            queue: &$r.queue,
            globals_bg: &mut $r.globals_bg,
            layout: &$r.globals_bgl_soft,
            globals: &$r.globals_buf,
            points: &$r.points_buf,
            ao_view: &$r.ao_view_buf,
        }
    };
}
pub(crate) use fields;

/// Before a view's map pass: the globals group that binds its history,
/// and the world's AO uniform. `ao` is the drawn look's ([`Renderer::ao`]),
/// `key` the split view's rectangle, `world` the world target's size.
/// Whether the pass runs after the map pass ([`pass`]).
pub(crate) fn begin(f: Fields<'_>, ao: Ao, key: Option<[u32; 4]>, world: [u32; 2]) -> bool {
    let Some(state) = f.ssao.as_mut() else {
        return false;
    };
    state.tick += 1;
    let Some((scale, _)) = shape(ao) else {
        return false;
    };
    let size = ao_size(world, scale);
    if state.shared.as_ref().is_none_or(|s| s.size != size) {
        state.shared = Some(Shared {
            size,
            middle: ao_texture(f.device, "ao middle", size),
            scratch: ao_texture(f.device, "ao scratch", size),
            groups: None,
        });
    }
    let i = state.history(f.device, key, size);
    let tick = state.tick;
    let h = &mut state.histories[i];
    h.valid &= tick - h.written <= STALE_AFTER;
    let globals = h.globals.get_or_insert_with(|| {
        globals_group(
            f.device,
            f.layout,
            f.globals,
            f.points,
            &h.texture.create_view(&Default::default()),
            f.ao_view,
        )
    });
    if *f.globals_bg != *globals {
        *f.globals_bg = globals.clone();
    }
    let view = AoView {
        prev_view_proj: h.view_proj.to_cols_array_2d(),
        size: [
            size[0] as f32,
            size[1] as f32,
            if h.valid { 1.0 } else { 0.0 },
            0.0,
        ],
    };
    f.queue
        .write_buffer(f.ao_view, 0, bytemuck::bytes_of(&view));
    state.current = Some(i);
    true
}

/// After the blend pass (and MSAA's depth resolve): this view's occlusion
/// from `depth` (the world's one-sample depth) into its history, for the
/// next frame.
pub(crate) fn pass(
    f: Fields<'_>,
    encoder: &mut wgpu::CommandEncoder,
    ao: Ao,
    depth: &wgpu::TextureView,
    view_proj: Mat4,
    eye: Vec3,
    timer: &mut Option<crate::gpu_timer::GpuTimer>,
) {
    let (Some((scale, samples)), Some(state)) = (shape(ao), f.ssao.as_mut()) else {
        return;
    };
    let (Some(i), Some(shared)) = (state.current.take(), state.shared.as_mut()) else {
        return;
    };
    let depth_tex = depth.texture();
    let p = params(view_proj, eye, depth_tex.height(), scale, samples);
    f.queue
        .write_buffer(&state.params, 0, bytemuck::bytes_of(&p));
    if shared.groups.as_ref().is_none_or(|g| g.0 != *depth_tex) {
        let depth = depth_tex.create_view(&wgpu::TextureViewDescriptor {
            label: Some("ssao scene depth"),
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let group = |src| SsaoState::group(&state.layout, &state.params, f.device, &depth, src);
        let groups = [group(&shared.middle), group(&shared.scratch)];
        shared.groups = Some((depth_tex.clone(), groups));
    }
    let [middle, scratch] = &shared.groups.as_ref().expect("made above").1;
    let history = &state.histories[i].texture;
    // Found into the scratch (the ao pass binds `middle` unread), across
    // into the middle, down into the history: the map pass has read it.
    screen_pass(encoder, &shared.scratch, &state.ao, middle);
    screen_pass(encoder, &shared.middle, &state.blur_x, scratch);
    screen_pass(encoder, history, &state.blur_y, middle);
    let h = &mut state.histories[i];
    h.view_proj = view_proj;
    h.valid = true;
    h.written = state.tick;
    if let Some(t) = timer {
        t.mark(encoder, "ssao");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ao_is_off_on_opengl_and_without_depth_loads() {
        assert!(refusal(true, true).is_some_and(|w| w.contains("OpenGL")));
        assert!(refusal(false, false).is_some_and(|w| w.contains("depth")));
        assert_eq!(refusal(false, true), None);
    }

    #[test]
    fn half_is_half_size_and_full_has_more_samples() {
        assert_eq!(shape(Ao::Off), None);
        let (hs, hn) = shape(Ao::Half).unwrap();
        let (fs, fnn) = shape(Ao::Full).unwrap();
        assert_eq!((hs, fs), (2, 1));
        assert!(fnn > hn);
        assert_eq!(ao_size([1921, 1080], 2), [961, 540]);
        assert_eq!(ao_size([1, 1], 2), [1, 1]);
    }

    #[test]
    fn params_carry_the_depth_map_and_the_pixel_scale() {
        // A 90 degree vertical field: y scale 1, so at depth 1 one metre
        // spans half the height.
        let proj = Mat4::perspective_infinite_reverse_rh(std::f32::consts::FRAC_PI_2, 1.0, 0.1);
        let view = Mat4::look_at_rh(Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 2.0, -1.0), Vec3::Y);
        let p = params(proj * view, Vec3::ZERO, 1000, 2, 8);
        assert!((p.depth[2] - 500.0).abs() < 1e-3, "{}", p.depth[2]);
        // Depth 0.1 / w at w (reverse Z, infinite): k 0, b 0.1.
        assert!(p.depth[0].abs() < 1e-6 && (p.depth[1] - 0.1).abs() < 1e-6);
        assert_eq!(std::mem::size_of::<Params>(), 176);
        assert_eq!(AO_VIEW_BYTES, 80);
    }
}
