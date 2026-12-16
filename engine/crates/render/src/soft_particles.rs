//! Soft particles (issue #198, High and Ultra, `Look::soft_particles`):
//! smoke, dust, fire and other camera-facing sprites fade out over the last
//! [`FADE_M`] metres in front of the opaque surface behind them, instead of
//! showing a hard line where they cross it.
//!
//! - Only sprites soften (`ParticleShape::Sprite`, `Cloud`, `AtmosphereQuad`).
//!   Bolt ribbons, beams, trails, meshes, world-aligned quads (which may lie
//!   on the ground) and the sky's particles keep their hard draw.
//! - Soft runs draw through their own pipelines and fragment entry points
//!   (`soft_particles.wgsl`); the hard pipelines are untouched, so a look
//!   without soft particles draws exactly as before.
//! - The scene depth is read as the energy dome reads it: the depth
//!   attachment is read-only in the particle pass and sampled at the pixel.
//!   With 4x MSAA the particles draw after the depth resolve (`msaa.rs`), so
//!   they read the resolved one-sample depth.
//! - Off on OpenGL: reading a depth attachment while it is bound read-only
//!   is not checked there yet (no map loads on GL here, issue #198 card).
//!
//! - Solid runs (debris meshes) write depth, so in a soft view they draw
//!   first, in a pass before the soft one (opened only when one exists).
//!   Being opaque they mostly look as in their sorted place; where a sprite
//!   sorted behind the debris lies partly in front of it, the sprite now
//!   blends over the debris instead of being overwritten, which is better.
//!
//! Cost: one depth texel and a few ALU per soft sprite pixel, and one pass
//! break in a view that holds a soft sprite (none in a view without).

use crate::bindings;
use crate::bolt::BoltRun;
use crate::pass_key::PassKey;
use crate::pipelines::PipelineDesc;
use crate::Renderer;
use glam::Mat4;

/// Metres over which a sprite fades in from the surface it meets.
/// OURS, PROVISIONAL, measure: a capture of smoke on the ground at High
/// against Medium on bf1_kas2, and the bolts+particles cost with
/// OPENBF_FRAMEAB=tier:high,tier:high~soft:off.
pub(crate) const FADE_M: f32 = 0.5;

/// The pass's uniform (the shader's `SoftParams`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    depth: [f32; 4],
}

fn params(view_proj: Mat4) -> Params {
    let [k, b] = crate::energy_dome::depth_to_w(view_proj);
    Params {
        depth: [k, b, 1.0 / FADE_M, 0.0],
    }
}

/// The soft twins of the core, glow and atmosphere pipelines for one key.
struct Pipes {
    key: PassKey,
    display: Option<wgpu::TextureFormat>,
    core: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    atmosphere: wgpu::RenderPipeline,
}

pub(crate) struct State {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    shader: wgpu::ShaderModule,
    params: wgpu::Buffer,
    pipes: Option<Pipes>,
}

impl State {
    fn new(
        device: &wgpu::Device,
        globals: &wgpu::BindGroupLayout,
        texture: &wgpu::BindGroupLayout,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("soft particle layout"),
            entries: &[
                bindings::uniform_layout(1, wgpu::ShaderStages::FRAGMENT, false, None),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("soft particle pipeline layout"),
            bind_group_layouts: &[globals, texture, &layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("soft particle shader"),
                source: wgpu::ShaderSource::Wgsl(
                    crate::world_wgsl::world_wgsl!(
                        "grass.wgsl",
                        "bolt.wgsl",
                        "soft_particles.wgsl"
                    )
                    .into(),
                ),
            },
        );
        let params = crate::resources::buffer(
            device,
            "soft particle params",
            std::mem::size_of::<Params>() as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        Self {
            layout,
            pipeline_layout,
            shader,
            params,
            pipes: None,
        }
    }

    /// The hard pipelines' state with the soft entry points: the same
    /// vertex stage, blends and depth test, no depth write.
    fn pipes(
        &self,
        device: &wgpu::Device,
        key: PassKey,
        display: Option<wgpu::TextureFormat>,
    ) -> Pipes {
        let vb = [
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
        let shown = display.is_some();
        let build = |label: &str, fs: &str, blend| {
            PipelineDesc {
                vs: "vs_grass",
                fs,
                blend: Some(blend),
                depth_write: false,
                ..PipelineDesc::world(label, &self.pipeline_layout, &vb)
            }
            .build_key(
                device,
                &self.shader,
                key.with_color(display.unwrap_or(key.color)),
            )
        };
        let pick = |linear, shown_fs| if shown { shown_fs } else { linear };
        Pipes {
            key,
            display,
            core: build(
                "soft core pipeline",
                pick("fs_bolt_core_soft", "fs_bolt_core_display_soft"),
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            glow: build(
                "soft glow pipeline",
                pick("fs_bolt_glow_soft", "fs_bolt_glow_display_soft"),
                additive,
            ),
            // The display path draws the atmosphere through the glow's entry.
            atmosphere: build(
                "soft atmosphere pipeline",
                pick("fs_atmosphere_soft", "fs_bolt_glow_display_soft"),
                wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
            ),
        }
    }
}

/// What a frame's particle pass needs to draw soft runs.
pub(crate) struct SoftDraw<'a> {
    pub group: wgpu::BindGroup,
    pipes: &'a Pipes,
}

impl SoftDraw<'_> {
    /// The soft pipeline for a run's kind, or `None` for a kind that never
    /// softens (solid, cutout).
    pub fn pipeline(
        &self,
        glow: bool,
        solid: bool,
        cutout: bool,
        premultiplied: bool,
    ) -> Option<&wgpu::RenderPipeline> {
        match (glow, solid, cutout, premultiplied) {
            (true, _, _, _) => Some(&self.pipes.glow),
            (false, true, _, _) | (false, false, true, _) => None,
            (false, false, false, true) => Some(&self.pipes.atmosphere),
            (false, false, false, false) => Some(&self.pipes.core),
        }
    }
}

/// Why soft particles cannot draw on an adapter, or none.
fn refusal(backend: wgpu::Backend) -> Option<&'static str> {
    (backend == wgpu::Backend::Gl)
        .then_some("OpenGL: depth reads in the particle pass are unchecked")
}

