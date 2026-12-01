# Graphics tiers plan

Status: DRAFT 1, November 30, 2026. Nothing is built. Awaiting the maintainer's decisions in
section 10. Base revision: `641c74a9c` (main).

Tags: [V] read in code; [D] derived from what was read; [E] an estimate, not measured;
[H] a hypothesis to check while building. Every cost in this plan is [E] until the packet that
builds the feature prices it with `OPENBF_FRAMEAB` (section 8).

## 1. Goal

The maintainer's wish: "add graphics tiers, and higher graphics tiers use better graphics physics
and things to make everything look more modern and photorealistic and beautiful with more sci-fi
like colours."

So:

- One **Graphics Quality** setting picks a tier. Higher tiers add modern rendering on top of the
  original materials: HDR light, real bloom, better shadows, ambient occlusion, reflections,
  atmosphere, glowing energy effects and an optional sci-fi colour grade.
- The faithful look stays one choice away and remains the default and the golden referee.
- The lowest tier is cheaper than today, for the Radeon 780M couch PC running four-view
  splitscreen and for handhelds (issue #93's low-power preset: 960x540, original-size textures,
  no bloom, helped every map but Yavin).
- Graphics never touch the sim. Two LAN peers may run different tiers. A mid-round tier change is
  a pure renderer event (FEATURE_SET "Classic-plus assets": render quality is a runtime toggle,
  flipped from the pause menu without reloading).

Out of scope: new meshes, new textures (visual packs already do that), ray tracing, temporal
upscalers (DLSS/FSR 2+), a physically based sky that replaces the authored sky domes.

## 2. What exists today

Read for this plan; file paths are under `engine/crates/`.

**Settings and menu.**
- `ui/src/menu/settings.rs` lists the Graphics page: Display mode, Viewpoint, FOV,
  **Graphics Quality**, Automatic quality, Low Power Resolution, Terrain LOD, Hard shadows, Scene
  softness, FPS counter, Network meter, Reset [V].
- `ui/src/menu.rs:1576` draws Graphics Quality as a fixed "Normal" with the help line "Normal is the
  current graphics preset." It has no action [V]. `game/src/pause.rs` reaches the same row [V].
- `game/src/profile.rs` `Settings` holds `low_power_resolution`, `auto_quality`, `terrain_lod`,
  `hard_shadows` (default on), `scene_softness` [V]. `reset_graphics` resets them.
- `game/src/profile/splitscreen.rs` scopes all graphics fields as `Host`: one machine, one GPU,
  one setting for every seat [V].
- Each toggle reaches the renderer by its own call: `Renderer::set_sun_shadows`,
  `SceneGpu::apply_render_options` (terrain LOD, `set_softness`) [V]. That is the ad hoc pattern
  this plan replaces with one struct.
- FEATURE_SET.md: "Normal is the only preset while feature-based tiers are being designed. Low
  Power Resolution remains a separate adaptive option." [V]


**Quality governor** (`game/src/quality_governor.rs`) [V]. p95 frame time against the display
budget steps a ladder: first the render scale (`SCALES = [1.0, 0.85, 0.7, 0.6, 0.5]`), then
"graphics tiers through a `TierHook` (shadows, draw distance, LOD bias, particles, foliage; none
exist yet, issues #93 and #128)". `TierHook { steps(), apply(down) }` exists, implemented only by
`NoTiers`. CPU-bound frames step nothing. It never reaches the sim.

