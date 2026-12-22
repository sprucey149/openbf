//! The High tiers' tone map (#198 step 2, `analysis/plan/GRAPHICS_TIERS.md`
//! section 5): one full-screen pass from the HDR world target to the frame.
//! Exposure, the shoulder, the colour grade LUT, then FXAA and the upscale,
//! folded into the pass the other tiers use for FXAA and the upscale
//! (`world_scale.rs`). The HUD draws after it.
//!
//! The world's textures, lights and blends are authored for the original's
//! display, and Medium shows them as they are, clipped at white. So the HDR
//! world stores display values, blended as Medium blends them, and the curve
//! ([`curve`]) works on them: each channel shows as Medium shows it
//! up to [`KNEE`], then rolls off to white by 2 - KNEE instead of clipping at
//! white. Light above white keeps its colour into the roll-off and the
//! physical bloom. A filmic curve (AgX until 2026-12-17) pressed the dark half
//! toward black and white toward grey on every map: display-referred content
//! has no headroom for its toe and shoulder. The GPU test holds the pass to
//! this CPU twin.
//!
//! Exposure is 1: the content is already exposed for the display. No eye
//! adaptation in this step.
//!
//! The grade is a 32^3 LUT of linear residuals over the display cube, so
//! the identity grade adds exactly zero and costs one fetch. A visual pack
//! may give a grade and a per-map exposure offset (`pack_look.rs`).
//!
//! At Physical bloom (`bloom_physical.rs`) the pass adds the chain's half-size
//! level to the world before the curve, scaled by the params' second word; at
//! 0 it reads nothing and the output is as without bloom.

/// The HDR world target's format.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The grade LUT's side.
pub const LUT_SIZE: u32 = 32;

/// Where the curve leaves the identity, in display units (sRGB encoded).
/// Medium clips at 1; from here the curve bends to meet white with slope 0
/// at 2 - KNEE. OURS, PROVISIONAL, measure: share of unsaturated pixels that
/// move against Medium, and highlights by eye, at the look-calls tiers
/// vantages (0.9 moves only the top tenth, 2026-12-17).
pub const KNEE: f32 = 0.9;

/// One display value through the shoulder: itself up to [`KNEE`], then a
/// parabola with slope 1 there that reaches 1 with slope 0 at 2 - KNEE.
fn shoulder(d: f32) -> f32 {
    if d >= 2.0 - KNEE {
        return 1.0;
    }
    let over = (d - KNEE).max(0.0);
    d - over * over / (4.0 * (1.0 - KNEE))
}

/// The CPU twin of the shader's `curve`: the world's display value `rgb` at
/// `exposure` (a factor on light) to the frame's, each channel in 0..=1.
pub fn curve(rgb: [f32; 3], exposure: f32) -> [f32; 3] {
    rgb.map(|c| match exposure == 1.0 {
        true => shoulder(c.max(0.0)),
        false => shoulder(encode(decode(c) * exposure)),
    })
}

/// A linear clear colour as the HDR world stores it.
pub(crate) fn encode_clear(c: [f64; 4]) -> [f64; 4] {
    let e = |v: f64| f64::from(encode(v as f32));
    [e(c[0]), e(c[1]), e(c[2]), c[3]]
}

