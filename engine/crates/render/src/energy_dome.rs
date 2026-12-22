//! A translucent energy shell drawn in a pass of its own (OURS): BF1 Naboo
//! Plains' fambaa dome (`game::viewer::fambaa_dome`, issue #174). The game
//! hands over the shell's mesh in its own frame, where it stands, how far it
//! is grown and its look ([`EnergyDome`]); this file draws it once per view,
//! after the blend pass and before the bolts and particles.
//!
//! The look is openbf's own, not the original's (the original adds a
//! scrolled sheet and the specular table, `Cs x As + Cd`, which saturates to
//! white where the shell's layers stack, at grazing angles and over the sun):
//! - **premultiplied tint**, `Cs + Cd (1 - As)`: the shell moves what is
//!   behind it toward its tint by its opacity, so it can never push a pixel
//!   past the brighter of the two; only a small emissive term
//!   ([`EnergyDomeLook::emissive_max`]) is added on top;
//! - **Fresnel** on the ellipsoid's own normal per pixel: near clear face on,
//!   a thin brighter rim at grazing angles, the opacity clamped
//!   ([`EnergyDomeLook::max_alpha`]);
//! - **faces**: from outside, the far wall seen through the near one is
//!   weighted down ([`EnergyDomeLook::back_weight`]); from inside, the one
//!   wall each ray meets is drawn at full weight, so inside reads as outside;
//! - **soft contact**: the scene's depth is sampled (the depth attachment is
//!   read-only in this pass) and the shell fades where it meets the ground
//!   or an object ([`EnergyDomeLook::soft_depth`]);
//! - **energy pattern**: a hexagon tiling on one chart of the whole shell
//!   that the game lays out ([`EnergyDomeVertex::pattern`]) so cells keep
//!   one size and shape everywhere (no seams, no pentagons), drifting round
//!   the crown, its lines pulsing slowly and a few cells shimmering; the
//!   lines stay about a pixel and a half wide and fade out where a cell gets
//!   too small on screen to draw cleanly;
//! - **grow**: the shell shows where the mesh's grow coordinate is below the
//!   grow, with a soft glowing front that sweeps down from the crown and
//!   fades out as the dome completes.
//!
//! Cost: one draw of the game's mesh (about 330 vertices), one depth texel
//! and a few dozen ALU per pixel, no textures besides the depth.

use crate::{bindings, Renderer};
use glam::{Mat4, Quat, Vec3};
use std::sync::Arc;

/// One shell vertex in the dome's frame: its position (metres), its grow
/// coordinate (0 at the crown, about 1 at the ground ring) and its place on
/// the pattern's plane (the crown at the origin, in pattern units: the
/// look's `cell_size` of them between neighbouring cell centres).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EnergyDomeVertex {
    pub pos: [f32; 3],
    pub grow_v: f32,
    pub pattern: [f32; 2],
}

/// The shell's triangles. Shared by [`Arc`] so a view that hands over the
/// same mesh again uploads nothing.
#[derive(Debug, PartialEq, Default)]
pub struct EnergyDomeMesh {
    pub vertices: Vec<EnergyDomeVertex>,
    pub indices: Vec<u16>,
}

/// How the shell looks (see the module doc). Colours are linear RGB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnergyDomeLook {
    /// The tint face on.
    pub body: [f32; 3],
    /// The tint at grazing angles, on the lattice lines and the grow front.
    pub rim: [f32; 3],
    /// Opacity face on.
    pub base_alpha: f32,
    /// Opacity the Fresnel term adds at a grazing angle.
    pub rim_alpha: f32,
    /// The most opacity one wall reaches.
    pub max_alpha: f32,
    /// The Fresnel term's power: higher is a thinner rim.
    pub fresnel_power: f32,
    /// The far wall's weight seen from outside through the near one.
    pub back_weight: f32,
    /// Metres over which the shell fades in from where it meets the scene.
    pub soft_depth: f32,
    /// The emissive term's scale and its cap (added, in the rim colour).
    pub emissive: f32,
    pub emissive_max: f32,
    /// The lattice: a cell's width (metres), the lines' opacity and the
    /// shimmering cells' opacity.
    pub cell_size: f32,
    pub line_alpha: f32,
    pub shimmer_alpha: f32,
    /// The lines' slow pulse: cycles a second and its depth (0..1).
    pub pulse_rate: f32,
    pub pulse_depth: f32,
    /// Opacity added looking toward the sun through the shell (a tint, never
    /// an add).
    pub sun_scatter: f32,
    /// The grow front's glow (opacity and emissive) and its width in grow
    /// coordinate.
    pub front_glow: f32,
    pub front_width: f32,
}