impl Renderer {
    /// Whether soft particles draw: the look asks and the adapter can.
    pub fn soft_particles(&self) -> bool {
        self.look.soft_particles
            && refusal(self.adapter_info.backend).is_none()
            && !self.soft_refused
    }

    /// This view's uniform and, when the world's key moved, the soft
    /// pipelines; whether this view draws soft runs.
    pub(crate) fn prepare_soft_particles(&mut self, view_proj: Mat4) -> bool {
        if !self.look.soft_particles || self.soft_refused {
            return false;
        }
        if let Some(why) = refusal(self.adapter_info.backend) {
            eprintln!("render: soft particles are off ({why})");
            self.soft_refused = true;
            return false;
        }
        let (key, display) = (
            self.world.key,
            self.world.particle_display.as_ref().map(|d| d.format),
        );
        let state = self.soft_state.get_or_insert_with(|| {
            State::new(&self.device, &self.globals_bgl_soft, &self.texture_bgl)
        });
        if !state
            .pipes
            .as_ref()
            .is_some_and(|p| p.key == key && p.display == display)
        {
            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let pipes = state.pipes(&self.device, key, display);
            if let Some(e) = pollster::block_on(self.device.pop_error_scope()) {
                eprintln!("render: soft particles are off (pipelines: {e})");
                self.soft_refused = true;
                return false;
            }
            state.pipes = Some(pipes);
        }
        self.queue
            .write_buffer(&state.params, 0, bytemuck::bytes_of(&params(view_proj)));
        true
    }

    /// One view's particle runs over `views` (colour, depth). Without a soft
    /// draw (see [`soft_draw`]) all runs draw into `pass`, the world pass
    /// continued, or a fresh continuing pass when it is `None`. With one, the
    /// solid runs draw there first (opened only when a solid run exists, so
    /// a soft view without debris records one pass), then the rest in a soft
    /// pass that ends it. Returns the pass left open and the draw calls.
    ///
    /// [`soft_draw`]: Renderer::soft_draw
    pub(crate) fn draw_particles(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pass: Option<wgpu::RenderPass<'static>>,
        [view, depth]: [&wgpu::TextureView; 2],
        runs: &[BoltRun],
        display: bool,
        on: bool,
    ) -> (wgpu::RenderPass<'static>, u32) {
        let soft = self.soft_draw(on, runs, depth);
        let mut calls = 0;
        if soft.is_none() || runs.iter().any(|r| r.solid) {
            let mut first = pass.unwrap_or_else(|| {
                crate::frame::continue_pass(encoder, view, depth, "particle pass").forget_lifetime()
            });
            let solid = runs.iter().filter(|r| soft.is_none() || r.solid);
            calls += self.draw_soft_runs(&mut first, solid, display, None);
            if soft.is_none() {
                return (first, calls);
            }
        } else {
            drop(pass);
        }
        // Any pass from above has ended: the soft pass holds the depth
        // read-only.
        let mut pass = self::pass(encoder, view, depth).forget_lifetime();
        let rest = runs.iter().filter(|r| !r.solid);
        calls += self.draw_soft_runs(&mut pass, rest, display, soft.as_ref());
        (pass, calls)
    }

    /// The bind group over `depth_view` for this view's soft runs, when
    /// [`Renderer::prepare_soft_particles`] said they draw and `runs` hold
    /// a soft one.
    fn soft_draw(
        &self,
        on: bool,
        runs: &[BoltRun],
        depth_view: &wgpu::TextureView,
    ) -> Option<SoftDraw<'_>> {
        let on = on && runs.iter().any(|r| r.soft);
        let state = self.soft_state.as_ref().filter(|_| on)?;
        let pipes = state.pipes.as_ref()?;
        let depth = depth_view
            .texture()
            .create_view(&wgpu::TextureViewDescriptor {
                label: Some("soft particle scene depth"),
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            });
        let group = crate::made::bind_group(
            &self.device,
            &wgpu::BindGroupDescriptor {
                label: Some("soft particle group"),
                layout: &state.layout,
                entries: &[
                    bindings::entire_buffer(1, &state.params),
                    bindings::texture_view(2, &depth),
                ],
            },
        );
        Some(SoftDraw { group, pipes })
    }
}

/// The soft particle pass over `view`, testing against `depth` read-only so
/// the soft runs may sample it.
fn pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("soft particle pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            depth_slice: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: None,
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_particles_are_off_on_opengl_only() {
        assert!(refusal(wgpu::Backend::Gl).is_some());
        for b in [
            wgpu::Backend::Vulkan,
            wgpu::Backend::Dx12,
            wgpu::Backend::Metal,
        ] {
            assert!(refusal(b).is_none(), "{b:?}");
        }
    }

    #[test]
    fn the_uniform_carries_the_depth_map_and_one_over_the_fade() {
        let p = params(Mat4::IDENTITY);
        assert_eq!(p.depth[2], 1.0 / FADE_M);
        assert_eq!(std::mem::size_of::<Params>(), 16);
    }
}