/// sRGB encoding of linear `c` (clamped at 0).
pub fn encode(c: f32) -> f32 {
    let x = c.max(0.0);
    if x <= 0.003_130_8 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// sRGB decoding of display `c` (clamped at 0).
pub fn decode(c: f32) -> f32 {
    let x = c.max(0.0);
    if x <= 0.040_45 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// The 8-bit sRGB frame byte the pass writes for the world's display value
/// `rgb` with the identity grade.
pub fn frame_byte(rgb: [f32; 3], exposure: f32) -> [u8; 3] {
    curve(rgb, exposure).map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The exposure for a map lit by `sun` and `ambient_sky`: 1, since the
/// world is authored for the display as Medium shows it. The light stays an
/// argument for eye adaptation, replace: a measured adaptation step.
pub fn exposure_for(_sun: [f32; 3], _ambient_sky: [f32; 3]) -> f32 {
    1.0
}

/// The shader's `ToneParams`: exposure and the physical bloom's scale.
fn params_words(exposure: f32, bloom: f32) -> [f32; 4] {
    [exposure, bloom, 0.0, 0.0]
}

/// IEEE half of `v` (round to nearest even; no NaN in a grade).
pub(crate) fn f16_bits(v: f32) -> u16 {
    let b = v.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32 - 127 + 15;
    let man = b & 0x7f_ffff;
    if exp >= 31 {
        return sign | 0x7c00;
    }
    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        let m = man | 0x80_0000;
        let shift = (14 - exp) as u32;
        let half = m >> shift;
        let rest = m & ((1 << shift) - 1);
        let mid = 1 << (shift - 1);
        let up = rest > mid || (rest == mid && half & 1 == 1);
        return sign | (half as u16 + u16::from(up));
    }
    let half = ((exp as u32) << 10) | (man >> 13);
    let rest = man & 0x1fff;
    let up = rest > 0x1000 || (rest == 0x1000 && half & 1 == 1);
    sign | (half + u32::from(up)) as u16
}

/// The pass's pipelines and inputs for one frame format.
pub(crate) struct TonemapState {
    /// [fxaa][grade].
    pipelines: [[wgpu::RenderPipeline; 2]; 2],
    params: wgpu::Buffer,
    lut: wgpu::Texture,
    group: wgpu::BindGroup,
    /// The exposure last written, and the light and pack stops it came from.
    exposure: Option<([f32; 7], f32)>,
    /// The exposure and the bloom scale in the params now.
    words: [f32; 2],
    /// Group 2's layout: the physical bloom's half-size level (`bloom_physical.rs`).
    bloom_layout: wgpu::BindGroupLayout,
    /// Group 2 without bloom: one black texel (the scale is 0 then).
    no_bloom: wgpu::BindGroup,
}

impl TonemapState {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        world_layout: &wgpu::BindGroupLayout,
        format: wgpu::TextureFormat,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tone map layout"),
            entries: &[
                crate::bindings::uniform_layout(0, wgpu::ShaderStages::FRAGMENT, false, None),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                crate::bindings::sampler_layout(2),
            ],
        });
        let bloom_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tone map bloom layout"),
            entries: &[crate::bindings::texture_layout(0, true)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tone map"),
            bind_group_layouts: &[world_layout, &layout, &bloom_layout],
            push_constant_ranges: &[],
        });
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("tone map"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(
                        include_str!("world_scale.wgsl"),
                        include_str!("tonemap.wgsl")
                    )
                    .into(),
                ),
            },
        );
        let linear_out = if format.is_srgb() { 1.0 } else { 0.0 };
        let build = |fxaa: bool, grade: bool| {
            crate::pipelines::PipelineDesc {
                label: "tone map",
                layout: &pipeline_layout,
                vs: "vs_upscale",
                buffers: &[],
                fs: if fxaa {
                    "fs_tonemap_fxaa"
                } else {
                    "fs_tonemap"
                },
                blend: None,
                depth_write: false,
                depth_compare: None,
            }
            .build_with_stencil(
                device,
                &shader,
                format,
                &[
                    ("GRADE", if grade { 1.0 } else { 0.0 }),
                    ("LINEAR_OUT", linear_out),
                ],
                crate::pipelines::FRAME_WRITES,
                wgpu::StencilState::default(),
            )
        };
        let pipelines = [
            [build(false, false), build(false, true)],
            [build(true, false), build(true, true)],
        ];
        let params = crate::resources::buffer(
            device,
            "tone map params",
            (4 * 4) as u64,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let side = LUT_SIZE;
        let lut = crate::made::texture(
            device,
            &wgpu::TextureDescriptor {
                label: Some("grade lut"),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: side,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        let sampler = crate::made::sampler(
            device,
            &wgpu::SamplerDescriptor {
                label: Some("grade lut"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            },
        );
        let view = lut.create_view(&wgpu::TextureViewDescriptor::default());
        let group = crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("tone map inputs"),
                layout: &layout,
                entries: &[
                    crate::bindings::entire_buffer(0, &params),
                    crate::bindings::texture_view(1, &view),
                    crate::bindings::sampler(2, &sampler),
                ],
            },
        );
        let black = crate::resources::texture_2d(
            device,
            "tone map no bloom",
            [1, 1],
            HDR_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            &[],
        );
        queue.write_texture(
            black.as_image_copy(),
            &[0u8; 8],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: None,
            },
            black.size(),
        );
        let no_bloom = bloom_group(
            device,
            &bloom_layout,
            &black.create_view(&Default::default()),
        );
        let state = Self {
            pipelines,
            params,
            lut,
            group,
            exposure: None,
            words: [0.0; 2],
            bloom_layout,
            no_bloom,
        };
        state.upload_grade(queue, None);
        state
    }

    /// Install a grade: `residuals` (linear, r fastest then g then b, 32^3)
    /// added to the tone map's output, or `None` for the identity.
    pub fn upload_grade(&self, queue: &wgpu::Queue, residuals: Option<&[[f32; 3]]>) {
        let n = (LUT_SIZE * LUT_SIZE * LUT_SIZE) as usize;
        let mut bits = vec![0u16; n * 4];
        if let Some(r) = residuals.filter(|r| r.len() == n) {
            for (i, c) in r.iter().enumerate() {
                for k in 0..3 {
                    bits[i * 4 + k] = f16_bits(c[k]);
                }
            }
        }
        queue.write_texture(
            self.lut.as_image_copy(),
            bytemuck::cast_slice(&bits),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(LUT_SIZE * 8),
                rows_per_image: Some(LUT_SIZE),
            },
            self.lut.size(),
        );
    }

    /// Write the exposure for `lighting`, moved by a pack's `stops`
    /// (`pack_look.rs`), when it changed.
    pub fn set_light(
        &mut self,
        queue: &wgpu::Queue,
        sun: [f32; 3],
        sky: [f32; 3],
        stops: f32,
    ) -> f32 {
        let light = [sun[0], sun[1], sun[2], sky[0], sky[1], sky[2], stops];
        if let Some((l, e)) = self.exposure {
            if l == light {
                return e;
            }
        }
        let e = exposure_for(sun, sky) * stops.exp2();
        self.set_exposure(queue, e);
        self.exposure = Some((light, e));
        e
    }

    /// Write a fixed exposure (tests).
    pub fn set_exposure(&mut self, queue: &wgpu::Queue, exposure: f32) {
        self.words[0] = exposure;
        queue.write_buffer(
            &self.params,
            0,
            bytemuck::cast_slice(&params_words(exposure, self.words[1])),
        );
        self.exposure = None;
    }

    /// Write the physical bloom's scale when it changed (0: no bloom).
    pub fn set_bloom_scale(&mut self, queue: &wgpu::Queue, scale: f32) {
        if self.words[1] != scale {
            self.words[1] = scale;
            queue.write_buffer(&self.params, 4, bytemuck::bytes_of(&scale));
        }
    }

    /// Group 2 over a bloom level (`bloom_physical.rs`).
    pub fn bloom_group(&self, device: &wgpu::Device, view: &wgpu::TextureView) -> wgpu::BindGroup {
        bloom_group(device, &self.bloom_layout, view)
    }

    /// Group 2 when the frame has no physical bloom.
    pub fn no_bloom(&self) -> &wgpu::BindGroup {
        &self.no_bloom
    }

    pub fn pipeline(&self, fxaa: bool, grade: bool) -> &wgpu::RenderPipeline {
        &self.pipelines[usize::from(fxaa)][usize::from(grade)]
    }

    pub fn group(&self) -> &wgpu::BindGroup {
        &self.group
    }
}

