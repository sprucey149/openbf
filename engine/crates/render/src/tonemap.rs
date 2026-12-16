//! The High tiers' tone map (#198 step 2, `analysis/plan/GRAPHICS_TIERS.md`
//! section 5): one full-screen pass from the HDR world target to the frame.
//! Exposure, AgX, the colour grade LUT, then FXAA and the upscale, folded
//! into the pass the other tiers use for FXAA and the upscale
//! (`world_scale.rs`). The HUD draws after it.
//!
//! AgX is written from its published description (inset matrix, log2 over
//! a fixed range of stops, a polynomial sigmoid, outset matrix). The same
//! maths runs on the CPU here ([`agx`]): the GPU test holds the pass to it,
//! and [`exposure_for`] solves the map's exposure with it.
//!
//! Exposure is fixed per map from its key light (the sun plus the sky
//! ambient): the exposure that shows a mid grey surface under that light as
//! Medium shows it. No eye adaptation in this step.
//!
//! The grade is a 32^3 LUT of linear residuals over the display cube, so
//! the identity grade (all there is until the Sci-fi grade is made) adds
//! exactly zero and costs one fetch.
//!
//! At Physical bloom (`bloom_physical.rs`) the pass adds the chain's half-size
//! level to the world before AgX, scaled by the params' second word; at 0
//! it reads nothing and the output is as without bloom.

use glam::{Mat3, Vec3};

/// The HDR world target's format.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The grade LUT's side.
pub const LUT_SIZE: u32 = 32;

const MIN_EV: f32 = -12.47393;
const MAX_EV: f32 = 4.026069;

/// AgX's inset matrix (column major), as published.
fn inset() -> Mat3 {
    Mat3::from_cols_array(&[
        0.842_479_06,
        0.042_328_242,
        0.042_375_655,
        0.078_433_6,
        0.878_468_6,
        0.078_433_6,
        0.079_223_745,
        0.079_166_13,
        0.879_143,
    ])
}

/// The outset: the inset's inverse.
fn outset() -> Mat3 {
    inset().inverse()
}

fn sigmoid(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x
        - 0.00232
}

