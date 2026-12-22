//! The DomeInfo frame filter (card BFLT, `analysis/re-glow.md` §3 `[O]`):
//! both games lift everything brighter than a threshold over the finished
//! 3D frame, before the HUD — the whole-frame brightening every BF1 map
//! (and BF2 TAT2) shows on the PS2.
//!
//! What the PS2 does (B1 `FUN_0049fe60`, B2 `FUN_00585890`): nothing while
//! `Intensity` < 1; else the frame is boxed 2:1 to 256×224, `Threshold` is
//! subtracted (GS ALPHA 0x62, clamped at 0), two sub-pixel blur steps, and
//! `Intensity`/128 of the result is added back over the frame (ALPHA 0x68)
//! — per channel, in the GS's display bytes. Measured on the PS2 (§3.3):
//! `out = min(255, v + I/128 · up2(max(0, box2(v) − T)))` predicts the
//! filtered frame within mean |d| 1.6–3.9.
//!
//! The port runs it at native resolution: the low-pass is a box of
//! `height/224` pixels centred on each pixel ([`box_side`]), averaged in two
//! 1-D passes (card ISPF): the row means into a 10-bit target, then the
//! column means - n linear samples a pixel, two texels each, not n² loads;
//! the same mean to the 8-bit result's rounding. Like the terrain light pass
//! (`terrain_light.rs`) it reads a COPY of the frame - in display units,
//! through a view without the sRGB suffix - and writes the colour over the
//! target (`FRAME_WRITES`: the alpha plane stays as the scene left it). A
//! window whose surface cannot be copied draws no filter
//! (said once on stderr).
//!
//! At half size (`Look::half_filter`, the Low tier) the low-pass is built as
//! the PS2 built it, from the frame boxed 2:1: half-size rows, half-size
//! columns, then the full-size threshold and add with one linear read of
//! the half low-pass. Three passes, but the two box passes touch a quarter
//! of the pixels.

use crate::bindings;
use crate::Renderer;

/// A map's filter as authored (`manifest::ManifestFilter`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameFilter {
    /// `Threshold`, a display byte 0..255.
    pub threshold: f32,
    /// `Intensity`; the gain is `intensity / 128`.
    pub intensity: f32,
}

/// The widest box the pass averages (a 2688-line target).
const MAX_BOX: u32 = 12;

/// The low-pass box's side in output pixels for a `height`-line target:
/// one PS2 half-scale pixel (448 display lines / 224) at this resolution.
pub fn box_side(height: u32) -> u32 {
    ((height as f32 / 224.0).round() as u32).clamp(1, MAX_BOX)
}

/// The half-size low-pass's box side in half texels for a `height`-line
/// target (`Look::half_filter`): one PS2 half-scale pixel at half size, so
/// 1 at the PS2's 448 lines, where the 2 x 2 boxing alone is the PS2's.
pub(crate) fn half_box_side(height: u32) -> u32 {
    box_side(height.div_ceil(2))
}

/// The shader's `FilterParams`.
fn params(f: &FrameFilter, height: u32) -> [f32; 4] {
    [
        f.threshold / 255.0,
        f.intensity / 128.0,
        box_side(height) as f32,
        0.0,
    ]
}

/// The format of the row pass's target: display units, row means of
/// 8-bit bytes held within 1/8 of a byte by 10 bits a channel - half the
/// bytes of a half-float target, which the iGPU's bandwidth shows.
const ROWS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;

/// The frame's copy and the earlier passes' targets for one target size.
struct FilterDest {
    copy: wgpu::Texture,
    /// Where the copy is made plain (no texture view formats, OpenGL), a
    /// second copy in the frame's own format for the sRGB reads.
    frame_copy: Option<wgpu::Texture>,
    /// The passes before the last, each its target and bind group: the row
    /// means, or at half size the half rows and the half columns. The first
    /// reads the copy's display bytes, the next the one before.
    mids: Vec<(wgpu::TextureView, wgpu::BindGroup)>,
    /// The last pass reads the copy and the last mid target.
    bg: wgpu::BindGroup,
    w: u32,
    h: u32,
    half: bool,
}