/// One view's shell.
#[derive(Clone, Debug, PartialEq)]
pub struct EnergyDome {
    pub mesh: Arc<EnergyDomeMesh>,
    pub centre: Vec3,
    pub rot: Quat,
    /// The ellipsoid's half extents in its frame (for the normal and the
    /// inside test).
    pub half: Vec3,
    /// 0..1: the part of the mesh with a grow coordinate below this shows.
    pub grow: f32,
    /// Seconds, for the pulse and shimmer.
    pub time: f32,
    /// Radians the lattice has drifted round the vertical.
    pub drift: f32,
    /// The direction toward the sun (unit), or zero for none.
    pub to_sun: Vec3,
    pub look: EnergyDomeLook,
}

impl EnergyDome {
    /// Is `eye` inside the shell's ellipsoid?
    pub fn contains(&self, eye: Vec3) -> bool {
        ((self.rot.inverse() * (eye - self.centre)) / self.half).length_squared() < 1.0
    }
}

/// The pass's uniform: two matrices and ten vectors (the shader's
/// `Params`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    view_proj: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    /// The scene depth's map back to clip w ([`depth_to_w`]).
    depth: [f32; 4],
    eye: [f32; 4],
    half_grow: [f32; 4],
    body: [f32; 4],
    rim: [f32; 4],
    shape: [f32; 4],
    glow: [f32; 4],
    pattern: [f32; 4],
    clock: [f32; 4],
    sun: [f32; 4],
}

/// `(k, b)` with a stored depth `d` at clip `w = b / (d - k)`: a perspective
/// projection's clip z is affine in its clip w (`z = k w + b`), read off two
/// points on the view's centre line.
pub(crate) fn depth_to_w(view_proj: Mat4) -> [f32; 2] {
    let inv = view_proj.inverse();
    let [z1, w1, z2, w2] = [1.0f32, 0.5]
        .map(|d| {
            let p = inv * glam::Vec4::new(0.0, 0.0, d, 1.0);
            view_proj * (p / p.w)
        })
        .map(|c| [c.z, c.w])
        .concat()[..]
    else {
        unreachable!()
    };
    let k = (z2 - z1) / (w2 - w1);
    [k, z1 - k * w1]
}

fn params(d: &EnergyDome, view_proj: Mat4, eye: Vec3) -> Params {
    let l = &d.look;
    let model = Mat4::from_rotation_translation(d.rot, d.centre);
    let [br, bg, bb] = l.body;
    let [rr, rg, rb] = l.rim;
    Params {
        view_proj: view_proj.to_cols_array_2d(),
        model: model.to_cols_array_2d(),
        depth: {
            let [k, b] = depth_to_w(view_proj);
            [k, b, 0.0, 0.0]
        },
        eye: [eye.x, eye.y, eye.z, f32::from(u8::from(d.contains(eye)))],
        half_grow: [d.half.x, d.half.y, d.half.z, d.grow.clamp(0.0, 1.0)],
        body: [br, bg, bb, l.base_alpha],
        rim: [rr, rg, rb, l.rim_alpha],
        shape: [
            l.max_alpha,
            l.fresnel_power,
            l.back_weight,
            l.soft_depth.max(1e-3),
        ],
        glow: [
            l.emissive,
            l.emissive_max,
            l.front_glow,
            l.front_width.max(1e-3),
        ],
        pattern: [
            l.cell_size.max(1e-3),
            l.line_alpha,
            l.shimmer_alpha,
            d.drift,
        ],
        clock: [d.time, l.pulse_rate, l.pulse_depth, l.sun_scatter],
        sun: [d.to_sun.x, d.to_sun.y, d.to_sun.z, 0.0],
    }
}

pub(crate) struct State {
    pipeline: wgpu::RenderPipeline,
    /// The shell into the HDR world (`hdr.rs`), built on first use, and
    /// what it is built from.
    hdr: std::sync::OnceLock<wgpu::RenderPipeline>,
    source: (wgpu::PipelineLayout, wgpu::ShaderModule),
    layout: wgpu::BindGroupLayout,
    /// The scene depth is bound and loaded (AdapterCaps::depth_load).
    depth_load: bool,
    params: wgpu::Buffer,
    /// The uploaded mesh and its vertex and index buffers.
    mesh: Option<(Arc<EnergyDomeMesh>, wgpu::Buffer, wgpu::Buffer)>,
}

