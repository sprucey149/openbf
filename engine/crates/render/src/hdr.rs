//! The High tiers' HDR world (#198 step 2, `analysis/plan/GRAPHICS_TIERS.md`
//! section 5). With [`crate::Look::hdr`] the world draws into an Rgba16Float world
//! target with the world pipelines of an HDR key: the world shader's `HDR`
//! constant drops the display-space clamps at white on the glow, unscaled,
//! terrain and vertex-lit paths, so light above 1 survives. The fog lerp and
//! the sky domes keep their authored maths, in the same units. One tone-map
//! pass (`tonemap.rs`) then writes the sRGB frame, and the HUD draws after.
//!
//! The target stores display values (sRGB encoded, on past 1), not linear
//! light. The art was made for a display-space frame, and Medium blends its
//! sprites, terrain layers, grass, water and shadows there; until 2026-12-21
//! this target held linear light and those passes combined differently (a teal
//! ball at the Death Star reactor, faint post beams, dark shade). They take
//! their display entry points here, into the target's own plain view. The
//! draws Medium blends in linear light (translucent models, the sky's hulls,
//! the energy dome) take the nearest display form ([`blend_mode`]). The sky's
//! back layers blend exactly, in a target of the frame's own format that the
//! map pass starts from ([`Renderer::draw_sky_back`]).
//!
//! The passes after the world (bloom, filter, softness, heat blur, sun flare,
//! underwater) draw in the HDR target too: each takes a twin pipeline for its
//! format, without the clamp at white. The authored bloom draws as at Medium;
//! at Physical (`bloom_physical.rs`) the tone map also adds a bloom of what is
//! above white.
//!
//! For a frame the HDR set takes the place of the frame's world set
//! ([`Renderer::render_scene`]), so every draw reads the frame's world
//! format from `self.world.key`.
//!
//! OpenGL refuses HDR: wgpu 27's GL backend caches one program per shader
//! and entry point, whatever the override constants, so an HDR twin would
//! run the program of its non-HDR pipeline (its clamps at white). Allow
//! it again once wgpu keys that cache on the constants.
//!
//! An adapter that cannot render to, blend or filter Rgba16Float, or whose
//! HDR world pipelines or tone map fail, draws without HDR and says so once.
//! The twins of the later passes (bloom composite, filter, particle blur,
//! water reflection and the like) are built on first use inside a frame,
//! outside that check; the format checks above make a failure there unlikely.
//! Medium and Low never take any of it: their pipelines and targets are as before.

use crate::pass_key::PassKey;
use crate::tonemap::{TonemapState, HDR_FORMAT};
use crate::Renderer;

/// Why an adapter cannot draw the HDR world, from Rgba16Float's features.
pub(crate) fn refusal(features: wgpu::TextureFormatFeatures) -> Option<&'static str> {
    use wgpu::TextureFormatFeatureFlags as F;
    if !features
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
    {
        Some("Rgba16Float is not a render target here")
    } else if !features.flags.contains(F::BLENDABLE) {
        Some("Rgba16Float cannot blend here")
    } else if !features.flags.contains(F::FILTERABLE) {
        Some("Rgba16Float cannot be filtered here")
    } else {
        None
    }
}

/// Why OpenGL cannot draw the HDR world (the module notes), or none.
pub(crate) fn gl_refusal(gl: bool) -> Option<&'static str> {
    gl.then_some("OpenGL: its shader programs ignore the HDR constant")
}

/// The world shader's `HDR_BLEND` for a pipeline that blends in linear light
/// at Medium: its entry point then gives the display form of that blend for
/// the premultiplied state. None for one that paints, that already blends
/// display values, or that works out its own add.
pub(crate) fn blend_mode(fs: &str, blend: Option<wgpu::BlendState>) -> Option<f64> {
    use wgpu::BlendFactor as F;
    if fs.contains("_display") || matches!(fs, "fs_spec" | "fs_terrain_light") {
        return None;
    }
    let color = blend?.color;
    match (color.src_factor, color.dst_factor) {
        (F::SrcAlpha, F::OneMinusSrcAlpha) => Some(1.0),
        // The additive entry points hand over straight alpha in HDR.
        (F::SrcAlpha | F::One, F::One) => Some(2.0),
        (F::One, F::OneMinusSrcAlpha) => Some(3.0),
        _ => None,
    }
}