/// The half-size passes' pipelines, built when a look first turns them on
/// ([`FilterState::set_half`]).
struct HalfPipelines {
    rows: wgpu::RenderPipeline,
    cols: wgpu::RenderPipeline,
    out: wgpu::RenderPipeline,
}

/// The pass's per-renderer state.
pub(crate) struct FilterState {
    pub filter: Option<FrameFilter>,
    pub(crate) softness: f32,
    rows_pipeline: wgpu::RenderPipeline,
    pipeline: wgpu::RenderPipeline,
    rows_bgl: wgpu::BindGroupLayout,
    bgl: wgpu::BindGroupLayout,
    params_buf: wgpu::Buffer,
    /// Two texels a sample (`box_sum` in the shader).
    sampler: wgpu::Sampler,
    dests: Vec<FilterDest>,
    copyable: bool,
    warned: bool,
    /// Draw from a half-size low-pass ([`FilterState::set_half`]).
    half: bool,
    half_pipelines: Option<HalfPipelines>,
    /// The HDR world's twins (`hdr.rs`): full size, then half size.
    hdr_pipelines: Option<(HdrPipelines, HalfPipelines)>,
    shader: wgpu::ShaderModule,
}

/// The full-size passes with the shader's `HDR` constant on.
struct HdrPipelines {
    rows: wgpu::RenderPipeline,
    out: wgpu::RenderPipeline,
}

