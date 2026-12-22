//! Physical bloom on High and Ultra (#198 step 2, `analysis/plan/GRAPHICS_TIERS.md`
//! section 5). It adds to the authored bloom (`bloom.rs`), which draws as at
//! Medium: here only what is above 1.0 in the HDR world blooms, in display
//! units, so nothing Medium shows unclipped gains a haze. A dual-filter chain: the first
//! pass halves the world and keeps the light above 1.0 (a soft knee), the
//! next ones halve again down to the look's level count, and the up passes
//! add each level's tent onto the next larger one. The tone map adds the
//! half-size level to the world before the tone curve (`tonemap.wgsl`).
//!
//! The strength is the map's authored bloom weight (its `max_total_weight`),
//! so a map that bloomed little still blooms little; a map that authors no
//! bloom (most BF1 maps) takes [`DEFAULT_WEIGHT`] (decision D10). Without the
//! HDR world (a governor step, or an adapter that refuses it) only the authored
//! bloom draws.
//!
//! Cost: the first pass reads the world once (five bilinear taps per
//! half-size texel); every later level is a quarter of the one before.
//! The issue #198 card has the measured numbers.

use crate::tonemap::HDR_FORMAT;
use crate::{bindings, pipelines::PipelineDesc, Bloom, BloomStyle, Renderer};

/// The share of the light above 1.0 the bloom spreads at map weight 1.
/// OURS, PROVISIONAL, measure: by eye at High against the original game's
/// bloom on bf2_kas2, bf2_mus1 and bf1_hot1.
pub const STRENGTH: f32 = 0.25;

/// The weight of a map that authors no bloom (D10: a small default at
/// High and Ultra). Half the lowest BF2 weight (1.0). OURS, PROVISIONAL,
/// measure: by eye at High on the BF1 maps.
pub const DEFAULT_WEIGHT: f32 = 0.5;

/// The physical bloom's weight for a map's authored bloom: its weight, or
/// [`DEFAULT_WEIGHT`] when it authors none.
pub fn physical_weight(authored: Option<Bloom>) -> f32 {
    authored.map_or(DEFAULT_WEIGHT, |b| b.weight)
}

/// What the tone map multiplies the half-size level by: every level of
/// the chain keeps the mean of the light it got, and the up passes sum
/// them, so the sum is divided by the level count.
pub fn tone_scale(weight: f32, levels: u32) -> f32 {
    STRENGTH * weight.max(0.0) / levels.max(1) as f32
}

/// The size of level `n` (0 is half the world) of a `size` world.
fn level_size(size: [u32; 2], n: u32) -> [u32; 2] {
    size.map(|s| (s >> (n + 1)).max(1))
}

/// One world size's chain.
struct Chain {
    size: [u32; 2],
    levels: u32,
    views: Vec<wgpu::TextureView>,
    /// Group n reads level n.
    reads: Vec<wgpu::BindGroup>,
    /// The first pass's group over the world texture it was made for.
    world: Option<(wgpu::Texture, wgpu::BindGroup)>,
    /// The tone map's group over level 0.
    out: wgpu::BindGroup,
}

/// The chain's pipelines and its targets per world size.
pub(crate) struct PhysicalBloom {
    first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    chains: Vec<Chain>,
}

impl PhysicalBloom {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("physical bloom layout"),
            entries: &[
                bindings::texture_layout(0, true),
                bindings::sampler_layout(1),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("physical bloom"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("physical bloom"),
                source: wgpu::ShaderSource::Wgsl(include_str!("bloom_physical.wgsl").into()),
            },
        );
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let build = |label, fs, blend, prefilter: bool| {
            PipelineDesc {
                label,
                layout: &pipeline_layout,
                vs: "vs_chain",
                buffers: &[],
                fs,
                blend,
                depth_write: false,
                depth_compare: None,
            }
            .build_with_stencil(
                device,
                &shader,
                HDR_FORMAT,
                &[("PREFILTER", f64::from(u8::from(prefilter)))],
                wgpu::ColorWrites::ALL,
                wgpu::StencilState::default(),
            )
        };
        Self {
            first: build("bloom down first", "fs_down", None, true),
            down: build("bloom down", "fs_down", None, false),
            up: build(
                "bloom up",
                "fs_up",
                Some(wgpu::BlendState {
                    color: add,
                    alpha: add,
                }),
                false,
            ),
            sampler: crate::made::sampler(
                device,
                &wgpu::SamplerDescriptor {
                    label: Some("physical bloom"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                },
            ),
            layout,
            chains: Vec::new(),
        }
    }