fn bloom_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
) -> wgpu::BindGroup {
    crate::made::bind_group(
        device,
        &wgpu::BindGroupDescriptor {
            label: Some("tone map bloom"),
            layout,
            entries: &[crate::bindings::texture_view(0, view)],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_is_monotonic_and_bounded() {
        let mut last = -1.0;
        for i in 0..=400 {
            let v = i as f32 * 0.05;
            let c = curve([v; 3], 1.0);
            assert!(c.iter().all(|x| (0.0..=1.0).contains(x)));
            assert!(c[1] >= last, "{v}: {} < {last}", c[1]);
            last = c[1];
        }
        assert_eq!(frame_byte([0.0; 3], 1.0), [0, 0, 0]);
        assert_eq!(frame_byte([16.0; 3], 1.0), [255; 3]);
        // Smooth at the knee and at white.
        let at = |v: f32| curve([v; 3], 1.0)[0];
        assert!(((at(KNEE + 1e-3) - at(KNEE)) / 1e-3 - 1.0).abs() < 1e-2);
        assert!(at(2.0 - KNEE - 1e-3) > 0.999_99);
    }

    /// The bug of 2026-12-17: High pressed Medium's dark half toward black
    /// and white toward grey. Below the knee every byte, grey or coloured,
    /// shows at the map's exposure exactly as Medium writes it.
    #[test]
    fn below_the_knee_high_shows_what_medium_shows() {
        let top = (KNEE * 255.0).floor() as u8;
        let lights = [
            ([0.8, 0.75, 0.7], [0.2, 0.22, 0.3]),
            ([1.5, 1.4, 1.2], [0.5, 0.5, 0.6]),
            ([0.3, 0.3, 0.35], [0.1, 0.1, 0.15]),
        ];
        for (sun, sky) in lights {
            let e = exposure_for(sun, sky);
            for b in 0..=top {
                for px in [[b, b, b], [b, b / 2, b / 5], [b / 7, b / 3, b]] {
                    let shown = px.map(|v| f32::from(v) / 255.0);
                    assert_eq!(frame_byte(shown, e), px, "{px:?} at exposure {e}");
                }
            }
        }
        // Above it white rolls off instead of clipping, and stays near Medium.
        let white = frame_byte([1.0; 3], 1.0)[0];
        assert!((245..255).contains(&white), "{white}");
    }

    #[test]
    fn halves_round_like_the_gpu() {
        assert_eq!(f16_bits(0.0), 0);
        assert_eq!(f16_bits(1.0), 0x3c00);
        assert_eq!(f16_bits(-2.0), 0xc000);
        assert_eq!(f16_bits(0.5), 0x3800);
        assert_eq!(f16_bits(65504.0), 0x7bff);
        assert_eq!(f16_bits(1e9), 0x7c00);
        // The smallest subnormal.
        assert_eq!(f16_bits(5.960_464_5e-8), 1);
    }
}
