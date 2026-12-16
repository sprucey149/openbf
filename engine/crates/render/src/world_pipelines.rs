//! The world pass's pipelines as one set, built for one [`PassKey`]
//! (#198, `pass_key.rs`): opaque, mask, blend, water, the water's speckle,
//! the five `_fade` twins, the sky modes, the skinned opaque and blend
//! passes, the additive specular pass, the grass, the bolts, the stars and
//! BF2's terrain light pass. The frame's own key is built in `finish_init`;
//! `Renderer::prepare_pass` builds and keeps any other.
//!
//! Each is a `PipelineDesc` with the fields its pass moves. The shader
//! modules and layouts they share are made once ([`WorldShaders`]) and kept,
//! so a second key builds pipelines only.
//!
//! Not in the set: passes after the world (bloom, filter, HUD, world_scale)
//! keep their own formats, and the passes that own their state
//! (water_reflect's surface, the energy dome, vehicle and sun shadows) are
//! still built for the frame's key.

use crate::pass_key::PassKey;
use crate::pipelines::PipelineDesc;
use crate::{mesh::Instance, SkinnedVertex, Vertex};

/// The world's shader modules and pipeline layouts, made once.
pub(crate) struct WorldShaders {
    pub shader: wgpu::ShaderModule,
    pub grass_shader: wgpu::ShaderModule,
    pub bolt_shader: wgpu::ShaderModule,
    pub terrain_light_shader: wgpu::ShaderModule,
    /// The world module plus `shader_pixel_lights.wgsl`, made the first
    /// time a pixel-light key is built (`pixel_lights.rs`).
    pub pixel_shader: std::sync::OnceLock<wgpu::ShaderModule>,
    pub pipeline_layout: wgpu::PipelineLayout,
    pub skinned_layout: wgpu::PipelineLayout,
    pub spec_layout: wgpu::PipelineLayout,
    pub terrain_light_layout: wgpu::PipelineLayout,
}

impl WorldShaders {
    pub fn new(
        device: &wgpu::Device,
        globals_bgl: &wgpu::BindGroupLayout,
        texture_bgl: &wgpu::BindGroupLayout,
        palette_bgl: &wgpu::BindGroupLayout,
        spec_bgl: &wgpu::BindGroupLayout,
        terrain_light_bgl: &wgpu::BindGroupLayout,
    ) -> Self {
        // WORLD_WGSL (world_wgsl.rs) is the world's module; the pipelines
        // pick entry points out of it. The grass, the bolts and the terrain
        // light pass each build their own from it plus their file.
        let module = |label, source: String| {
            crate::made::shader_module(
                device,
                wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                },
            )
        };
        let layout = |label, groups: &[&wgpu::BindGroupLayout]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                push_constant_ranges: &[],
            })
        };
        Self {
            shader: module("map shader", crate::world_wgsl::WORLD_WGSL.into()),
            grass_shader: module(
                "grass shader",
                crate::world_wgsl::world_wgsl!("grass.wgsl").into(),
            ),
            bolt_shader: module(
                "bolt shader",
                crate::world_wgsl::world_wgsl!("grass.wgsl", "bolt.wgsl").into(),
            ),
            terrain_light_shader: module(
                "terrain light shader",
                crate::world_wgsl::world_wgsl!("terrain_light.wgsl").into(),
            ),
            pixel_shader: std::sync::OnceLock::new(),
            pipeline_layout: layout("map pipeline layout", &[globals_bgl, texture_bgl]),
            // The skinned passes add the palette at group 2.
            skinned_layout: layout(
                "skinned pipeline layout",
                &[globals_bgl, texture_bgl, palette_bgl],
            ),
            // The specular layout is the skinned one plus the table at
            // group 3; the world pass binds the palette at offset 0 and
            // never reads it.
            spec_layout: layout(
                "specular pipeline layout",
                &[globals_bgl, texture_bgl, palette_bgl, spec_bgl],
            ),
            terrain_light_layout: layout(
                "terrain light pipeline layout",
                &[globals_bgl, terrain_light_bgl],
            ),
        }
    }
}