    fn group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("physical bloom input"),
                layout: &self.layout,
                entries: &[
                    bindings::texture_view(0, view),
                    bindings::sampler(1, &self.sampler),
                ],
            },
        )
    }

    /// The chain for a `size` world of `levels`, made or reused, with its
    /// first group over `world`.
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        tone: &crate::tonemap::TonemapState,
        world: &wgpu::Texture,
        levels: u32,
    ) {
        let size = [world.width(), world.height()];
        if !crate::resources::touch_cached(&mut self.chains, |c| {
            c.size == size && c.levels == levels
        }) {
            let usage =
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
            let views: Vec<wgpu::TextureView> = (0..levels)
                .map(|n| {
                    crate::resources::texture_2d(
                        device,
                        "physical bloom level",
                        level_size(size, n),
                        HDR_FORMAT,
                        usage,
                        &[],
                    )
                    .create_view(&Default::default())
                })
                .collect();
            let reads = views.iter().map(|v| self.group(device, v)).collect();
            let out = tone.bloom_group(device, &views[0]);
            crate::resources::push_cached(
                &mut self.chains,
                Chain {
                    size,
                    levels,
                    views,
                    reads,
                    world: None,
                    out,
                },
            );
        }
        let has = self
            .chains
            .last()
            .and_then(|c| c.world.as_ref())
            .is_some_and(|(t, _)| t == world);
        if !has {
            let g = self.group(device, &world.create_view(&Default::default()));
            self.chains.last_mut().expect("made above").world = Some((world.clone(), g));
        }
    }

    /// Down and up the chain over the prepared world; returns the tone
    /// map's group over the result.
    fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        timer: &mut Option<crate::gpu_timer::GpuTimer>,
    ) -> wgpu::BindGroup {
        let c = self.chains.last().expect("prepared chain");
        let pass = |encoder: &mut wgpu::CommandEncoder,
                    target: &wgpu::TextureView,
                    pipeline: &wgpu::RenderPipeline,
                    group: &wgpu::BindGroup,
                    load: bool| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("physical bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if load {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        let world = &c.world.as_ref().expect("prepared world").1;
        // The down passes write every texel, so they need not clear; the
        // clear is cheap at these sizes and keeps a tiler from loading.
        pass(encoder, &c.views[0], &self.first, world, false);
        for n in 1..c.views.len() {
            pass(encoder, &c.views[n], &self.down, &c.reads[n - 1], false);
        }
        if let Some(t) = timer {
            t.mark(encoder, "bloom down");
        }
        for n in (0..c.views.len() - 1).rev() {
            pass(encoder, &c.views[n], &self.up, &c.reads[n + 1], true);
        }
        if let Some(t) = timer {
            t.mark(encoder, "bloom up");
        }
        c.out.clone()
    }
}

impl Renderer {
    /// The bloom drawn now (outside a frame): physical only where the look
    /// asks and the world draws in HDR.
    pub fn bloom_style(&self) -> BloomStyle {
        match self.look.bloom {
            BloomStyle::Physical(n) if self.hdr() => BloomStyle::Physical(n),
            _ => BloomStyle::Authored,
        }
    }

    /// Whether this frame blooms physically: the look asks and the frame's
    /// world is the HDR one (inside `render_scene`).
    pub(crate) fn physical_bloom_now(&self) -> bool {
        matches!(self.look.bloom, BloomStyle::Physical(_))
            && self.world.key.hdr
            && self.tonemap.is_some()
    }

    /// The chain's levels: the look's, fewer where the world is too small
    /// for them (each level at least 1 texel on its short side).
    fn bloom_levels(&self, size: [u32; 2]) -> u32 {
        let n = match self.look.bloom {
            BloomStyle::Physical(n) => u32::from(n),
            BloomStyle::Authored => 0,
        };
        let short = size[0].min(size[1]).max(2);
        n.clamp(1, (31 - short.leading_zeros()).max(1))
    }