impl Renderer {
    /// Whether the world draws in HDR: the look asks, the HDR pipelines and
    /// tone map were built, and HDR was not refused (a test's tone map,
    /// tonemap_row, can exist without it).
    pub fn hdr(&self) -> bool {
        self.look.hdr && self.tonemap.is_some() && !self.hdr_refused
    }

    /// The frame's world key in HDR. Outside a frame `self.world` is the
    /// frame's own set.
    pub(crate) fn hdr_key(&self) -> PassKey {
        self.world.key.with_color(HDR_FORMAT).with_hdr(true)
    }

    /// Build the HDR world sets and the tone map when the look first asks
    /// (from `set_look`, after MSAA and point lights): the 1-sample set and
    /// the map pass's key. Kept for the session. A refusal is said once.
    pub(crate) fn prepare_hdr(&mut self) {
        if !self.look.hdr || self.hdr_refused {
            return;
        }
        let features = crate::pass_key::format_features(&self.adapter, &self.device, HDR_FORMAT);
        let base = self.hdr_key();
        let map = base
            .with_samples(self.msaa())
            .with_pixel_lights(self.pixel_lights())
            .with_ao(self.ao() != crate::Ao::Off);
        let gl = self.adapter_info.backend == wgpu::Backend::Gl;
        let why = gl_refusal(gl)
            .or_else(|| refusal(features))
            .map(str::to_string)
            .or_else(|| (!self.supports(map)).then(|| format!("cannot draw {map:?}")));
        let why = why.or_else(|| {
            [
                base,
                base.with_pixel_lights(map.pixel_lights),
                map.with_ao(false),
                map,
            ]
            .into_iter()
            .find_map(|k| self.prepare_pass(k).err())
            .map(|e| e.to_string())
        });
        let why = why.or_else(|| {
            if self.tonemap.is_some() {
                return None;
            }
            self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let state = TonemapState::new(
                &self.device,
                &self.queue,
                self.world_scale.layout(),
                self.format,
            );
            match pollster::block_on(self.device.pop_error_scope()) {
                Some(e) => Some(format!("tone map: {e}")),
                None => {
                    self.tonemap = Some(state);
                    self.upload_pack_grade();
                    None
                }
            }
        });
        if why.is_none() {
            for samples in [1, map.samples] {
                self.world_scale.sky_pipeline(&self.device, samples);
            }
        }
        if let Some(why) = why {
            eprintln!("render: HDR is off ({why}); the world draws as Medium does");
            self.hdr_refused = true;
        }
    }

    /// How many shells of `solid` make the back of the sky in an HDR frame:
    /// those before the first depth-tested hull. They stack several
    /// translucent layers that Medium blends in linear light, which a target
    /// of display values cannot do, so [`Renderer::draw_sky_back`] draws them
    /// with the frame's own set and the map pass starts from the result.
    pub(crate) fn sky_back_count(&self, solid: &[usize]) -> usize {
        match self.world.key.hdr && self.world_sets.contains_key(&self.own_key()) {
            true => solid
                .iter()
                .position(|&slot| self.sky[slot].depth)
                .unwrap_or(solid.len()),
            false => 0,
        }
    }

    /// The frame's own key while the HDR set is in its place.
    fn own_key(&self) -> PassKey {
        self.world.key.with_color(self.format).with_hdr(false)
    }