impl FilterState {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat, copyable: bool) -> Self {
        let params_entry = bindings::uniform_layout(1, wgpu::ShaderStages::FRAGMENT, false, None);
        let sampler_entry = bindings::sampler_layout(4);
        let rows_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame filter rows bgl"),
            entries: &[
                params_entry,
                bindings::texture_layout(2, true),
                sampler_entry,
            ],
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame filter bgl"),
            entries: &[
                bindings::texture_layout(0, true),
                params_entry,
                bindings::texture_layout(2, true),
                bindings::texture_layout(3, true),
                sampler_entry,
            ],
        });
        let sampler = crate::made::sampler(
            device,
            &wgpu::SamplerDescriptor {
                label: Some("frame filter pair sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            },
        );
        let shader = crate::made::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("frame filter shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("filter.wgsl").into()),
            },
        );
        let rows_pipeline = build_pipeline(
            device,
            &shader,
            "frame filter rows pipeline",
            &rows_bgl,
            "fs_filter_rows",
            ROWS_FORMAT,
        );
        let pipeline = build_pipeline(
            device,
            &shader,
            "frame filter pipeline",
            &bgl,
            "fs_filter",
            format,
        );
        let params_buf = crate::resources::buffer(
            device,
            "frame filter params",
            16,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        Self {
            filter: None,
            softness: 0.0,
            rows_pipeline,
            pipeline,
            rows_bgl,
            bgl,
            params_buf,
            sampler,
            dests: Vec::new(),
            copyable,
            warned: false,
            half: false,
            half_pipelines: None,
            hdr_pipelines: None,
            shader,
        }
    }

    /// Draw from a half-size low-pass or a full-size one. The half pipelines
    /// are built here, not mid-frame: the quality ladder turns this on when
    /// frames are already late. The targets are rebuilt at the next frame
    /// that draws the pass; the full-size ones stay cached for a switch back.
    pub(crate) fn set_half(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        half: bool,
    ) {
        if half {
            self.half_pipelines(device, format);
        }
        self.half = half;
    }

    /// Whether the pass has a strength set (the softness pass).
    pub(crate) fn is_on(&self) -> bool {
        self.softness > 0.0
    }

    /// Build the HDR twins once (`hdr.rs`). The half columns read the half
    /// rows' display units, so they are the plain pipeline.
    fn hdr_pipelines(&mut self, device: &wgpu::Device) {
        if self.hdr_pipelines.is_some() {
            return;
        }
        let (shader, rows_bgl, bgl) = (&self.shader, &self.rows_bgl, &self.bgl);
        let on = [("HDR", 1.0)];
        let hdr = crate::tonemap::HDR_FORMAT;
        let build = |label, layout, fs, format| {
            build_pipeline_with(device, shader, label, layout, fs, format, &on)
        };
        let full = HdrPipelines {
            rows: build(
                "frame filter rows hdr",
                rows_bgl,
                "fs_filter_rows",
                ROWS_FORMAT,
            ),
            out: build("frame filter hdr", bgl, "fs_filter", hdr),
        };
        let half = HalfPipelines {
            rows: build(
                "frame filter half rows hdr",
                rows_bgl,
                "fs_filter_half_rows",
                ROWS_FORMAT,
            ),
            cols: build_pipeline(
                device,
                shader,
                "frame filter half columns",
                rows_bgl,
                "fs_filter_half_cols",
                ROWS_FORMAT,
            ),
            out: build("frame filter half hdr", bgl, "fs_filter_half", hdr),
        };
        self.hdr_pipelines = Some((full, half));
    }

    fn half_pipelines(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> &HalfPipelines {
        let (shader, rows_bgl, bgl) = (&self.shader, &self.rows_bgl, &self.bgl);
        self.half_pipelines.get_or_insert_with(|| {
            let build = |label, layout, fs, format| {
                build_pipeline(device, shader, label, layout, fs, format)
            };
            HalfPipelines {
                rows: build(
                    "frame filter half rows pipeline",
                    rows_bgl,
                    "fs_filter_half_rows",
                    ROWS_FORMAT,
                ),
                cols: build(
                    "frame filter half columns pipeline",
                    rows_bgl,
                    "fs_filter_half_cols",
                    ROWS_FORMAT,
                ),
                out: build("frame filter half pipeline", bgl, "fs_filter_half", format),
            }
        })
    }
}

/// One of the filter's full-target triangle pipelines.
fn build_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    label: &str,
    bgl: &wgpu::BindGroupLayout,
    fs: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    build_pipeline_with(device, shader, label, bgl, fs, format, &[])
}

/// [`build_pipeline`] with the shader's override `constants`.
fn build_pipeline_with(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    label: &str,
    bgl: &wgpu::BindGroupLayout,
    fs: &str,
    format: wgpu::TextureFormat,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[bgl],
        push_constant_ranges: &[],
    });
    crate::pipelines::PipelineDesc {
        label,
        layout: &layout,
        vs: "vs_filter",
        buffers: &[],
        fs,
        blend: None,
        depth_write: false,
        depth_compare: None,
    }
    .build_with_stencil(
        device,
        shader,
        format,
        constants,
        crate::pipelines::FRAME_WRITES,
        wgpu::StencilState::default(),
    )
}

impl Renderer {
    /// The map's frame filter, or `None` for no pass (card BFLT).
    pub fn set_frame_filter(&mut self, filter: Option<FrameFilter>) {
        self.filter.filter = filter;
    }