**Renderer** (`render/src`) [V]:
- The frame is 8-bit sRGB (`HEADLESS_FORMAT = Rgba8UnormSrgb`, the window's sRGB surface). The
  world draws straight into it at scale 1; below 1 it draws into a `WorldTarget` of the frame's
  format and is upscaled (`world_scale.rs`). There is no HDR scene buffer and no MSAA.
- Shading (`shader.wgsl` `shade_unfogged`) reproduces the original games' display-space maths:
  vertex light times texture in display units, **clamped at white** (`min(..., 1.0)`) for terrain,
  glow, unscaled and vertex-lit paths. Fog lerps stored display bytes toward the fog colour
  (`apply_fog`). This clamp is the main thing an HDR path changes.
- Lighting: one sun, an optional second directional light, hemisphere ambient, fog and far fade
  (`lighting.rs`); BF2 point lights, at most four per draw, per vertex (`point_light.rs`); BF2
  terrain light discs (`terrain_light.rs`); the specular second pass and PC spec cube
  (`specular.rs`); PC bump maps (`bump_frame`).
- Shadows: one camera-local sun shadow map, 4096 (2048 in 3-4 view cells), 32 m half span, fading
  24-31 m, `Depth16Unorm` (`sun_shadow.rs`); character stencil volumes (`character_shadow.rs`);
  BF1 authored vehicle volumes (`shadow.rs`).
- Bloom: BF2's selective bloom of emissive sources only, `Rgba16Float` quarter targets, authored
  passes/weight/threshold per map (`bloom.rs`). The DomeInfo frame filter (`filter.rs`), scene
  softness, the particle heat blur (`particle_blur.rs`), the sun flare (`sun_flare.rs`).
- Water: PC BF2 planar reflection and refraction at half resolution (`water_reflect.rs`),
  underwater tint (`underwater.rs`).
- Sky: authored dome shells and star fields, never fogged (`sky.rs`, `stars.rs`).
- Particles and bolts: additive and blended camera-facing shapes, depth tested, not written
  (`particles.rs`, `bolt.rs`); grass and leaf sprite patches (`grass.rs`, `leaf.rs`).
- Texture samplers: linear or nearest per texture, **no anisotropy** (`texture.rs`).
- Depth is `Depth32FloatStencil8` with `TEXTURE_BINDING`, reverse-Z (bloom tests `GreaterEqual`)
  [V]. So depth can feed screen-space passes without a new prepass.
- Splitscreen draws each view with `Renderer::render_view`; size-keyed targets are made once per
  size (`frame.rs` `ViewSlot`).

**Texture tiers** (`game/src/assets.rs`) [V]: tier 1 original-size, tier 2 PC/upscaled
(`OPENBF_TEXTURE_TIER`), a **load-time** choice. Visual packs (`docs/visual-packs.md`) replace
packaged textures at build time.

**Measurements to anchor the estimates** (780M couch PC, RADV, headless, 3840x2160, all views
summed; `analysis/plan/perf-0..5-result.md`) [V]:
- Mustafar 4 views: GPU p50 about 14.3 ms, p95 about 16.8-18 ms, GPU-bound. Kas2 XL 4 views:
  frame about 29-31 ms, **CPU-bound** on the main thread (draw build and submit about 20 ms).
- The bloom chain costs 3.4-4.5 ms at one 4K view, 4.7-6.4 ms over four views.
- Sun shadow depth: about 1 ms over four 2048 cells, 1.4-1.9 ms over two 4096 views.
- Scale 0.5 takes about 4 ms of GPU off kas2 XL 4 views but only about 3 ms of frame time,
  because the CPU is the limit.

Two lessons: on the couch PC, a heavy tier must cost GPU time, not main-thread CPU time (no new
per-view draw lists); and the Low tier must cut CPU work too (fewer draws), not only pixels.

## 3. The tiers

Four tiers. Names are a decision (D1).

| Tier | Meaning | Who it is for |
|---|---|---|
| **Low** | The original look, cheaper: fewer and smaller passes, shorter draw distance, sparser foliage, smaller world target cap | 780M 3-4 view splitscreen, handhelds, old laptops |
| **Original** (default; today's "Normal") | Exactly today's image. The faithful look and the golden referee. Byte-identical to the current renderer | everyone by default |
| **High** | Modern: HDR light and tone mapping, physical bloom, glowing energy effects, anti-aliasing, anisotropic filtering, better sun shadows, ambient occlusion, soft particles, atmospheric haze | desktop GPUs; the 780M in one or two views |
| **Ultra** | High plus the expensive passes: more shadow cascades, GTAO, screen-space reflections, volumetric fog and light shafts, longer draw distance, optional supersampling | desktop GPUs |

"Original" means: the materials, lighting maths, clamps, fog, bloom, filter and sky that openbf
draws today, which match the original games as closely as the evidence allows. It is not frozen
against improvement (an accuracy fix still lands there), but it never gains a modern effect.

**Interaction with the render-scale governor.** The governor keeps the player's tier as the top of
its ladder. `TierHook` is implemented by the tier system: `steps()` is the number of downgrade
steps the current tier's table lists, and `apply(down)` applies the first `down` of them. The
ladder order is data in the tier table (section 7): at High and Ultra the costly effects drop
first (Ultra: volumetric fog, then SSR, then GTAO to SSAO, then cascades), down to a floor, then
render scale; at Original and Low the scale steps first, then Low's own steps (shadows off,
foliage, draw distance). The governor never steps below Low, and never steps **up** above the
player's choice. Low Power Resolution stays as it is: a fixed scale choice when Automatic quality
is off (D5).

**Interaction with splitscreen.** Per-view passes multiply by the view count, and the 780M with 3-4
views is already at its budget. Each tier names a cap per view count in data: with 3-4 views, an
Ultra choice draws as High, and High drops volumetric fog, SSR and GTAO (they are Ultra-only
anyway) and runs AO at quarter size. Two views keep the chosen tier. The menu shows the chosen
tier; the FPS note shows "tier High (split cap)" when a cap applies (D6).

**Interaction with texture tiers.** Textures are a separate axis: tier 1 (original-size) or tier
2 (PC/upscaled). The texture tier is chosen at load, so a graphics-tier change mid-round leaves
textures alone and applies them at the next map load. Defaults: Low picks original-size textures
(memory and bandwidth on handhelds), Original and above keep whatever is installed (tier 2 when
present). A separate "Texture detail" row can override (D4). Goldens stay at texture tier 1.

## 4. Features per tier

Costs are GPU milliseconds per frame [E]: "780M" is one view at 1920x1080 on the couch PC's
Radeon 780M, "desktop" is one view at 2560x1440 on this PC's RTX 4000 Ada laptop GPU. Four views
at 4K cost roughly the 1080p figure times 1.1-1.5 for fixed-size passes (shadows) and the 4K
figure for pixel passes, split over the cells. Every figure is replaced by a measurement in the
packet that builds it.

| Feature | Low | Original | High | Ultra | 780M | desktop | Notes |
|---|---|---|---|---|---|---|---|
| HDR scene target (`Rgba16Float`) + tone map | - | - | on | on | 0.4-0.7 | 0.1-0.2 | section 5 |
| Tone map curve | - | - | AgX | AgX | (in above) | | ACES is the alternative (D3) |
| Colour grade (3D LUT) | - | - | Modern | Modern / Sci-fi | 0.05 | <0.05 | section 6 |
| Bloom | authored, half the blur passes | authored | physical (mip chain over all HDR light above 1.0) | same, more levels | 0.6-1.0 (replaces authored ~1.0) | 0.2-0.3 | authored weight scales the physical one |
| Anti-aliasing | - | - | SMAA 1x (FXAA fallback) | SMAA 1x + optional supersample 1.5x | SMAA 0.8-1.2, FXAA 0.3 | 0.25 | no TAA (D8) |
| Anisotropic filtering | - | - | 8x | 16x | 0.2-0.6 | ~0.1 | linear-sampled textures only |
| Sun shadows | off | today's map (4096, 32 m) | 2 cascades: today's near map + 2048 far to 120 m, PCF 3x3 | 3 cascades 4096/2048/2048 to 250 m, PCF 5x5 | High +1.0-1.5; Ultra +2.5-4 | +0.4 / +1.0 | far cascades update every other frame |
| Contact shadows (screen-space sun ray march) | - | - | on (12 steps) | on (24 steps) | 0.4-0.8 | 0.15 | fixes thin and close contacts the map misses |
| Ambient occlusion | - | - | SSAO half size + bilateral blur | GTAO half size | 1.0-1.5 / 1.5-2.5 | 0.3 / 0.5 | multiplies ambient only, never prelit sun |
| Per-pixel sun + GGX specular on original materials | - | - | on | on | 0.5-1.5 | 0.2-0.4 | section 5 |
| Water | today's PC reflection, quarter size | today's (half size) | full size + sun glints in HDR | full size + SSR blend | +1.0-2.0 at full size | +0.3 | |
| Screen-space reflections (metal, wet, polished floors) | - | - | - | half size | 1.5-3.0 | 0.5 | only materials flagged shiny (section 5) |
| Fog | today's | today's | today's curve + height falloff + sun inscatter (aerial perspective) | froxel volumetric fog lit by the sun and its shadow map | 0.1-0.2 / 2.0-3.0 | <0.1 / 0.6-1.0 | keeps the authored fog colour and range |
| Light shafts | - | - | screen-space radial from the sun (reuses the sun flare's visibility) | from the volumetric fog | 0.4-0.7 | 0.15 | |
| Sky | today's domes | today's domes | domes in HDR (sun and emissive parts above 1.0), haze at the horizon | same | <0.1 | <0.1 | the authored sky art stays |
| Soft particles | - | - | on | on | 0.1-0.4 | <0.1 | needs depth as a texture: present |
| Modern energy effects (bolts, shields, explosions, muzzle flashes, holograms) | - | - | on | on | 0.1-0.3 | <0.1 | section 6; the fambaa dome is the first |
| Point lights | per vertex, ≤4 | per vertex, ≤4 | per pixel, ≤4 | per pixel, ≤8 | 0.3-0.8 | 0.1 | bolts light nearby surfaces |
| Draw distance (LOD switch and far cull scale) | 0.75x | 1.0x | 1.25x | 2.0x | CPU: more draws | | the scale moves `LodSwitch::at` and cull ranges, never sim ranges |
| Foliage density (grass, leaf patches) | 50 % | 100 % | 100 % | 100 % (+ longer fade) | | | Low thins by a fixed hash per sprite |
| Particle LOD bias (`fx.rs particle_lod_bias`) | +1 | 0 | 0 | -1 (more far particles) | | | |
| World target cap | 0.75 | 1.0 | 1.0 | 1.0 (1.5 with supersample) | | | the governor goes lower |
| Frame filter, softness, heat blur, sun flare | as today, filter at half size | as today | as today, in HDR | as today, in HDR | | | the map's authored look |

Totals [E]: High adds about 5-8 ms on the 780M at 1080p over Original (playable at 60 in one
view on the lighter maps, with the governor lowering scale on the heavy ones), about 2 ms on the
desktop at 1440p. Ultra adds about 10-15 ms on the 780M (not a 780M tier) and 4-6 ms on the
desktop. Low should take about 25-35 % off Original's GPU time on Mustafar 4 views, mostly from
shadows off, the bloom blur and the world cap, and cut draw count by 15-25 % from draw distance and
foliage.

What does not fit this engine (dropped, not deferred):
- **TAA / temporal upscaling.** It needs motion vectors for static, instanced, skinned, particle
  and bolt draws, a history per splitscreen view and per world scale, and it smears thin bright
  bolts, the most important thing on screen. SMAA plus optional supersampling gives clean edges
  without ghosting (D8).
- **Full deferred PBR.** The original assets have no roughness or metal maps and the world is
  prelit by vertex colour. Section 5 adds what can be lit honestly.
- **A physical sky model replacing the domes.** It would erase each map's authored sky. Haze and
  inscatter on top of the domes give the modern look without that.

## 5. How the modern lighting fits original materials

**HDR path.** At High and Ultra the world draws into an `Rgba16Float` world target (the existing
`WorldTarget`, given a second format), and a final **tone map pass** writes the sRGB frame before
the HUD. The tone map pass also applies the grade LUT, SMAA's final blend (or FXAA) and the world
upscale, so it is one full-screen pass, not four. Shader changes are behind a `Globals.look` word:
with it off every path returns exactly today's value, so Original keeps its pipelines and output.
With it on:
- The display-space white clamps in `shade_unfogged` (glow, unscaled, terrain, vertex-lit) are
  removed: an emissive panel, a lit white wall at 1.9x and a bolt core keep their energy above 1.0
  and the tone map rolls them off smoothly instead of flattening them.
- Exposure is fixed per map (the map's sun and ambient set a key value), with slow eye adaptation
  only at Ultra (D9). The map's authored Original brightness is the target the tone map is
  calibrated to: mid grey on Original and High match within a few percent.
- Bloom becomes physical: a 6-level dual-filter mip chain over everything above 1.0 in the HDR
  buffer, weighted by the map's authored bloom weight so a map that bloomed little still blooms
  little. BF1 maps without authored bloom get a small default (D10).

**Lighting on prelit geometry.** Most world geometry carries baked vertex light (COL0) that
already contains the sun. Adding a second sun term would double it. So:
- Prelit world geometry: albedo times baked light as today; the sun shadow, contact shadow and
  AO modulate it; GGX sun specular is added only where a material has a specular or bump flag
  already (`specular.rs`, `bump_frame`), with roughness from a per-material default table [H].
- Dynamically lit geometry (soldiers, vehicles, unbaked props, terrain): the per-vertex sun and
  point lights become per-pixel Lambert plus GGX specular, the hemisphere ambient multiplied by AO.
  Roughness and metalness come from a small data table keyed by material flags and texture names
  (vehicle hulls metal 0.6 rough 0.4, armour plastic 0.0/0.5, cloth 0.0/0.9 and so on), editable by
  visual packs. No new texture maps are needed.
- SSR and the shiny list: only materials the table marks shiny (polished floors on Coruscant and
  Kamino, metal decks, wet surfaces on rain maps) get SSR at Ultra and a cheap environment-cube
  reflection at High (the PC spec cube already exists).

## 6. Colour and energy effects

**Faithful colour stays available.** Original never grades. Low never grades. High and Ultra
default to the **Modern** grade: AgX's neutral base with mild contrast and saturation, chosen so
skin, sand, snow and metal look like the Original image with more range, not a filter.

**Sci-fi grade.** An optional grade available at High and Ultra: cool teal shadows, warm
highlights, a lift in saturation for emissive hues (blaster red and green, saber colours, shield
violet, hologram blue), slightly deeper blacks. It is a 32x32x32 3D LUT in the tone map pass, so
any number of grades cost the same. Grades are data: `.cube` files under a `grades/` folder,
selectable per tier and overridable per map (a Hoth grade can stay neutral while Mustafar runs
warmer). A **Colour style** row (Original / Modern / Sci-fi) sits under Graphics Quality (D2).

**Modern energy effects.** At High and Ultra, every energy draw has an HDR core above 1.0 with a
saturated rim, so bloom gives it a coloured halo and a white-hot centre:
- Bolts: brighter core ribbon, coloured glow, a short light (per-pixel point light) on nearby
  surfaces; soft particles where bolts hit.
- Shields: the fambaa dome's modern shader, in progress in parallel, is the first tiered effect. Its
  modern shader draws at High and Ultra, the authored passes at Low and Original. The droideka
  bubble and BF2 shields follow the same pattern: one `EnergyStyle` switch in the look struct,
  two draws per effect, no per-effect flag.
- Explosions and fire: HDR emissive fireballs (above 1.0, bloom), soft particles against the
  ground, a short point light flash, heat haze from the existing particle blur.
- Holograms and command-post beams (`light_beam.rs`): additive in HDR with scanline shimmer.

## 7. Architecture

**One setting.** `Settings.graphics_tier: GraphicsTier` (`Low`, `Original`, `High`, `Ultra`;
serde by name, default `Original`, `Host` scope in splitscreen), plus `colour_style` (D2). The
existing `hard_shadows`, `scene_softness` and `terrain_lod` rows stay as overrides on top of the
tier (D7): the tier sets their defaults; changing one shows "Custom" next to the tier.

**One look struct.** `render::Look` holds every renderer-facing choice: `hdr`, `tonemap`,
`grade`, `bloom`, `aa`, `anisotropy`, `shadows { cascades, size, pcf, far }`, `contact_shadows`,
`ao`, `reflections`, `fog`, `light_shafts`, `soft_particles`, `energy`, `point_lights`,
`draw_distance`, `foliage_density`, `particle_lod_bias`, `world_cap`, `supersample`. One call,
`Renderer::set_look(&Look)`, applies it and diffs against the last look so only what changed is
rebuilt (samplers' bind groups for anisotropy, HDR pipelines and targets, shadow maps). Draw
distance, foliage and particle bias are applied by the game where those lists are built
(`viewer::scene`, `fx.rs`), from the same `Look`. `set_sun_shadows`, `set_softness` and the
terrain LOD call become fields of `Look`; no new per-feature setter is added after P1.

**Data-driven tiers.** The tier table is a RON file shipped with the game (`graphics_tiers.ron`):
for each tier its `Look`, its governor downgrade ladder and its split-view caps. The Rust default
is the same table, so a missing file still runs. Visual packs and mods may add a `look` section in
their `pack.json` (a grade, a roughness table, an energy palette, a per-map exposure); a pack can
only fill values the tier enables (a pack cannot turn on SSR at Low), and the pack's look data is
outside the multiplayer content digest because it is draw-only.

**Pipelines.** HDR pipelines target `Rgba16Float`, so the HDR tiers need a second set of world
pipelines. They are built the first time a HDR tier is used (at load, or on the pause-menu switch:
a one-time hitch while paused is acceptable) and kept for the session. Shader variation inside a
set uses the `Globals.look` bits, not more pipelines.

**Determinism and LAN.** `Look` lives in `render` and `game`'s presentation code only. `core`
never sees it: nothing it changes (shadows, LOD distance, foliage, particles) is read by the sim,
the AI's sight or collision [V: `core` has no render dependency; foliage placement reads the
heightfield, never the reverse]. The tier is not in the LAN handshake or the content digest, so
peers differ freely. Acceptance for every packet: `--sim-hash` and the one-player gate unchanged at
every tier, and a LAN soak with the host at Ultra and the guest at Low reports no desync.

## 8. Testing and performance budgets

**Goldens.** The existing groups (`scripts/goldens.sh`: tat1, hud, shell, spawn, gallery,
walkabout) render at Original and must stay byte-identical through every packet: Original is the
faithful referee. A new `tiers` group renders three vantages (a BF2 day map, a BF1 night or snow
map, a space map) at Low, High and Ultra, and joins `engine/goldens/deps.toml` with `not_by`
covering non-render paths. High and Ultra images are less stable across drivers, so the `tiers`
group compares with the tolerance `round_goldens.py` already applies, and every regeneration is
looked at.

**GPU tests** (`scripts/gpu_tests.sh --render`, serial, headless), in `render/tests/suite`:
- `look_original_exact`: switching to High and back to Original gives the same bytes as never
  switching (the earlier branch's world-scale test, generalised).
- `tonemap_twin`: the tone map and LUT on the GPU match a CPU twin within one 8-bit step; an
  identity LUT is a no-op.
- `hdr_unclamped`: an emissive texel at gain 2 stays above 1.0 in the HDR target.
- `soft_particle_fade`, `cascade_pick`, `ssao_flat_is_one` (a flat lit plane has no occlusion).
- Each test names its pass in `OPENBF_GPU_TIMING` sections so the bench reads it.

**Sim referees** (run once per packet that touches presentation code): `--sim-hash 100`,
`scripts/one_player_gate.py`, and `game --net-soak` with a mixed-tier pair.

**Perf budgets and commands.** Price in one run with the existing interleaved bench; P1 adds
`tier:<name>` states to `render::FrameAb`:

```sh
OPENBF_FRAMEAB=tier:original,tier:low,tier:high,tier:ultra OPENBF_GPU_TIMING=1 \
OPENBF_BENCH_DETAIL=out.json game --map engine/assets_baked/bf2_mus1 --bench \
  --bench-views 4 --bench-scale 1.0 --xl --seed 7
```

and the pipelined bench for frame pacing (`--bench-pipelined --bench-seconds 60 --bench-seats
ai`), plus `scripts/perf_matrix.py run/compare` across every map for a tier before and after.

| Tier | Budget (780M couch PC unless named) |
|---|---|
| Original | No change: within 0.1 ms GPU of main on mus1, kas2 XL and cor1, 1 and 4 views |
| Low | Mustafar 4 views at 4K: GPU p50 at least 25 % below Original; kas2 XL 4 views: main-thread CPU p50 at least 2 ms below Original |
| High | One view 1080p: GPU p95 under 16.7 ms on mus1 and cor1 at scale 1.0; at most +8 ms over Original on any map |
| Ultra | Desktop 1440p one view: GPU p95 under 8 ms on the worst map; not budgeted on the 780M |

## 9. Packets

Smallest useful first. Each packet is one branch, one feature, a card entry and focused tests.

**P1 - Tier plumbing, menu and the Original/Low split.**
Scope: `GraphicsTier` and `colour_style` in the profile; the Graphics Quality row cycles Low /
Original / High / Ultra in shell and pause (High and Ultra greyed with "coming" help until P2);
`render::Look` and `set_look`; `graphics_tiers.ron` with Low and Original; fold
`set_sun_shadows`, softness and terrain LOD into `Look`; Low's steps (shadows off, half bloom
blur, filter at half size, draw distance 0.75, foliage 50 %, particle bias +1, world cap 0.75);
the governor's `TierHook` implemented from the table; `--graphics-tier` and
`OPENBF_GRAPHICS_TIER` for benches; `tier:` states in `FrameAb`.
Acceptance: every existing golden byte-identical; `look_original_exact`; sim hash and one-player
gate unchanged at Low; Low budget met on the couch PC; Reset restores Original.
Risk: low. The main risk is a hidden change to Original; the goldens catch it.

**P2 - HDR target, tone map, grade, physical bloom.**
Scope: `Rgba16Float` world target at High; HDR pipeline set; unclamped shading behind
`Globals.look`; the combined tone map pass (AgX, LUT, upscale); physical bloom weighted by the
authored values; Modern and Sci-fi LUTs; the Colour style row; HDR sky. High becomes selectable
with just these.
Acceptance: `tonemap_twin`, `hdr_unclamped`; Original goldens identical; `tiers` golden group
added for High; mid grey within 5 % of Original on the three golden vantages; High's partial
budget at most +2.5 ms on the 780M.
Risk: medium. Calibrating exposure across 60-odd maps; first-switch pipeline hitch; the window
surface path (`display_view_format`) when the surface has no sRGB view.

**P3 - Edges and texture clarity.**
Scope: SMAA 1x (the earlier branch's edge pass as the FXAA fallback), anisotropic filtering with
bind-group rebuild on change, Ultra's supersample option (world scale above 1).
Acceptance: edge test on a diagonal; flat colours untouched; HUD at full size; budgets.
Risk: low. SMAA's lookup textures are small and fixed.

**P4 - Modern energy effects and soft particles.**
Scope: `EnergyStyle` in `Look`; the modern dome shader moved under it; bolts,
explosions, muzzle flashes, droideka and BF2 shields, holograms; soft particles; bolt and blast
point lights per pixel.
Acceptance: Original draws the authored effects byte-identical; captures of each effect at High
looked at; budget.
Risk: medium. Taste: needs the maintainer's eye on a playtest build. Sort order with the
existing far-to-near particle list.

**P5 - Shadows: cascades and contact shadows.**
Scope: 2 (High) and 3 (Ultra) cascades reusing `sun_shadow.rs`'s map as the near one; far
cascades every other frame; PCF; contact shadows; split-view cascade caps.
Acceptance: `cascade_pick`; no shadow acne on the three vantages; 4-view High cost measured;
budgets.
Risk: medium-high. CPU draw-list cost of far cascades on the couch PC (kas2 XL is CPU-bound): the
far cascades must draw from a cheap static list, not a new per-view list.

**P6 - Ambient occlusion and per-pixel lighting.**
Scope: SSAO (High), GTAO (Ultra), half size with bilateral upsample; per-pixel sun and point
lights with GGX on dynamically lit geometry; the roughness/metal data table.
Acceptance: `ssao_flat_is_one`; prelit geometry not double-lit (a capture comparison against
Original); budgets.
Risk: medium. Material table coverage; AO halos around soldiers on far terrain.

**P7 - Atmosphere: haze, inscatter, light shafts, volumetric fog.**
Scope: High's height fog and sun inscatter on top of the authored fog; screen-space shafts; Ultra
froxel volumetric fog lit by the shadow cascades.
Acceptance: fog colour and range still the authored ones; Original fog identical; budgets.
Risk: medium-high on Ultra (froxel cost, banding); low on High.

**P8 - Reflections and water.**
Scope: full-size water reflection with HDR glints; the shiny-material list; cube reflections at
High, SSR at Ultra.
Acceptance: no SSR on unflagged materials; budgets.
Risk: medium. SSR artefacts at screen edges in narrow split cells (disabled with 3-4 views).

**P9 - Visual pack look data and per-map tuning.**
Scope: `look` section in `pack.json`; per-map exposure and grade overrides; a tuning pass over
every map at High with the maintainer's playtest.
Acceptance: a pack can change the grade and roughness table and cannot enable a feature above its
tier; content digest unchanged by look data.
Risk: low technically; the per-map tuning pass is the long tail.

P1 is useful alone (the couch PC gains Low). P2 alone already makes High visibly modern. P3 and P4
complete what most players will notice; P5-P8 are the "photorealistic" depth; P9 opens it to mods.

## 10. Decisions for the maintainer

**Answered 2026-11-30.** These answers override the recommendations below where they differ.

- **D1:** Low / **Medium** / High / Ultra. The default tier is called Medium, not Original, so
  nobody reads it as the original games' resolution; it is today's look. (Throughout this doc,
  "Original" as a tier name means Medium.)
- **D2, colour:** two styles only, **Original** and **Sci-fi**; no separate Modern grade. Sci-fi is
  openbf's all-out best look: everything modern (HDR, AgX, physical bloom, the modern lighting and
  effects) plus a lush, saturated, glowing sci-fi grade in the vein of a classic sci-fi shooter
  campaign: rich skies, vivid energy colours, warm highlights, cool deep shadows. It is the
  default on High and Ultra. Make it beautiful.
- **D3:** AgX.
- **D4, textures:** no Texture detail row. The game loads whatever was baked (for example the
  player's upscaled textures); a different texture set means a new pack. May change later.
- **D5, Low Power Resolution:** folded into Low and Medium (its fixed lower render scale becomes
  part of those tiers' automatic-quality ladder), no longer its own row.
- **D6, splitscreen:** no caps; the chosen tier is honoured at any view count and the automatic
  quality governor steps effects down (costliest first) when a machine cannot keep up.
- **D7:** the old toggles stay as overrides, and the tier shows "Custom" when one is changed.
- **D8:** no TAA; SMAA, plus optional supersampling on Ultra.
- **D9, eye adaptation:** very subtle; on High and Ultra only if it looks good, otherwise off.
- **D10:** yes, and generally whatever makes High and Ultra more colourful and sci-fi.
- **D11:** new profiles start on Medium, with no suggestion or message.
- **D12:** tiers can be changed mid-round.
- **D13:** public issue #198 opened, linking #93 and #128.

Each has a recommended default; the plan assumes the default until told otherwise.

- **D1. Tier names.** Low / Original / High / Ultra, or keep "Normal" for the default.
  *Recommended: Low / Original / High / Ultra* - "Original" says what the default is.
- **D2. Colour style: part of the tier, or its own row?**
  *Recommended: its own row (Original / Modern / Sci-fi), defaulting to Modern at High and
  Ultra.* The sci-fi look is opt-in, the faithful colour is reachable at any tier.
- **D3. Tone map curve.** AgX or ACES.
  *Recommended: AgX.* It keeps saturated energy colours from skewing (ACES turns bright blue
  toward purple and red toward orange), which matters for blaster and saber colours.
- **D4. Textures and tiers.** Tie texture tier to graphics tier, or keep a separate row.
  *Recommended: separate "Texture detail" row; Low defaults it to original-size, others to the
  best installed; applies at the next load.*
- **D5. Low Power Resolution row.** Keep, or fold into Low.
  *Recommended: keep for now (Automatic quality off uses it); revisit at v1.*
- **D6. Splitscreen caps.** Silently draw a lower tier with 3-4 views, or honour the choice and let
  the governor cope.
  *Recommended: cap in data (3-4 views draw Ultra as High, and High without its Ultra-only
  passes) and show it in the FPS note.*
- **D7. Existing toggles** (Hard shadows, Scene softness, Terrain LOD). Keep as overrides with a
  "Custom" label, or remove them.
  *Recommended: keep as overrides.*
- **D8. TAA.** Add temporal anti-aliasing at Ultra, or not at all.
  *Recommended: not at all; SMAA plus optional supersampling.*
- **D9. Eye adaptation.** Off everywhere, or Ultra only.
  *Recommended: Ultra only, slow and narrow (one stop either way).*
- **D10. Bloom on BF1 maps** that author none: none at High, or a small default.
  *Recommended: a small default at High and Ultra, none at Original.*
- **D11. Default tier for a new profile.** Original everywhere, or picked from the GPU.
  *Recommended: Original; Automatic quality handles slow GPUs. An integrated GPU with 3-4 views
  gets a one-time suggestion to try Low.*
- **D12. Mid-round switching.** Allowed from the pause menu for every tier.
  *Recommended: yes (FEATURE_SET's runtime-toggle rule); the first switch into High may hitch
  once while paused.*
- **D13. Issue.** Open a new public issue "Graphics tiers" assigned to the maintainer, or continue
  under #128.
  *Recommended: a new issue, linking #93 and #128.*