/// The world's depth-writing pipelines with the shader's `CULLS` off, for a draw
/// that cannot discard this frame (`draw::may_discard`). A shader that may
/// discard writes depth only after it has shaded, so the next draw loses the
/// early reject its pixels would have had.
pub(crate) struct NoDiscard {
    pub opaque: wgpu::RenderPipeline,
    pub mask: wgpu::RenderPipeline,
    pub fade: wgpu::RenderPipeline,
    pub fade_mask: wgpu::RenderPipeline,
    pub terrain_layer: wgpu::RenderPipeline,
    pub water: wgpu::RenderPipeline,
    pub skinned: wgpu::RenderPipeline,
    pub fade_skinned: wgpu::RenderPipeline,
}

/// Every world-pass pipeline for one key.
pub(crate) struct WorldPipelines {
    /// What they were built for.
    pub key: PassKey,
    /// The non-sRGB view the display twins (water, speckle, terrain layers,
    /// grass, particles) draw through; `None` takes the linear entry points.
    pub display: Option<wgpu::TextureFormat>,
    pub pipeline: wgpu::RenderPipeline,
    /// The opaque pipeline through `fs_mask`: the same depth state and the
    /// same instanced sort, plus the shader's MASK test (`MASK_CUTOFF`).
    pub mask_pipeline: wgpu::RenderPipeline,
    /// Alpha-composited pass for materials the bake judged BLEND.
    pub blend_pipeline: wgpu::RenderPipeline,
    /// Unoccluded alpha-composited world overlays (`DrawLayer::Overlay`).
    pub overlay_pipeline: wgpu::RenderPipeline,
    pub additive_blend_pipeline: wgpu::RenderPipeline,
    pub fade_additive_blend_pipeline: wgpu::RenderPipeline,
    /// The WATER pass: alpha-composited with the depth WRITTEN and a
    /// `LessEqual` test - the PS2's near main water record. Used only by
    /// the twelve maps that ship a `WATR`.
    pub water_pipeline: wgpu::RenderPipeline,
    /// The water's SPECKLE layer (`DrawLayer::Speckle`): additive, depth
    /// tested `LessEqual`, no depth write.
    pub speckle_pipeline: wgpu::RenderPipeline,
    /// The `LOWR` sheet's pass (`DrawLayer::FarSheet`): the world pass's
    /// state with `fs_far_sheet` - unlit, tested at the sheet's own AREF.
    pub far_sheet_pipeline: wgpu::RenderPipeline,
    /// The terrain layers' pass (`DrawLayer::TerrainLayer`): src-alpha
    /// "over", `LessEqual`, no depth write, `fs_terrain_layer`.
    pub terrain_layer_pipeline: wgpu::RenderPipeline,
    /// The depth-writing passes again without `far_cull`'s discards.
    pub no_discard: NoDiscard,
    /// The five pipelines a map with a `FarFade` uses instead of
    /// `pipeline` / `mask_pipeline` / `blend_pipeline` / `skinned_pipeline` /
    /// `skinned_blend_pipeline`: the same state with the target BLENDED, so
    /// the fade alpha the `_fade` fragment entry points write composites the
    /// near scene over the sky already in the framebuffer. Nothing selects
    /// them on a map without a fade, so every other map's picture is
    /// bit-for-bit what it was.
    pub fade_pipeline: wgpu::RenderPipeline,
    pub fade_mask_pipeline: wgpu::RenderPipeline,
    pub fade_blend_pipeline: wgpu::RenderPipeline,
    pub fade_skinned_pipeline: wgpu::RenderPipeline,
    pub fade_skinned_blend_pipeline: wgpu::RenderPipeline,
    /// Sky pipelines indexed by depth, material lighting and SkyMode:
    /// domes paint the background; object hulls keep their depth.
    pub sky_pipelines: [[[wgpu::RenderPipeline; 2]; 2]; 2],
    // Skinned path: vs_skinned, with per-draw palettes at group 2.
    pub skinned_pipeline: wgpu::RenderPipeline,
    /// The skinned `DrawLayer::Blend` pass: `skinned_pipeline` composited,
    /// with the depth write OFF.
    pub skinned_blend_pipeline: wgpu::RenderPipeline,
    /// The specular second pass (`DrawLayer::Spec`, `specular.rs`):
    /// additive, every `Spec` draw skipped without a table.
    pub spec_pipeline: wgpu::RenderPipeline,
    /// `spec_pipeline` through `vs_spec_skinned`: a soldier's or a side
    /// model's second pass, skinned (queue SPEC2).
    pub spec_skinned_pipeline: wgpu::RenderPipeline,
    /// The grass patches (`grass.rs`, queue FOLGG): vs/fs `grass.wgsl`,
    /// blended, no depth write.
    pub grass_pipeline: wgpu::RenderPipeline,
    /// The laser bolts (`bolt.rs`, card FXB): the core's NORMAL and the
    /// glow's ADDITIVE pipeline (vs `grass.wgsl`, fs `bolt.wgsl`, no depth
    /// write); the particles draw with them too.
    pub bolt_core_pipeline: wgpu::RenderPipeline,
    pub atmosphere_pipeline: wgpu::RenderPipeline,
    pub bolt_glow_pipeline: wgpu::RenderPipeline,
    pub bolt_solid_pipeline: wgpu::RenderPipeline,
    pub leaf_cutout_pipeline: wgpu::RenderPipeline,
    pub particle_display: Option<crate::bolt::DisplayPipelines>,
    /// The sky's star field (`stars.rs`, issue #16): vs `grass.wgsl`, fs
    /// `fs_bolt_glow`, additive with no depth, in the sky pass.
    pub star_pipeline: wgpu::RenderPipeline,
    /// BF2's terrain light pass (`terrain_light.rs`, card FXBL): additive
    /// over the frame's copy, `LessEqual`, no depth write.
    pub terrain_light_pipeline: wgpu::RenderPipeline,
    /// The heat blur's character mask: stencil only, on the world depth.
    pub heat_character_mask: wgpu::RenderPipeline,
}