    /// Run the chain over `world` (`hdr.rs` `present_world`): the tone
    /// map's bloom group and scale, or None at weight 0.
    pub(crate) fn physical_bloom_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        world: &wgpu::Texture,
        timer: &mut Option<crate::gpu_timer::GpuTimer>,
    ) -> Option<(wgpu::BindGroup, f32)> {
        let levels = self.bloom_levels([world.width(), world.height()]);
        // A pack's bloom_scale (`pack_look.rs`) moves the map's weight.
        let weight = physical_weight(self.bloom.authored()) * self.pack_look.bloom_scale;
        let scale = tone_scale(weight, levels);
        if scale <= 0.0 {
            return None;
        }
        let tone = self.tonemap.as_ref()?;
        let chain = self
            .physical_bloom
            .get_or_insert_with(|| PhysicalBloom::new(&self.device));
        chain.prepare(&self.device, tone, world, levels);
        Some((chain.run(encoder, timer), scale))
    }

    /// Tests only: `texels` (a `w` x `h` HDR image, rows top first) through
    /// the physical bloom at `weight` (None: no chain at all) with `levels`,
    /// then the tone map at `exposure` without FXAA; 8-bit sRGB.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn bloom_image(
        &mut self,
        texels: &[[f32; 3]],
        [w, h]: [u32; 2],
        exposure: f32,
        weight: Option<f32>,
        levels: u32,
    ) -> Vec<[u8; 4]> {
        use crate::tonemap::TonemapState;
        if self.tonemap.is_none() {
            self.tonemap = Some(TonemapState::new(
                &self.device,
                &self.queue,
                self.world_scale.layout(),
                self.format,
            ));
            self.upload_pack_grade();
        }
        let source = crate::resources::texture_2d(
            &self.device,
            "bloom test image",
            [w, h],
            HDR_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            &[],
        );
        let bits: Vec<u16> = texels
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 1.0].map(crate::tonemap::f16_bits))
            .collect();
        self.queue.write_texture(
            source.as_image_copy(),
            bytemuck::cast_slice(&bits),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 8),
                rows_per_image: None,
            },
            source.size(),
        );
        let out = crate::resources::texture_2d(
            &self.device,
            "bloom test out",
            [w, h],
            self.format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            &[],
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let bloom = weight.map(|weight| {
            let tone = self.tonemap.as_ref().expect("made above");
            let chain = self
                .physical_bloom
                .get_or_insert_with(|| PhysicalBloom::new(&self.device));
            chain.prepare(&self.device, tone, &source, levels);
            (
                chain.run(&mut encoder, &mut None),
                tone_scale(weight, levels),
            )
        });
        let tone = self.tonemap.as_mut().expect("made above");
        tone.set_exposure(&self.queue, exposure);
        tone.set_bloom_scale(&self.queue, bloom.as_ref().map_or(0.0, |b| b.1));
        let pipeline = tone.pipeline(false, true).clone();
        let group = self.world_scale.group_for(&self.device, &source);
        {
            let view = out.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bloom test"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, tone.group(), &[]);
            pass.set_bind_group(2, bloom.as_ref().map_or(tone.no_bloom(), |b| &b.0), &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.read_texture(&out, 4).as_chunks::<4>().0.to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authored(weight: f32) -> Bloom {
        Bloom {
            passes: 4,
            weight,
            threshold: 0.5,
        }
    }

    /// The default weight is used only when the map authors no bloom.
    #[test]
    fn default_weight_only_without_authored_bloom() {
        assert_eq!(physical_weight(None), DEFAULT_WEIGHT);
        for w in [0.25, 1.0, 1.05, 1.2] {
            assert_eq!(physical_weight(Some(authored(w))), w);
        }
        const { assert!(DEFAULT_WEIGHT > 0.0 && DEFAULT_WEIGHT < 1.0) };
    }

    #[test]
    fn scale_follows_weight_and_levels() {
        assert_eq!(tone_scale(0.0, 6), 0.0);
        assert_eq!(tone_scale(-1.0, 6), 0.0);
        assert!((tone_scale(1.2, 6) - STRENGTH * 0.2).abs() < 1e-7);
        assert!(tone_scale(1.0, 7) < tone_scale(1.0, 6));
    }

    #[test]
    fn levels_halve_from_half_size() {
        assert_eq!(level_size([1920, 1080], 0), [960, 540]);
        assert_eq!(level_size([1920, 1080], 5), [30, 16]);
        assert_eq!(level_size([3, 3], 4), [1, 1]);
    }
}