/// The CPU twin of the shader's `agx`: scene light `rgb` at `exposure` to
/// linear display light, each channel in 0..=1.
pub fn agx(rgb: [f32; 3], exposure: f32) -> [f32; 3] {
    let v = inset() * (Vec3::from(rgb) * exposure).max(Vec3::ZERO);
    let curve = |c: f32| {
        let l = c.max(1e-10).log2().clamp(MIN_EV, MAX_EV);
        sigmoid((l - MIN_EV) / (MAX_EV - MIN_EV))
            .clamp(0.0, 1.0)
            .powf(2.2)
    };
    let s = Vec3::new(curve(v.x), curve(v.y), curve(v.z));
    (outset() * s).clamp(Vec3::ZERO, Vec3::ONE).into()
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

/// The 8-bit sRGB frame byte the pass writes for scene light `rgb` with the
/// identity grade.
pub fn frame_byte(rgb: [f32; 3], exposure: f32) -> [u8; 3] {
    agx(rgb, exposure).map(|c| (encode(c).clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The reflectance of the grey the exposure anchors: brighter than a grey
/// card, so a bright map (snow) is not pressed into the AgX shoulder.
/// OURS, PROVISIONAL, measure: mean luma of the central half at High against
/// Medium at the tiers vantages, `golden_tiers high_hdr_grey_matches_medium`
/// (0.42 put all three within 4%, 2026-12-16).
pub const ANCHOR_GREY: f32 = 0.42;

/// Rec. 709 luma of linear light.
fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The exposure for a map lit by `sun` and `ambient_sky` (linear): a grey of
/// [`ANCHOR_GREY`] under that key light shows at High as Medium shows it.
pub fn exposure_for(sun: [f32; 3], ambient_sky: [f32; 3]) -> f32 {
    let key = (luma(sun) + luma(ambient_sky)).clamp(0.25, 4.0);
    let grey = ANCHOR_GREY * key;
    // Medium shows it as itself, clamped at white.
    let want = grey.min(1.0);
    let shown = |e: f32| luma(agx([grey; 3], e));
    // agx is monotonic in the exposure: bisect its log, within 1/4..4 so a
    // very bright key (whose grey AgX cannot reach) stays sane.
    let (mut lo, mut hi) = (-2.0f32, 2.0f32);
    for _ in 0..48 {
        let mid = 0.5 * (lo + hi);
        if shown(mid.exp2()) < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (0.5 * (lo + hi)).exp2()
}

/// The shader's `ToneParams`: exposure and the physical bloom's scale, then the two matrices as padded
/// columns.
fn params_words(exposure: f32, bloom: f32) -> [f32; 28] {
    let mut w = [0.0; 28];
    w[0] = exposure;
    w[1] = bloom;
    for (n, m) in [inset(), outset()].iter().enumerate() {
        for c in 0..3 {
            let col = m.col(c);
            let at = 4 + n * 12 + c * 4;
            w[at..at + 3].copy_from_slice(&col.to_array());
        }
    }
    w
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
    /// The exposure last written, and the light it came from.
    exposure: Option<([f32; 6], f32)>,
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
            (28 * 4) as u64,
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

    /// Write the exposure for `lighting` when it changed.
    pub fn set_light(&mut self, queue: &wgpu::Queue, sun: [f32; 3], sky: [f32; 3]) -> f32 {
        let light = [sun[0], sun[1], sun[2], sky[0], sky[1], sky[2]];
        if let Some((l, e)) = self.exposure {
            if l == light {
                return e;
            }
        }
        let e = exposure_for(sun, sky);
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
    fn the_matrices_keep_grey_grey_and_invert() {
        let m = inset();
        let g = m * Vec3::splat(0.5);
        assert!((g - Vec3::splat(0.5)).abs().max_element() < 1e-3, "{g}");
        let id = outset() * m;
        assert!((id.col(0) - Vec3::X).abs().max_element() < 1e-5);
    }

    #[test]
    fn agx_is_monotonic_and_bounded() {
        let mut last = -1.0;
        for i in 0..=400 {
            let v = i as f32 * 0.05;
            let c = agx([v; 3], 1.0);
            assert!(c.iter().all(|x| (0.0..=1.0).contains(x)));
            assert!(c[1] >= last - 1e-6, "{v}: {} < {last}", c[1]);
            last = c[1];
        }
        assert_eq!(frame_byte([0.0; 3], 1.0), [0, 0, 0]);
        assert!(frame_byte([16.0; 3], 1.0)[0] > 240);
    }

    #[test]
    fn mid_grey_shows_near_its_srgb_value() {
        // At exposure 1 AgX shows 0.18 at about display 0.5.
        let d = encode(agx([0.18; 3], 1.0)[1]);
        assert!((0.45..0.55).contains(&d), "{d}");
    }

    #[test]
    fn exposure_shows_the_anchor_as_medium_does() {
        for (sun, sky) in [
            ([0.8, 0.75, 0.7], [0.2, 0.22, 0.3]),
            ([1.5, 1.4, 1.2], [0.5, 0.5, 0.6]),
            ([0.0; 3], [0.05; 3]),
        ] {
            let e = exposure_for(sun, sky);
            let key = (luma(sun) + luma(sky)).clamp(0.25, 4.0);
            let grey = ANCHOR_GREY * key;
            let shown = luma(agx([grey; 3], e));
            if e >= 3.99 {
                assert!(shown < grey.min(1.0), "{e}: capped but reached");
                continue;
            }
            assert!(
                (shown - grey.min(1.0)).abs() < 1e-3,
                "{e}: {shown} vs {grey}"
            );
        }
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