    /// Draw the first `count` shells of `solid`, and the stars among them,
    /// into `target` (the frame's format). Returns the draw calls.
    pub(crate) fn draw_sky_back(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &crate::world_scale::WorldTarget,
        solid: &[usize],
        count: usize,
        star_count: u32,
        clear: [f64; 4],
    ) -> u32 {
        let set = &self.world_sets[&self.own_key()];
        let mut draw_calls = 0;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sky back"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear[0],
                        g: clear[1],
                        b: clear[2],
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            // The sky pipelines name a depth format; none of these tests it.
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, &self.globals_bg, &[]);
        let next = solid.get(count).copied().unwrap_or(self.sky.len());
        for slot in solid[..count].iter().copied().chain([next]) {
            if slot == self.stars.slot.min(self.sky.len()) {
                draw_calls += self.draw_stars(&mut pass, &set.star_pipeline, star_count);
            }
            if slot != next {
                let shell = &self.sky[slot];
                let (lit, mode) = (usize::from(shell.lit), Self::sky_mode(shell).index());
                pass.set_vertex_buffer(1, self.instance_buf.slice(..));
                draw_calls += self.draw_sky_slot(&mut pass, slot, &set.sky_pipelines[0][lit][mode]);
            }
        }
        draw_calls
    }

    /// One view (`frame/submit.rs` `draw_scene`), with the HDR set in place
    /// of the frame's for its length when the world draws in HDR.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_scene(
        &mut self,
        camera: &crate::Camera,
        projection: crate::ViewProjection,
        draws: &[crate::DrawCmd],
        skinned: &[crate::SkinnedDrawCmd],
        clear: [f64; 4],
        overlay: Option<crate::OverlayFn<'_>>,
        external: Option<&crate::FrameTarget>,
        clear_shadows: bool,
        slot: Option<crate::ViewSlot>,
    ) -> Result<(), crate::RenderError> {
        let frame_key = self.hdr_swap_in();
        let result = self.draw_scene(
            camera,
            projection,
            draws,
            skinned,
            clear,
            overlay,
            external,
            clear_shadows,
            slot,
        );
        if let Some(key) = frame_key {
            let set = self.world_sets.remove(&key).expect("the frame's set");
            let hdr = std::mem::replace(&mut self.world, set);
            self.world_sets.insert(hdr.key, hdr);
        }
        result
    }

    /// Put the HDR set in place for a frame; the frame's own key to put back.
    fn hdr_swap_in(&mut self) -> Option<PassKey> {
        if !self.hdr() {
            return None;
        }
        let key = self.hdr_key();
        let set = self.world_sets.remove(&key)?;
        let own = std::mem::replace(&mut self.world, set);
        let own_key = own.key;
        self.world_sets.insert(own_key, own);
        let (sun, sky) = (self.lighting.sun_color, self.lighting.ambient_sky);
        let stops = self.pack_look.exposure_stops;
        if let Some(t) = &mut self.tonemap {
            t.set_light(&self.queue, sun, sky, stops);
        }
        Some(own_key)
    }

    /// Draw the frame's world target into the frame (`frame/submit.rs`):
    /// tone mapped in an HDR frame (with the physical bloom first when the
    /// look asks, `bloom_physical.rs`), else upscaled, with FXAA when asked.
    /// Returns the GPU timer's label.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn present_world(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &crate::world_scale::WorldTarget,
        frame: &wgpu::TextureView,
        rect: Option<[u32; 4]>,
        clear: bool,
        fxaa: bool,
        ab: crate::FrameAb,
        timer: &mut Option<crate::gpu_timer::GpuTimer>,
    ) -> &'static str {
        #[cfg(feature = "test-support")]
        if self.world.key.hdr {
            self.last_hdr_world = Some(target.texture.clone());
        }
        let bloom = match self.physical_bloom_now() && !ab.skips("bloom") {
            true => self.physical_bloom_pass(encoder, &target.texture, timer),
            false => None,
        };
        let scale = &self.world_scale;
        match self.tonemap.as_mut().filter(|_| self.world.key.hdr) {
            Some(tone) => {
                tone.set_bloom_scale(&self.queue, bloom.as_ref().map_or(0.0, |b| b.1));
                let pipeline = tone.pipeline(fxaa, !ab.skips("grade"));
                let groups = [
                    tone.group(),
                    bloom.as_ref().map_or(tone.no_bloom(), |b| &b.0),
                ];
                scale.tonemap_into(encoder, target, frame, rect, clear, pipeline, &groups);
                "tone map"
            }
            None => {
                scale.upscale_into(encoder, target, frame, rect, clear, fxaa);
                if fxaa {
                    "fxaa"
                } else {
                    "upscale"
                }
            }
        }
    }

    /// The exposure the tone map uses for the current lighting and pack look.
    pub fn hdr_exposure(&self) -> f32 {
        crate::tonemap::exposure_for(self.lighting.sun_color, self.lighting.ambient_sky)
            * self.pack_look.exposure_stops.exp2()
    }

    /// Tests only: the last HDR world target, read back: display values, RGBA.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn read_hdr_world(&self) -> Option<(Vec<[f32; 4]>, u32, u32)> {
        let t = self.last_hdr_world.as_ref()?;
        let (w, h) = (t.width(), t.height());
        let bytes = self.read_texture(t, 8);
        let half = |b: &[u8]| half_to_f32(u16::from_le_bytes([b[0], b[1]]));
        let px = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|p| [0, 2, 4, 6].map(|i| half(&p[i..i + 2])))
            .collect();
        Some((px, w, h))
    }

    /// Tests only: the tone map pass over a row of HDR texels at `exposure`
    /// (FXAA off, the grade when `grade`), read back as 8-bit sRGB.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn tonemap_row(&mut self, texels: &[[f32; 3]], exposure: f32, grade: bool) -> Vec<[u8; 4]> {
        let n = texels.len() as u32;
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
            "tone map test row",
            [n, 1],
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
                bytes_per_row: Some(n * 8),
                rows_per_image: None,
            },
            source.size(),
        );
        let out = crate::resources::texture_2d(
            &self.device,
            "tone map test out",
            [n, 1],
            self.format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            &[],
        );
        let tonemap = self.tonemap.as_mut().expect("made above");
        tonemap.set_exposure(&self.queue, exposure);
        tonemap.set_bloom_scale(&self.queue, 0.0);
        let pipeline = tonemap.pipeline(false, grade).clone();
        let group = self.world_scale.group_for(&self.device, &source);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let view = out.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("tone map test"),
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
            pass.set_bind_group(1, tonemap.group(), &[]);
            pass.set_bind_group(2, tonemap.no_bloom(), &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.read_texture(&out, 4).as_chunks::<4>().0.to_vec()
    }

    /// Tests only: a whole 2D texture's bytes, `bpp` a texel, rows unpadded.
    #[cfg(feature = "test-support")]
    pub(crate) fn read_texture(&self, t: &wgpu::Texture, bpp: u32) -> Vec<u8> {
        let (w, h) = (t.width(), t.height());
        let row = w * bpp;
        let padded = row.div_ceil(256) * 256;
        let buffer = crate::resources::buffer(
            &self.device,
            "hdr readback",
            u64::from(padded) * u64::from(h),
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            t.size(),
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity((row * h) as usize);
        for r in 0..h as usize {
            let s = r * padded as usize;
            out.extend_from_slice(&data[s..s + row as usize]);
        }
        drop(data);
        buffer.unmap();
        out
    }
}