impl State {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat, depth_load: bool) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("energy dome layout"),
            // Without depth loads (OpenGL) the depth is not bound at all.
            entries: &[
                bindings::uniform_layout(0, wgpu::ShaderStages::VERTEX_FRAGMENT, false, None),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ][..1 + usize::from(depth_load)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("energy dome pipeline layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("energy dome shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("energy_dome.wgsl").into()),
            },
        );
        let pipeline = shell_pipeline(device, &pipeline_layout, &shader, format, depth_load);
        let params = crate::resources::buffer(
            device,
            "energy dome params",
            std::mem::size_of::<Params>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        Self {
            pipeline,
            hdr: std::sync::OnceLock::new(),
            source: (pipeline_layout, shader),
            layout,
            depth_load,
            params,
            mesh: None,
        }
    }
}

impl Renderer {
    /// The energy shell drawn in the next views, or none.
    pub fn set_energy_dome(&mut self, dome: Option<EnergyDome>) {
        self.energy_dome = dome.filter(|d| d.grow > 0.0 && !d.mesh.indices.is_empty());
    }

    /// Upload this view's shell (its mesh only when it changed) and its
    /// uniform; whether there is one to draw.
    pub(crate) fn prepare_energy_dome(&mut self, view_proj: Mat4, eye: Vec3) -> bool {
        let Some(dome) = &self.energy_dome else {
            return false;
        };
        let state = self
            .energy_dome_state
            .get_or_insert_with(|| State::new(&self.device, self.format, self.depth_load_ok));
        if !state
            .mesh
            .as_ref()
            .is_some_and(|(m, _, _)| Arc::ptr_eq(m, &dome.mesh) || **m == *dome.mesh)
        {
            let vb = crate::resources::buffer(
                &self.device,
                "energy dome vertices",
                std::mem::size_of_val(dome.mesh.vertices.as_slice()) as u64,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            );
            self.queue
                .write_buffer(&vb, 0, bytemuck::cast_slice(&dome.mesh.vertices));
            // An index buffer's writes go in 4-byte steps.
            let mut indices = dome.mesh.indices.clone();
            if indices.len() % 2 == 1 {
                indices.push(0);
            }
            let ib = crate::resources::buffer(
                &self.device,
                "energy dome indices",
                std::mem::size_of_val(indices.as_slice()) as u64,
                wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            );
            self.queue
                .write_buffer(&ib, 0, bytemuck::cast_slice(&indices));
            state.mesh = Some((dome.mesh.clone(), vb, ib));
        } else if let Some((m, _, _)) = &mut state.mesh {
            // Equal content from a new Arc: keep the buffers, follow the Arc.
            *m = dome.mesh.clone();
        }
        let p = params(dome, view_proj, eye);
        self.queue
            .write_buffer(&state.params, 0, bytemuck::bytes_of(&p));
        true
    }