    pub fn set_softness(&mut self, strength: Option<f32>) {
        self.softness.softness = strength
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 128.0)
            / 128.0;
    }

    pub(crate) fn softness_wanted(&mut self) -> bool {
        Self::filter_state_wanted(&mut self.softness)
    }

    /// Whether this frame runs the filter: one set with a gain, and a
    /// target it can copy.
    pub(crate) fn filter_wanted(&mut self) -> bool {
        Self::filter_state_wanted(&mut self.filter)
    }

    fn filter_state_wanted(f: &mut FilterState) -> bool {
        let want = f.softness > 0.0 || f.filter.is_some_and(|p| p.intensity >= 1.0);
        if want && !f.copyable {
            if !f.warned {
                eprintln!("frame filter: the window surface cannot be copied; no filter pass");
                f.warned = true;
            }
            return false;
        }
        want
    }

    /// Upload the parameters and (re)build the copy for a `w`×`h` target.
    pub(crate) fn prepare_filter(&mut self, w: u32, h: u32) {
        Self::prepare_filter_state(
            &self.device,
            &self.queue,
            self.world.key.color,
            self.view_formats_ok,
            &mut self.filter,
            w,
            h,
        );
    }

    pub(crate) fn prepare_softness(&mut self, w: u32, h: u32) {
        Self::prepare_filter_state(
            &self.device,
            &self.queue,
            self.world.key.color,
            self.view_formats_ok,
            &mut self.softness,
            w,
            h,
        );
    }

    fn prepare_filter_state(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        view_formats: bool,
        f: &mut FilterState,
        w: u32,
        h: u32,
    ) {
        let p = f.filter.unwrap_or(FrameFilter {
            threshold: 0.0,
            intensity: 0.0,
        });
        let half = f.half;
        let mut words = params(&p, h);
        if half {
            words[2] = half_box_side(h) as f32;
        }
        words[3] = f.softness;
        queue.write_buffer(&f.params_buf, 0, bytemuck::cast_slice(&words));
        // Built already by set_half; a no-op then.
        if half {
            f.half_pipelines(device, format);
        }
        if format == crate::tonemap::HDR_FORMAT {
            f.hdr_pipelines(device);
        }
        if crate::resources::touch_cached(&mut f.dests, |d| {
            let made = d.frame_copy.as_ref().unwrap_or(&d.copy).format();
            (d.w, d.h, d.half, made) == (w, h, half, format)
        }) {
            return;
        }
        // The copy is read in display bytes: textureLoad through
        // disp_view returns them as stored.
        let usage = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING;
        let (copy, disp_view) = crate::resources::display_copy(
            device,
            "frame filter source",
            [w, h],
            format,
            usage,
            view_formats,
        );
        let frame_copy = (copy.format() != format).then(|| {
            crate::resources::texture_2d(
                device,
                "frame filter source sRGB",
                [w, h],
                format,
                usage,
                &[],
            )
        });
        let frame_view =
            frame_copy
                .as_ref()
                .unwrap_or(&copy)
                .create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    ..Default::default()
                });
        // The earlier passes: the row means at full size, or the half rows
        // and the half columns. Each reads the one before (the first the
        // copy's display bytes) through binding 2.
        let mids: &[(&str, [u32; 2])] = if half {
            let hs = [w.div_ceil(2), h.div_ceil(2)];
            &[
                ("frame filter half rows", hs),
                ("frame filter half columns", hs),
            ]
        } else {
            &[("frame filter rows", [w, h])]
        };
        let mut built: Vec<(wgpu::TextureView, wgpu::BindGroup)> = Vec::new();
        for &(label, size) in mids {
            let target = crate::resources::texture_2d(
                device,
                label,
                size,
                ROWS_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                &[],
            );
            let input = built.last().map_or(&disp_view, |m| &m.0);
            let bg = crate::made::bind_group(
                device,
                &wgpu::BindGroupDescriptor {
                    label: Some(&format!("{label} bg")),
                    layout: &f.rows_bgl,
                    entries: &[
                        bindings::entire_buffer(1, &f.params_buf),
                        bindings::texture_view(2, input),
                        bindings::sampler(4, &f.sampler),
                    ],
                },
            );
            built.push((
                target.create_view(&wgpu::TextureViewDescriptor::default()),
                bg,
            ));
        }
        let low_view = &built.last().expect("one earlier pass at least").0;
        let bg = crate::made::bind_group(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("frame filter bg"),
                layout: &f.bgl,
                entries: &[
                    bindings::texture_view(0, &frame_view),
                    bindings::entire_buffer(1, &f.params_buf),
                    bindings::texture_view(2, &disp_view),
                    bindings::texture_view(3, low_view),
                    bindings::sampler(4, &f.sampler),
                ],
            },
        );
        crate::resources::push_cached(
            &mut f.dests,
            FilterDest {
                copy,
                frame_copy,
                mids: built,
                bg,
                w,
                h,
                half,
            },
        );
    }

    /// Copy `src` (the finished 3D frame) and draw the filter over `view`:
    /// the row means, then the column means with the threshold and gain
    /// (at half size: the half rows, the half columns, then the threshold
    /// and gain).
    pub(crate) fn filter_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        view: &wgpu::TextureView,
    ) -> u32 {
        Self::filter_state_pass(&self.filter, encoder, src, view)
    }

    pub(crate) fn softness_pass(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        view: &wgpu::TextureView,
    ) -> u32 {
        Self::filter_state_pass(&self.softness, encoder, src, view)
    }

    fn filter_state_pass(
        f: &FilterState,
        encoder: &mut wgpu::CommandEncoder,
        src: &wgpu::Texture,
        view: &wgpu::TextureView,
    ) -> u32 {
        let Some(d) = f.dests.last() else {
            return 0;
        };
        let hdr = match (
            d.copy.format() == crate::tonemap::HDR_FORMAT,
            &f.hdr_pipelines,
        ) {
            (true, Some(p)) => Some(p),
            (true, None) => return 0,
            _ => None,
        };
        let (mid_pipes, last, labels): (Vec<&wgpu::RenderPipeline>, _, &[&str]) = if d.half {
            let Some(hp) = hdr.map(|p| &p.1).or(f.half_pipelines.as_ref()) else {
                return 0;
            };
            (
                vec![&hp.rows, &hp.cols],
                &hp.out,
                &[
                    "frame filter half rows pass",
                    "frame filter half columns pass",
                ],
            )
        } else {
            let (rows, out) = match hdr {
                Some((p, _)) => (&p.rows, &p.out),
                None => (&f.rows_pipeline, &f.pipeline),
            };
            (vec![rows], out, &["frame filter rows pass"])
        };
        let size = wgpu::Extent3d {
            width: d.w,
            height: d.h,
            depth_or_array_layers: 1,
        };
        for copy in std::iter::once(&d.copy).chain(&d.frame_copy) {
            encoder.copy_texture_to_texture(src.as_image_copy(), copy.as_image_copy(), size);
        }
        let passes = d
            .mids
            .iter()
            .zip(mid_pipes)
            .zip(labels)
            .map(|(((target, bg), pipeline), label)| (target, pipeline, bg, *label))
            .chain(std::iter::once((view, last, &d.bg, "frame filter pass")));
        let mut count = 0;
        for (target, pipeline, bg, label) in passes {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
            count += 1;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One PS2 half-scale pixel: 2 at the PS2's 448 lines, 3 at 720,
    /// 5 at 1080, capped.
    #[test]
    fn the_box_is_one_ps2_half_pixel() {
        assert_eq!(box_side(448), 2);
        assert_eq!(box_side(720), 3);
        assert_eq!(box_side(1080), 5);
        assert_eq!(box_side(100), 1);
        assert_eq!(box_side(8000), MAX_BOX);
        // At half size: the PS2's own 2 x 2 box at 448 lines.
        assert_eq!(half_box_side(448), 1);
        assert_eq!(half_box_side(1080), 2);
        assert_eq!(half_box_side(2160), 5);
    }

    /// TAT1's 50/50: threshold 50/255, gain 50/128.
    #[test]
    fn params_are_display_units() {
        let p = params(
            &FrameFilter {
                threshold: 50.0,
                intensity: 50.0,
            },
            720,
        );
        assert_eq!(p, [50.0 / 255.0, 50.0 / 128.0, 3.0, 0.0]);
    }
}