/// An IEEE half's value.
#[cfg(any(test, feature = "test-support"))]
fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let man = f32::from(h & 0x3ff);
    sign * match exp {
        0 => man * (-24f32).exp2(),
        31 => f32::INFINITY,
        _ => (1.0 + man / 1024.0) * ((exp - 15) as f32).exp2(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{TextureFormatFeatureFlags as F, TextureUsages as U};

    #[test]
    fn hdr_needs_a_blendable_filterable_target() {
        let f = |usages, flags| wgpu::TextureFormatFeatures {
            allowed_usages: usages,
            flags,
        };
        assert!(refusal(f(U::RENDER_ATTACHMENT, F::BLENDABLE | F::FILTERABLE)).is_none());
        assert!(refusal(f(U::TEXTURE_BINDING, F::BLENDABLE | F::FILTERABLE)).is_some());
        assert!(
            refusal(f(U::RENDER_ATTACHMENT, F::FILTERABLE)).is_some_and(|w| w.contains("blend"))
        );
        assert!(refusal(f(U::RENDER_ATTACHMENT, F::BLENDABLE)).is_some());
    }

    /// Which linear blends take a display form, and which are left alone.
    #[test]
    fn linear_blends_take_their_display_form() {
        use wgpu::{BlendComponent, BlendState};
        let add = |src_factor| BlendState {
            color: BlendComponent {
                src_factor,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: BlendComponent::REPLACE,
        };
        let over = Some(BlendState::ALPHA_BLENDING);
        assert_eq!(blend_mode("fs_main", None), None);
        assert_eq!(blend_mode("fs_main", over), Some(1.0));
        let straight = Some(add(wgpu::BlendFactor::SrcAlpha));
        assert_eq!(blend_mode("fs_blend_fade_px", straight), Some(2.0));
        let premultiplied = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        assert_eq!(blend_mode("fs_atmosphere", premultiplied), Some(3.0));
        // Medium already blends these as display values.
        for fs in ["fs_water_display", "fs_bolt_glow_display_soft"] {
            assert_eq!(blend_mode(fs, over), None, "{fs}");
        }
        let one = Some(add(wgpu::BlendFactor::One));
        assert_eq!(blend_mode("fs_spec", one), None);
        assert_eq!(blend_mode("fs_terrain_light", one), None);
    }

    #[test]
    fn halves_round_trip() {
        for v in [0.0f32, 1.0, 0.5, 2.0, 4.95, 16.0, 1e-5] {
            let back = half_to_f32(crate::tonemap::f16_bits(v));
            assert!((back - v).abs() <= v * 1e-3 + 1e-7, "{v} -> {back}");
        }
    }
}