    /// Draw the prepared shell over `view`, depth tested against and
    /// sampling `depth_view` (read-only here). One draw call.
    pub(crate) fn energy_dome_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
    ) -> u32 {
        let (Some(dome), Some(state)) = (&self.energy_dome, &self.energy_dome_state) else {
            return 0;
        };
        let Some((_, vb, ib)) = &state.mesh else {
            return 0;
        };
        let depth = depth_view
            .texture()
            .create_view(&wgpu::TextureViewDescriptor {
                label: Some("energy dome scene depth"),
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            });
        let group = crate::made::bind_group(
            &self.device,
            &wgpu::BindGroupDescriptor {
                label: Some("energy dome group"),
                layout: &state.layout,
                entries: &[
                    bindings::entire_buffer(0, &state.params),
                    bindings::texture_view(1, &depth),
                ][..1 + usize::from(state.depth_load)],
            },
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("energy dome"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            // Read-only: tested against, and sampled for the soft contact.
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(
            match view.texture().format() == crate::tonemap::HDR_FORMAT {
                true => state.hdr.get_or_init(|| {
                    let (layout, shader) = &state.source;
                    shell_pipeline(
                        &self.device,
                        layout,
                        shader,
                        crate::tonemap::HDR_FORMAT,
                        state.depth_load,
                    )
                }),
                false => &state.pipeline,
            },
        );
        pass.set_bind_group(0, &group, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint16);
        pass.draw_indexed(0..dome.mesh.indices.len() as u32, 0, 0..1);
        1
    }
}

/// The shell's pipeline into a target of `format`.
fn shell_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    depth_load: bool,
) -> wgpu::RenderPipeline {
    let vertex = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<EnergyDomeVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x2],
    };
    crate::pipelines::PipelineDesc {
        label: "energy dome pipeline",
        layout,
        vs: "vs_main",
        // A hard edge on the ground where depth texels cannot load.
        fs: if depth_load { "fs_main" } else { "fs_hard" },
        buffers: &[vertex],
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        depth_write: false,
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
    }
    .build_key_with(
        device,
        shader,
        crate::PassKey::single(device, format),
        &[(
            "HDR",
            f64::from(u8::from(format == crate::tonemap::HDR_FORMAT)),
        )],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> EnergyDomeLook {
        EnergyDomeLook {
            body: [0.2, 0.1, 0.6],
            rim: [0.4, 0.6, 1.0],
            base_alpha: 0.05,
            rim_alpha: 0.3,
            max_alpha: 0.4,
            fresnel_power: 3.0,
            back_weight: 0.5,
            soft_depth: 3.0,
            emissive: 0.1,
            emissive_max: 0.05,
            cell_size: 4.0,
            line_alpha: 0.05,
            shimmer_alpha: 0.03,
            pulse_rate: 0.2,
            pulse_depth: 0.4,
            sun_scatter: 0.1,
            front_glow: 0.3,
            front_width: 0.05,
        }
    }

    fn dome(rot: Quat) -> EnergyDome {
        EnergyDome {
            mesh: Arc::new(EnergyDomeMesh::default()),
            centre: Vec3::new(10.0, 0.0, 0.0),
            rot,
            half: Vec3::new(60.0, 30.0, 60.0),
            grow: 1.0,
            time: 0.0,
            drift: 0.0,
            to_sun: Vec3::Y,
            look: look(),
        }
    }

    /// The inside test is the ellipsoid's, in its own frame.
    #[test]
    fn the_inside_test_is_the_ellipsoids() {
        let d = dome(Quat::IDENTITY);
        assert!(d.contains(Vec3::new(10.0, 29.0, 0.0)));
        assert!(!d.contains(Vec3::new(10.0, 31.0, 0.0)));
        assert!(d.contains(Vec3::new(69.0, 0.0, 0.0)));
        // Turned a quarter round the vertical: still round in plan.
        let t = dome(Quat::from_rotation_y(1.0));
        assert!(t.contains(Vec3::new(10.0, 0.0, 59.0)));
        // Turned onto its side: the short axis now lies along x.
        let s = dome(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        assert!(!s.contains(Vec3::new(45.0, 0.0, 0.0)));
        assert!(s.contains(Vec3::new(10.0, 50.0, 0.0)));
    }

    /// The uniform carries the inside flag, the grow clamped and the look.
    #[test]
    fn the_uniform_carries_the_view_and_the_look() {
        let mut d = dome(Quat::IDENTITY);
        d.grow = 1.5;
        let p = params(&d, Mat4::IDENTITY, Vec3::new(10.0, 1.0, 0.0));
        assert_eq!(p.eye[3], 1.0);
        assert_eq!(p.half_grow, [60.0, 30.0, 60.0, 1.0]);
        assert_eq!(p.shape[0], 0.4);
        assert_eq!(p.sun, [0.0, 1.0, 0.0, 0.0]);
        let p = params(&d, Mat4::IDENTITY, Vec3::new(200.0, 1.0, 0.0));
        assert_eq!(p.eye[3], 0.0);
        assert_eq!(std::mem::size_of::<Params>(), 2 * 64 + 10 * 16);
    }

    /// The depth map back to clip w is exact for the renderer's reverse-Z
    /// projection, near and far.
    #[test]
    fn the_scene_depth_maps_back_to_clip_w() {
        let cam = crate::Camera {
            position: Vec3::new(3.0, 4.0, 5.0),
            yaw: 0.7,
            pitch: -0.2,
            ..crate::Camera::default()
        };
        let vp = cam.view_proj(16.0 / 9.0);
        let [k, b] = depth_to_w(vp);
        for dist in [0.5f32, 7.0, 120.0, 900.0] {
            let p = cam.position + (cam.forward() + cam.right() * 0.3) * dist;
            let c = vp * p.extend(1.0);
            let w = b / (c.z / c.w - k);
            assert!((w - c.w).abs() < c.w * 1e-3, "{dist}: {w} against {}", c.w);
        }
    }
}
