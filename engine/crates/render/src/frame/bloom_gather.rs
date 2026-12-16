//! The bloom gather (`bloom.rs`): the frame's glowing draws again, into the
//! bloom's own target, depth tested against the world's depth.
use super::{draw_mesh, mark};
use crate::bolt::BoltRun;
use crate::gpu_timer::GpuTimer;
use crate::{DrawCmd, DrawLayer, LightPath, Renderer};

/// What the gather draws: the frame's sorted draws and sky order.
pub(super) struct GatherList<'a> {
    pub draws: &'a [DrawCmd],
    pub order: &'a [usize],
    pub sky_order: &'a [usize],
    pub sky_base: usize,
    pub runs: &'a [BoltRun],
}

impl Renderer {
    /// One pass into the bloom's gather target, over `depth_view` (read for
    /// the test); the draw calls made.
    pub(super) fn bloom_gather_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        depth_view: &wgpu::TextureView,
        list: GatherList<'_>,
        skip_sky: bool,
        timer: &mut Option<GpuTimer>,
    ) -> u32 {
        let GatherList {
            draws,
            order,
            sky_order,
            sky_base,
            runs,
        } = list;
        let mut draw_calls = 0;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("bloom gather"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: self.bloom_gather_view(),
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.globals_bg, &[]);
        pass.set_vertex_buffer(1, self.instance_buf.slice(..));
        if !skip_sky && self.sky.iter().any(|s| s.emission.is_some()) {
            for &slot in sky_order {
                let pipeline = &self.bloom.gather.sky[Self::sky_mode(&self.sky[slot]).index()];
                draw_calls += self.draw_sky_slot(&mut pass, slot, pipeline);
            }
        }
        for (slot, &i) in order.iter().enumerate() {
            let d = &draws[i];
            if !matches!(d.light, LightPath::Glow | LightPath::Unscaled)
                || !matches!(
                    d.layer,
                    DrawLayer::Opaque | DrawLayer::Mask | DrawLayer::Blend
                )
            {
                continue;
            }
            pass.set_pipeline(match d.layer {
                DrawLayer::Mask => &self.bloom.gather.mask,
                DrawLayer::Blend => &self.bloom.gather.blend,
                _ => &self.bloom.gather.world,
            });
            pass.set_bind_group(1, self.tex_bg(d.texture), &[]);
            let inst = (sky_base + slot) as u32;
            draw_mesh(&mut pass, &self.meshes[d.mesh.0 as usize], inst..inst + 1);
            draw_calls += 1;
        }
        if let (Some((vbuf, _)), Some((ibuf, _))) =
            (&self.bolts.vertex_buf, &self.bolts.instance_buf)
        {
            pass.set_pipeline(&self.bloom.gather.particle);
            pass.set_vertex_buffer(0, vbuf.slice(..));
            pass.set_vertex_buffer(1, ibuf.slice(..));
            for run in runs.iter().filter(|r| r.glow) {
                pass.set_bind_group(1, self.tex_bg(run.texture), &[]);
                pass.draw(run.vertices.clone(), 0..1);
                draw_calls += 1;
            }
        }
        mark(timer, &mut pass, "bloom gather");
        draw_calls
    }
}
