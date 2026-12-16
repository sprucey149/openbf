//! 4x MSAA for the world (#198, High and Ultra; [`crate::Look::msaa`]).
//!
//! With 4 samples the map pass draws from the sky through the blend pass
//! into a 4-sample colour target and a 4-sample depth-stencil target, with
//! the 4-sample world pipelines (`pass_key.rs`). At the end of the blend
//! pass the colour resolves (the hardware's average) into the one-sample
//! world target, and the depth resolves into its depth by a small
//! full-screen pass (`msaa.wgsl`): a pixel whose samples lie on one plane
//! keeps their mean, which is the 1-sample depth at its centre; a pixel
//! across an edge keeps its nearest sample. The stencil is cleared.
//! Everything after that draws one sample as at 1x: the energy dome, bolts
//! and particles, the particle heat blur, the bloom gather and its depth
//! test, the sun flare, the frame filter, softness, underwater, overlays,
//! the upscale and FXAA.
//!
//! The passes inside the 4-sample part that read the scene, one approach
//! each:
//! - terrain lights and water refraction copy the opaque colour: the colour
//!   is resolved into the world target first and copied from there;
//! - the sun shadow composite samples the scene depth: the depth is resolved
//!   first and the composite samples that, drawing into the 4-sample
//!   colour; at an edge both sides take the nearer surface's shadow;
//! - vehicle and character stencil shadows (`shadow.rs`,
//!   `character_shadow.rs`) count their volumes per sample in the 4-sample
//!   stencil, with 4-sample pipelines.
//!
//! Alpha-tested foliage keeps its alpha test (no alpha to coverage).
//!
//! At 1 sample none of this exists and no pass is added. The renderer draws
//! 4 samples only where the adapter can ([`crate::Renderer::msaa`]): both
//! formats at 4 samples, the colour resolvable, texture view formats (the
//! world target needs them; OpenGL has none) and a 4-sample pipeline set
//! that builds without a validation error. Else it draws 1 and says why
//! once.

/// The 4-sample colour and depth of one world size. Handles, so a frame can
/// hold them while it draws.
#[derive(Clone)]
pub(crate) struct MsaaTarget {
    pub size: [u32; 2],
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    /// The depth resolve's input: the 4-sample depth, depth aspect only.
    depth_group: wgpu::BindGroup,
}

/// The depth resolve pipeline and the targets made so far.
pub(crate) struct MsaaState {
    depth_resolve: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    targets: Vec<MsaaTarget>,
    /// Frames drawn at 1 sample since the last 4-sample one.
    idle: u32,
}

/// The sample count MSAA draws with.
pub(crate) const SAMPLES: u32 = 4;

/// Frames at 1 sample before the 4-sample targets are freed: about 10 s at
/// 60 fps, the quality governor's wait before a step up. A bench that
/// switches MSAA every frame (OPENBF_FRAMEAB) keeps them, so it prices
/// drawing, not making targets.
pub(crate) const FREE_AFTER: u32 = 600;