impl WorldPipelines {
    /// The pipelines in the set.
    pub fn count(&self) -> usize {
        // 28 single pipelines, 8 sky, 8 without discards, 5 display twins.
        let display = if self.particle_display.is_some() {
            5
        } else {
            0
        };
        28 + 8 + 8 + display
    }

    /// Every world pipeline for `key`. `display` is the non-sRGB view
    /// format the display twins draw through, or `None` for the linear
    /// entry points.
    pub fn build(
        device: &wgpu::Device,
        s: &WorldShaders,
        key: PassKey,
        display: Option<wgpu::TextureFormat>,
    ) -> Self {
        // A pixel-light key builds every world pipeline from the module with
        // the `_px` entry points; `PipelineDesc` picks them for the lit ones.
        let shader = match key.pixel_lights {
            true => s
                .pixel_shader
                .get_or_init(|| crate::pixel_lights::module(device)),
            false => &s.shader,
        };
        let pipeline_layout = &s.pipeline_layout;
        // Every pipeline below is PipelineDesc::world with one or two fields
        // moved; see PipelineDesc for the shape they share and why sharing
        // it is safe.
        let vb = [Vertex::layout(), Instance::rigid_layout()];
        let pipeline = PipelineDesc::world("map pipeline", pipeline_layout, &vb)
            .build_key(device, shader, key);

        // Mask pipeline: the opaque pipeline exactly, through `fs_mask` - the
        // alpha test (`MASK_CUTOFF`) is the ONLY difference, so masked draws keep depth
        // writes, keep the instanced (mesh, texture) sort and need no
        // ordering. The disc's cutouts: leaves, bamboo, banners, grates.
        let mask_pipeline = PipelineDesc {
            fs: "fs_mask",
            ..PipelineDesc::world("map mask pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);

        // Blend pipeline: the opaque pipeline with standard src-alpha
        // compositing and depth WRITES OFF (a transparent surface must not
        // occlude what is behind it), depth TEST still on so it is hidden by
        // solid geometry in front. `render_frame` sorts these draws far to near.
        let blend_pipeline = PipelineDesc {
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            ..PipelineDesc::world("map blend pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);
        let overlay_pipeline = PipelineDesc {
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::Always),
            ..PipelineDesc::world("map overlay pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let additive_blend_pipeline = PipelineDesc {
            blend: Some(additive),
            depth_write: false,
            ..PipelineDesc::world("map additive blend pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);
        let fade_additive_blend_pipeline = PipelineDesc {
            fs: "fs_blend_fade",
            blend: Some(additive),
            depth_write: false,
            ..PipelineDesc::world("map fade additive blend pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);

        // Water pipeline: the blend pipeline with the depth write BACK ON and
        // its own fragment entry point. The PS2's near main water layer is
        // ALPHA 0x44 over a depth-tested, depth-WRITTEN target (TEST 0x50000,
        // `analysis/re-water.md` sec. 1 [V]) - a translucent surface that still
        // occludes, which neither the opaque nor the blend pipeline spells.
        //
        // Depth compare is `LessEqual`, not `Less`, and that is the ocean's
        // doing: an `OceanEnable` map draws its foam layer as a SECOND draw of
        // the same surface at the same height, and the RE has both records
        // depth-tested (sec. 3 cit. 5, base 0x69c3c0 / foam 0x69c3e0) - so a
        // fragment at exactly the stored depth must pass, or the foam could
        // never appear. The water is the only pass that draws one surface
        // twice, and it is the only pipeline that relaxes the test.
        //
        // There is no `_fade` twin: this target is ALREADY blended, so
        // `fs_water` can fold the far fade into alpha unconditionally
        // (`far_fade` returns exactly 1.0 on a map with no fade, and 1.0
        // src-alpha blending over an opaque frame is a paint).
        let display_key = key.with_color(display.unwrap_or(key.color));
        let display_fs = |linear: &'static str, shown: &'static str| {
            if display.is_some() {
                shown
            } else {
                linear
            }
        };
        let water_fs = display_fs("fs_water", "fs_water_display");
        let water_pipeline = PipelineDesc {
            fs: water_fs,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..PipelineDesc::world("map water pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, display_key);

        // Speckle pipeline: the water's additive second layer (queue W3) -
        // the PS2's record 0x69c3b0, ALPHA 0x48 = Cs*As + Cd, TEST 0x51001,
        // depth-tested with NO depth write (`analysis/re-water.md` sec. 1 [V]).
        // `fs_speckle` writes Cs*As premultiplied, so the colour blend is
        // (One, One); the destination's alpha is kept. `LessEqual` for the
        // water's reason: the layer lies on the depth the water just wrote.
        // It carries its fade in its own entry point, as the water does, so
        // there is no `_fade` twin. The specular pass shares the blend.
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
        let speckle_pipeline = PipelineDesc {
            vs: "vs_speckle",
            fs: display_fs("fs_speckle", "fs_speckle_display"),
            blend: Some(additive),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..PipelineDesc::world("map speckle pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, display_key);

        // The `LOWR` far sheet (queue CLN5): the world pass's opaque state -
        // depth tested and written, no blend - with its own entry point,
        // `fs_far_sheet` (unlit, alpha-tested at AREF 0x10, fogged).
        let far_sheet_pipeline = PipelineDesc {
            fs: "fs_far_sheet",
            ..PipelineDesc::world("map far sheet pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);

        // The terrain LAYERS (card TALPH): GS ALPHA 0x44 = src-alpha "over"
        // (`analysis/re-terrain-layers.md` sec. 2.1), each layer drawn on the
        // triangles of the base terrain under it - hence `LessEqual`, the
        // water's reason - and writing no depth (the base already has).
        // `fs_terrain_layer` folds the far fade into alpha itself, so there
        // is no `_fade` twin.
        let terrain_fs = display_fs("fs_terrain_layer", "fs_terrain_layer_display");
        let terrain_layer_pipeline = PipelineDesc {
            fs: terrain_fs,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..PipelineDesc::world("map terrain layer pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, display_key);

        // The FADE pipelines - the world pass on a map that authors
        // `FarSceneRange(0)` (`render::FarFade`, `game::viewer::far_fade_from`).
        // Each is the twin of an opaque, blend or skinned pipeline (the two
        // skinned twins are built below, beside their bases) with the colour
        // target BLENDED - the blend bases already are, so their twins move
        // only the entry point - and the fragment entry point moved to the
        // `_fade` variant that writes the depth fade into alpha:
        //
        //   * `fade_pipeline` and `fade_mask_pipeline` keep depth WRITES ON.
        //     The geometry is opaque geometry - it still occludes what is
        //     behind it - and inside b it writes alpha 1, where src-alpha
        //     blending is exactly a paint. Only the b..c band composites.
        //   * `fade_blend_pipeline` is the blend pipeline with the fade folded
        //     into the material's own alpha (depth writes stay OFF).
        //
        // They are built with the set rather than lazily so a map switch
        // never compiles a pipeline mid-frame; the cost is one pipeline build
        // each (the item 6 report measured the first four; the skinned blend
        // twin came with queue SKA).
        let fade_pipeline = PipelineDesc {
            fs: "fs_fade",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            ..PipelineDesc::world("map fade pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);
        let fade_mask_pipeline = PipelineDesc {
            fs: "fs_mask_fade",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            ..PipelineDesc::world("map fade mask pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);
        let fade_blend_pipeline = PipelineDesc {
            fs: "fs_blend_fade",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            ..PipelineDesc::world("map fade blend pipeline", pipeline_layout, &vb)
        }
        .build_key(device, shader, key);

        // Sky materials: OPAQUE and BLEND.
        //
        // The MODE is the shell's own material's, not the pass's: the ELF
        // draws every model - sky shells included - with the GS state its
        // MTRL word asks for (`analysis/re-sky-dome-placement.md` sec. 5 [V],
        // `FUN_0058ed70` 723411-723480). Under the SKY draw flag 0x20, which
        // the sky tick always passes, bit 0x04 OR bit 0x02 takes the
        // translucent path (GS ALPHA 0x44, no Z write) and a word with
        // neither is drawn OPAQUE - there is no alpha-TEST state on the sky
        // path at all (LEAD CORRECTION 2, session 12). See `SkyMode`.
        //
        // There is no fogged variant: both ELFs set the sky draw flag 0x20
        // and both fog gates exclude it (`analysis/re-fog.md` sec. 2.4 [V]), so
        // the sky is never fogged and one fragment entry point serves both
        // modes. See `SkyShell` for the port deviation this replaced.
        //
        // Domes use no depth test or write,
        // so the shells paint the background first and every other draw lands
        // on top of them wherever the ~20 m dome mesh physically sits. The
        // ELF Z-writes an opaque shell at its far-scene range (RE sec. 6 [H]) but
        // draws the sky first (task priority -9999, sec. 1 [V]), so painting
        // first with depth off is the same picture for everything after.
        let sky_pipeline = |depth, lit, blend: Option<wgpu::BlendState>| {
            PipelineDesc {
                fs: if lit { "fs_sky_lit" } else { "fs_sky" },
                blend,
                depth_write: depth && blend.is_none(),
                depth_compare: Some(if depth {
                    wgpu::CompareFunction::GreaterEqual
                } else {
                    wgpu::CompareFunction::Always
                }),
                ..PipelineDesc::world("sky pipeline", pipeline_layout, &vb)
            }
            .build_key(device, shader, key)
        };
        // Indexed by depth, material lighting and SkyMode::index().
        let sky_pipelines = [false, true].map(|depth| {
            [false, true].map(|lit| {
                [None, Some(wgpu::BlendState::ALPHA_BLENDING)]
                    .map(|blend| sky_pipeline(depth, lit, blend))
            })
        });

        // Skinned pipelines: the world's OPAQUE and BLEND passes exactly -
        // same fragment entry points, same state - through `vs_skinned`, with
        // the joints/weights vertex layout and the palette bind group at 2.
        //
        // No skinned pipeline alpha-TESTS, because the disc never tests a side
        // model: it draws each segment with the GS state its own `MTRL` word
        // asks for - the same word, the same state as a rigid draw - and no
        // soldier segment on either disc has the cutout bit 0x02
        // (`analysis/re-side-alpha.md` sec. 0-4, `[O]`). An unflagged segment is
        // OPAQUE with its sheet's alpha ignored (`TEST 0x50000`), and the one
        // 0x04 segment per game (`all_inf_wookie`'s fur) is BLENDED:
        // `ALPHA 0x44` by the sheet's alpha, `TEST 0x51001` - Z-tested, no Z
        // write - which is `blend_pipeline`'s state. Until queue SKA every
        // skinned draw was tested at the port's own 0.5, which deleted most of
        // the wookie's fur.
        let skinned_layout = &s.skinned_layout;
        let skinned_vb = [SkinnedVertex::layout(), Instance::layout()];
        let skinned = |label, fs, blend, depth_write| {
            PipelineDesc {
                vs: "vs_skinned",
                fs,
                blend,
                depth_write,
                ..PipelineDesc::world(label, skinned_layout, &skinned_vb)
            }
            .build_key(device, shader, key)
        };
        let alpha = Some(wgpu::BlendState::ALPHA_BLENDING);
        let skinned_pipeline = skinned("skinned pipeline", "fs_main", None, true);
        let skinned_blend_pipeline = skinned("skinned blend pipeline", "fs_main", alpha, false);
        // The fade twins, as the world's: a soldier fades with the ground he
        // stands on instead of hanging unfaded in the sky at the far end of
        // the band.
        let fade_skinned_pipeline = skinned("skinned fade pipeline", "fs_fade", alpha, true);
        let fade_skinned_blend_pipeline =
            skinned("skinned fade blend pipeline", "fs_blend_fade", alpha, false);

        // The same depth-writing passes without `far_cull`'s discards.
        // On GL the twin reuses the CULLS=true program (wgpu 27 caches GL
        // programs without the constants), so the normal pipelines above must
        // be built first. Drop this when wgpu keys that cache on constants.
        let no_cull: &[(&str, f64)] = &[("CULLS", 0.0)];
        let clean = |desc: PipelineDesc<'_>| desc.build_key_with(device, shader, key, no_cull);
        let no_discard = NoDiscard {
            opaque: clean(PipelineDesc::world(
                "map pipeline, no discard",
                pipeline_layout,
                &vb,
            )),
            mask: clean(PipelineDesc {
                fs: "fs_mask",
                ..PipelineDesc::world("map mask pipeline, no discard", pipeline_layout, &vb)
            }),
            fade: clean(PipelineDesc {
                fs: "fs_fade",
                blend: alpha,
                ..PipelineDesc::world("map fade pipeline, no discard", pipeline_layout, &vb)
            }),
            fade_mask: clean(PipelineDesc {
                fs: "fs_mask_fade",
                blend: alpha,
                ..PipelineDesc::world("map fade mask pipeline, no discard", pipeline_layout, &vb)
            }),
            terrain_layer: PipelineDesc {
                fs: terrain_fs,
                blend: alpha,
                depth_write: false,
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                ..PipelineDesc::world(
                    "map terrain layer pipeline, no discard",
                    pipeline_layout,
                    &vb,
                )
            }
            .build_key_with(device, shader, display_key, no_cull),
            water: PipelineDesc {
                fs: water_fs,
                blend: alpha,
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                ..PipelineDesc::world("map water pipeline, no discard", pipeline_layout, &vb)
            }
            .build_key_with(device, shader, display_key, no_cull),
            skinned: clean(PipelineDesc {
                vs: "vs_skinned",
                ..PipelineDesc::world("skinned pipeline, no discard", skinned_layout, &skinned_vb)
            }),
            fade_skinned: clean(PipelineDesc {
                vs: "vs_skinned",
                fs: "fs_fade",
                blend: alpha,
                ..PipelineDesc::world(
                    "skinned fade pipeline, no discard",
                    skinned_layout,
                    &skinned_vb,
                )
            }),
        };

        // The SPECULAR pass (`specular.rs`): additive - One, One on colour,
        // the destination alpha kept - depth-tested `LessEqual` on its base
        // draw's own depth with no depth write
        // (`analysis/re-specular-pass.md` sec. 2, sec. 7, `[O]`). The skinned
        // twin (`vs_spec_skinned`, a side model's pass, queue SPEC2) shares
        // its layout. No `_fade` twin: `fs_spec` folds the fade in.
        let spec = |label, vs, vb| {
            PipelineDesc {
                vs,
                fs: "fs_spec",
                blend: Some(additive),
                depth_write: false,
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                ..PipelineDesc::world(label, &s.spec_layout, vb)
            }
            .build_key(device, shader, key)
        };
        let spec_pipeline = spec("specular pipeline", "vs_spec", &vb[..]);
        let spec_skinned_pipeline = spec(
            "skinned specular pipeline",
            "vs_spec_skinned",
            &skinned_vb[..],
        );
        // Grass pipeline (queue FOLGG, `grass.rs`): the world shader with
        // `grass.wgsl` appended, its own vertex and instance layouts, source-
        // over compositing with the depth test on and the depth write OFF -
        // the sprites and the patches arrive far to near. PROVISIONAL: the
        // PS2's GS state for them is not read (re-foliage sec. 7 [H]); trace:
        // the GS ALPHA and TEST words of the PS2 grass draw.
        let grass_vb = [
            crate::grass::GrassVertex::layout(),
            crate::grass::GrassInstance::layout(),
        ];
        let grass_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: display_fs("fs_grass", "fs_grass_display"),
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            ..PipelineDesc::world("grass pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, &s.grass_shader, display_key);
        // The laser bolts (card FXB, `bolt.rs`): `vs_grass` over world-space
        // ribbons; GS TEST 0x51001 = depth tested, no depth write
        // (re-bolt sec. 3.3). The core is ALPHA 0x44 (source-over), the glow 0x48
        // (`fs_bolt_glow` writes Cs*As for the shared additive blend).
        let bolt_shader = &s.bolt_shader;
        let bolt_core_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_bolt_core",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            ..PipelineDesc::world("bolt core pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, bolt_shader, key);
        let atmosphere_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_atmosphere",
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            depth_write: false,
            ..PipelineDesc::world("atmosphere pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, bolt_shader, key);
        // The star field (`stars.rs`): the bolt glow's ADDITIVE shader
        // (the draw's GS ALPHA is 0x48, `analysis/re-stars.md` sec. 3) over the
        // sky pass's state - no depth test or write.
        let star_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_bolt_glow",
            blend: Some(additive),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::Always),
            ..PipelineDesc::world("star pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, bolt_shader, key);
        let bolt_glow_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_bolt_glow",
            blend: Some(additive),
            depth_write: false,
            ..PipelineDesc::world("bolt glow pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, bolt_shader, key);
        let bolt_solid_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_bolt_solid",
            ..PipelineDesc::world("bolt solid pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, bolt_shader, key);
        let leaf_cutout_pipeline = PipelineDesc {
            vs: "vs_grass",
            fs: "fs_leaf_particle",
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            depth_write: false,
            ..PipelineDesc::world("leaf cutout pipeline", pipeline_layout, &grass_vb)
        }
        .build_key(device, bolt_shader, key);
        let particle_display = display.map(|display| {
            let twin = |label: &str, fs: &str, blend: Option<wgpu::BlendState>, depth_write| {
                PipelineDesc {
                    vs: "vs_grass",
                    fs,
                    blend,
                    depth_write,
                    ..PipelineDesc::world(label, pipeline_layout, &grass_vb)
                }
                .build_key(device, bolt_shader, key.with_color(display))
            };
            crate::bolt::DisplayPipelines {
                atmosphere: twin(
                    "atmosphere display pipeline",
                    "fs_bolt_glow_display",
                    Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    false,
                ),
                core: twin(
                    "bolt core display pipeline",
                    "fs_bolt_core_display",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                ),
                glow: twin(
                    "bolt glow display pipeline",
                    "fs_bolt_glow_display",
                    Some(additive),
                    false,
                ),
                solid: twin(
                    "bolt solid display pipeline",
                    "fs_bolt_solid_display",
                    None,
                    true,
                ),
                cutout: twin(
                    "leaf cutout display pipeline",
                    "fs_leaf_particle_display",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                ),
                format: display,
            }
        });
        // BF2's terrain light pass (card FXBL, `terrain_light.rs`): the
        // world vertex layout through `vs_terrain_light`, GS ALPHA 0x148 and
        // TEST 0x53001 = an add, depth tested on the terrain's own depth, no
        // depth write (`analysis/re-bolt.md` sec. 5.3). `fs_terrain_light` writes
        // the linear difference of a gamma-space add, so the blend is the
        // shared additive one.
        let terrain_light_pipeline = PipelineDesc {
            vs: "vs_terrain_light",
            fs: "fs_terrain_light",
            blend: Some(additive),
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            ..PipelineDesc::world("terrain light pipeline", &s.terrain_light_layout, &vb)
        }
        .build_key(device, &s.terrain_light_shader, key);
        let heat_character_mask = PipelineDesc {
            vs: "vs_skinned",
            depth_write: false,
            depth_compare: Some(wgpu::CompareFunction::Equal),
            ..PipelineDesc::world("heat character mask", skinned_layout, &skinned_vb)
        }
        .build_key_with_stencil(
            device,
            shader,
            key.with_color(key.color.remove_srgb_suffix()),
            &[],
            wgpu::ColorWrites::empty(),
            crate::particle_blur::character_stencil(wgpu::StencilOperation::Replace),
        );

        Self {
            key,
            display,
            pipeline,
            mask_pipeline,
            blend_pipeline,
            overlay_pipeline,
            additive_blend_pipeline,
            fade_additive_blend_pipeline,
            water_pipeline,
            speckle_pipeline,
            far_sheet_pipeline,
            terrain_layer_pipeline,
            no_discard,
            fade_pipeline,
            fade_mask_pipeline,
            fade_blend_pipeline,
            fade_skinned_pipeline,
            fade_skinned_blend_pipeline,
            sky_pipelines,
            skinned_pipeline,
            skinned_blend_pipeline,
            spec_pipeline,
            spec_skinned_pipeline,
            grass_pipeline,
            bolt_core_pipeline,
            atmosphere_pipeline,
            bolt_glow_pipeline,
            bolt_solid_pipeline,
            leaf_cutout_pipeline,
            particle_display,
            star_pipeline,
            terrain_light_pipeline,
            heat_character_mask,
        }
    }
}