impl MsaaState {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("msaa depth resolve"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: true,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("msaa depth resolve"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("msaa depth resolve"),
                source: wgpu::ShaderSource::Wgsl(include_str!("msaa.wgsl").into()),
            },
        );
        let depth_resolve = crate::made::render_pipeline(
            device,
            &wgpu::RenderPipelineDescriptor {
                label: Some("msaa depth resolve"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_full"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_depth"),
                    targets: &[],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::device::depth_format(device.features()),
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::Always,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            },
        );
        Self {
            depth_resolve,
            layout,
            targets: Vec::new(),
            idle: 0,
        }
    }

    /// The 4-sample targets of `size`, made on first use. The colour is
    /// `format` and lists `display` as a view, like the world target.
    pub fn target(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        display: Option<wgpu::TextureFormat>,
        size: [u32; 2],
    ) -> MsaaTarget {
        if let Some(t) = self
            .targets
            .iter()
            .find(|t| t.size == size && t.texture.format() == format)
        {
            return t.clone();
        }
        let extent = wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        };
        let make = |label, format, usage, views: &[wgpu::TextureFormat]| {
            crate::made::texture(
                device,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: SAMPLES,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: views,
                },
            )
        };
        let views: Vec<_> = display.into_iter().collect();
        let texture = make(
            "msaa world colour",
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
            &views,
        );
        let depth_texture = make(
            "msaa world depth",
            crate::device::depth_format(device.features()),
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            &[],
        );
        let depth_only = depth_texture.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let depth_group = crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("msaa depth resolve"),
                layout: &self.layout,
                entries: &[crate::bindings::texture_view(0, &depth_only)],
            },
        );
        let target = MsaaTarget {
            size,
            view: texture.create_view(&Default::default()),
            texture,
            depth: depth_texture.create_view(&Default::default()),
            depth_group,
        };
        self.targets.push(target.clone());
        target
    }

    /// Forget the targets: the window changed size, or MSAA has been off
    /// for [`FREE_AFTER`] frames.
    pub fn clear(&mut self) {
        self.targets.clear();
    }

    /// Resolve the 4-sample colour into `single` (the world target's view,
    /// same format): the hardware's average of the samples.
    pub fn resolve_color(
        encoder: &mut wgpu::CommandEncoder,
        ms: &MsaaTarget,
        single: &wgpu::TextureView,
    ) {
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("msaa colour resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &ms.view,
                resolve_target: Some(single),
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
    }

    /// Resolve the 4-sample depth into `single` (a one-sample depth-stencil
    /// view): the plane mean or the nearest sample (`msaa.wgsl`); the stencil is cleared.
    pub fn resolve_depth(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ms: &MsaaTarget,
        single: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("msaa depth resolve"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: single,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.depth_resolve);
        pass.set_bind_group(0, &ms.depth_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl crate::Renderer {
    /// The samples the world draws with: the look's, or 1 where the adapter
    /// cannot draw 4 (module docs).
    pub fn msaa(&self) -> u32 {
        if self.look.msaa >= SAMPLES && self.msaa.is_some() {
            SAMPLES
        } else {
            1
        }
    }

    /// Tests only: the frames at 1 sample before the 4-sample targets go.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn msaa_free_after(&self) -> u32 {
        FREE_AFTER
    }

    /// Tests only: how many 4-sample target sizes are held.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn msaa_targets(&self) -> usize {
        self.msaa.as_ref().map_or(0, |s| s.targets.len())
    }

    /// The 4-sample world pass key.
    pub(crate) fn msaa_key(&self) -> crate::PassKey {
        self.world.key.with_samples(SAMPLES)
    }

    /// Get MSAA ready when the look asks for it: the 4-sample world set, the
    /// shadow, sun shadow and water twins and the depth resolve, all built
    /// now rather than mid-frame. An adapter that cannot is told once and
    /// draws 1 sample from then on. The targets stay until MSAA has been
    /// off a while ([`Renderer::age_msaa`]).
    pub(crate) fn prepare_msaa(&mut self) {
        if self.look.msaa < SAMPLES || self.msaa.is_some() || self.msaa_refused {
            return;
        }
        let key = self.msaa_key();
        let why = match refusal(self.view_formats_ok, self.supports(key)) {
            Some(why) => Some(why.to_string()),
            None => self.prepare_pass(key).err().map(|e| e.to_string()),
        };
        let why = why.or_else(|| {
            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let state = MsaaState::new(&self.device);
            self.shadows.prepare_msaa(&self.device);
            self.water_reflect.prepare_msaa(&self.device);
            if let Some(s) = &self.sun_shadow {
                s.receivers(&self.device, SAMPLES);
            }
            match pollster::block_on(self.device.pop_error_scope()) {
                Some(e) => Some(format!("4-sample pipelines: {e}")),
                None => {
                    self.msaa = Some(state);
                    None
                }
            }
        });
        if let Some(why) = why {
            eprintln!("render: 4x MSAA is off ({why}); the world draws 1 sample");
            self.msaa_refused = true;
        }
    }

    /// Once a frame, at its first view: free the 4-sample colour and depth
    /// (about 100 MB at 1080p) once MSAA has been off for [`FREE_AFTER`]
    /// frames. The pipelines stay for when it comes back.
    pub(crate) fn age_msaa(&mut self) {
        let on = self.msaa() > 1;
        if let Some(s) = &mut self.msaa {
            s.idle = if on { 0 } else { s.idle.saturating_add(1) };
            if s.idle >= FREE_AFTER {
                s.clear();
            }
        }
    }
}

impl crate::Renderer {
    /// The one-sample colour a mid-frame copy reads (terrain lights, water
    /// refraction): `single` itself, with the 4-sample colour resolved into
    /// it first under MSAA.
    pub(crate) fn msaa_copy_source<'t>(
        encoder: &mut wgpu::CommandEncoder,
        ms: Option<&MsaaTarget>,
        single: &'t wgpu::Texture,
        single_view: &wgpu::TextureView,
    ) -> &'t wgpu::Texture {
        if let Some(ms) = ms {
            MsaaState::resolve_color(encoder, ms, single_view);
        }
        single
    }

    /// The one-sample depth a mid-frame pass samples (the sun shadow
    /// composite): `single` itself, with the 4-sample depth resolved into it
    /// first under MSAA.
    pub(crate) fn msaa_depth_source<'t>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ms: Option<&MsaaTarget>,
        single: &'t wgpu::TextureView,
    ) -> &'t wgpu::TextureView {
        if let (Some(ms), Some(state)) = (ms, &self.msaa) {
            state.resolve_depth(encoder, ms, single);
        }
        single
    }
}

/// Why an adapter cannot draw 4 samples, before any pipeline is built: no
/// texture view formats (OpenGL; the world target needs them), or no
/// 4-sample world formats ([`crate::Renderer::supports`]).
fn refusal(view_formats: bool, supports: bool) -> Option<&'static str> {
    if !view_formats {
        Some("this adapter has no texture view formats")
    } else if !supports {
        Some("this adapter cannot draw the world formats at 4 samples")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OpenGL (no view formats) and an adapter without 4-sample formats
    /// both draw 1 sample; only an adapter with both tries the pipelines.
    #[test]
    fn msaa_needs_view_formats_and_four_sample_formats() {
        assert!(refusal(false, true).is_some_and(|w| w.contains("view formats")));
        assert!(refusal(true, false).is_some_and(|w| w.contains("4 samples")));
        assert_eq!(refusal(true, true), None);
    }
}
