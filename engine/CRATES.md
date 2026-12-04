# engine/ — the crate and module map

Read this before grepping code. One row per source file: `path` lines — what it owns · key public items. Paths
are relative to `engine/crates/`; row counts are `wc -l` snapshots. Re-run the live report after source edits.
`scripts/size_report.sh` prints the live counts; its `--check-map` exits 1 when a source file is missing here or a
path here is gone. A split (queue SPL1–SPL7, engine/artifacts/briefs/SPLIT_RECIPE.md) updates its rows. Each
module's `//!` header is its spec.

## The crates

| crate | owns | depends on (workspace; external) |
|---|---|---|
| `mungefs` | the LVL (`ucfb`), ISO9660 and XDVDFS readers; the runtime never links it | flate2, thiserror |
| `bake` | the offline tool: LVL → GLB / KTX2 / OGG / RON in `engine/assets_baked/` | mungefs, manifest; glam, png, serde(_json), ron, anyhow |
| `manifest` | the bake↔runtime schema, data only | serde |
| `galactic` | Galactic Conquest state model, frozen galaxy, rules, economy, victory, strategic AI, mod overlays & `.gcs` binary saves | manifest, pak; serde, ron, zstd, crc32fast, sha2 |
| `pak` | the game's read-only data: a directory, or the archive appended to the packed game (card PACK) | flate2, zstd, serde_json |
| `core` | the deterministic sim: soldiers, weapons, AI, posts, collision | glam (`scalar-math`), serde, parry3d, libm |
| `render` | the wgpu renderer, windowed or headless | wgpu, winit, glam, bytemuck, pollster, image, thiserror |
| `ui` | BF2's HUD (interpreter + layout), egui menus, shell, spawn and loading screens | manifest; egui(-wgpu, -winit), wgpu, winit, glam |
| `input` | gilrs pad → `PadState` | core; gilrs |
| `audio` | kira playback behind the `backend` feature; the streamed music decoder | pak; kira (optional), anyhow |
| `net` | LAN multiplayer: host-ordered lockstep transport, reliability, sessions, input scheduler, discovery, `LinkSim` (issue #168) | core; serde, zstd |
| `extensions` | bundled engine extension manifests, atomic profiles, conflict/capability resolution, startup error reports, optional `runtime` host traits | anyhow, ron, serde; optional `runtime`: core, render, input, glam, winit |
| `openbf_vr` | bundled `openbf.vr` OpenBF VR OpenXR backend, stereo eye rendering, visor HUD, physical melee/grenade/aiming rig | extensions (`runtime`), core, input, render, glam, wgpu, anyhow; Windows/Linux: openxr, ash |
| `game` | the binary + library: assets, viewer, play loop, LAN netplay, goldens, extension host | core, extensions (`runtime`), manifest, pak, input, render, ui, audio, net, optional `openbf_vr` (`vr`); glam, winit, gilrs, ron, serde(_json), gltf, ktx2, wgpu, anyhow, image; Linux/BSD: wayland-client, wayland-backend, wayland-protocols, x11rb (idle inhibit); dev: bake, mungefs |
| `launcher` | standalone native `openbf-launcher` setup/Mods/launch GUI (separate from `game`) | extensions (no `runtime`), pak, mungefs; egui(-wgpu, -winit), wgpu, winit, pollster, rfd, ron, serde, anyhow |

Flow: disc → `mungefs` → `bake` → `engine/assets_baked/` (schema `manifest`) → `game` → `core`, `render`, `ui`,
`audio`. Use `scripts/size_report.sh` for current per-crate and total source, test and example counts.

## Standing invariants — breaking one is not a refactor
- **`core` is deterministic:** no wall clock (bar two diagnostic timers never hashed or read by the sim,
  `core/src/sim/step.rs`'s `ai_wall_ms` and `core/src/ai/tactic.rs`'s `TableStats.secs`; `core::fmath`'s `no_wall_clock_in_core`
  referee allows only those). Gameplay random choices use deterministic draws from `SimRng`, `GameLcg` and
  fixed-input hashes such as the AI draws in `core/src/ai/draw.rs`.
  Simulation decisions never depend on hash collection iteration order. Use `core::fmath` on the `libm` crate.
  Its `BANNED` referee also scans the simulation inputs in `game/src`. Parry uses `enhanced-determinism`.
  `--sim-hash 100` is pinned by a test in `core/src/sim/state/tests.rs` — a failure is a lead decision, never a value to
  update.
- **The runtime never parses LVL:** only `bake` depends on `mungefs` (`game` as a dev-dependency only).
- **`manifest` is one definition for both sides**, round-tripped by `manifest/src/tests.rs`; a new field means
  rebaking every group that writes a manifest (`land.py` turns a declared `rebake=maps` into `maps tat1 tat2`).
- **The bake is byte-deterministic:** any `scripts/cmp_bake.sh` DIFF is your change.
- **The goldens render the PS2 base texture tier** (the tests force `Ps2`).
- **Gameplay follows the openbf rulebook.** Cite original-game evidence in `analysis/`. A `PROVISIONAL` or
  deliberately different value names its replacement measurement with `replace:`, `measure:` or `trace:`.
  Run GPU referees serially via `scripts/gpu_tests.sh`. `scripts/gates.py` runs and compares the gates in
  engine/artifacts/loop/gates.toml.

## mungefs — disc formats (bake-only; each header holds the byte layout)
- `mungefs/src/lib.rs` 320 — the `ucfb` chunk walker, FNV-1a tags · `Chunk`, `open`, `fnv1a_lowercase`
- `mungefs/src/iso.rs` 213 — ISO9660 disc reader for `bake extract-iso` · `Iso`; extraction policy lives in `bake/src/main.rs`.
- `mungefs/src/xdvdfs.rs` 354 — Xbox XDVDFS disc reader for `bake extract-xiso` and `bake xbox` · `Xdvdfs`
- `mungefs/src/texture_xbox.rs` 424 — Xbox `tex_`, swizzle included, for maps, donors and the button icons · `Texture`, `is_xbox`
- `mungefs/src/rle.rs` 147 — the PS2 RLE codec (`tex_`, `pal_`, `HGT8`, the terrain's `ALPH` walk) · `decode`, `decode_prefix`
- `mungefs/src/config.rs` 252 — munged config trees (`path`, `lght`, `sky_`, `fx__` incl. particles, `hud_`, `ffx_`, `sanm`, `snd_` / `mus_`, foliage) · `parse_tree`
- `mungefs/src/texture.rs` 402 — PS2 `tex_` + palette → RGBA8 · `Texture`
- `mungefs/src/texture_pc.rs` 1074 — PC `tex_` (D3D9 surfaces) → RGBA8, the tier-2 source · `find_textures`
- `mungefs/src/model.rs` 946 — `modl` → segments + material flags, the MTRL's specular fields and BF2 UV-scroll bytes · `Model`, `Segment`, `Segment::uv_scroll`
- `mungefs/src/model/skin_tests.rs` 381 — existing skin_tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `mungefs/src/model/tests.rs` 364 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `mungefs/src/skel.rs` 408 — `skel` bind poses · `Skeleton`
- `mungefs/src/anim.rs` 662 — `zaa_`/`zaf_` animation banks and rigs · `AnimBank`, `find_banks`
- `mungefs/src/sanm.rs` 197 — BF2 INGAME.LVL `sanm` soldier-animation metadata · `find_sanm`, `SoldierAnimations::get`, `stored_hundredths`; format and timing rules in the module header (`analysis/re-soldier-anim-layers.md` §6.4).
- `mungefs/src/entity.rs` 268 — `entc` classes, `gmod` LOD tables (model + triangle count) and BF2's INFO cloth list · `EntityClass`, `GeomModel`
- `mungefs/src/cloth.rs` 351 — BF2 `CLTH` cloth meshes and collision shapes · `Cloth`, `ClothShape`, `find_cloths`; format in the module header; disc referee: `mungefs/tests/suite/cloth_disc.rs`.
- `mungefs/src/foley.rs` 273 — per-sublevel `ffx_` soldier foley tables · `find_all`, `FoleyLevel`, `FoleyGroup`, `FoleySoldier`; schema in the module header (`analysis/re-foley.md` §1).
- `mungefs/src/world.rs` 280 — `wrld` instances, regions, hints, barriers · `World`
- `mungefs/src/terrain.rs` 1092 — `tern` heightfield, layers and their `ALPH` alphas, cutters, `LOWR` · `Terrain`, `LowResSheet`
- `mungefs/src/terrain/xbox_tests.rs` 192 — existing xbox_tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `mungefs/src/terrain/tests.rs` 568 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `mungefs/src/water.rs` 420 — `tern → WATR` water planes · `Water`
- `mungefs/src/foliage.rs` 493 — terrain `FOLG` masks and `prp_` foliage/path-prop records · `FolgMask`, `FoliageFile`, `FoliageMesh`, `PathLine`; format in the module header and `analysis/re-foliage.md`.
- `mungefs/src/hud.rs` 315 — BF2 INGAME.LVL's `hud_` layouts (a `config` tree + the recovered record names, card BHUD) · `parse`, `HudLayout`, `name`, `NAMES`
- `mungefs/src/font.rs` 163 — CORE.LVL bitmap font sheets and glyph records · `parse`, `Font`, `Glyph`; format in the module header.
- `mungefs/src/fx.rs` 1278 — `fx__` water, HDR and weather configuration (particle effects live in `particle.rs`) · `WaterConfig`, `HdrConfig`, `LightningConfig`, `LightningBoltConfig`, `PrecipitationConfig`, `WindConfig`; decoded effects and rules in the module header.
- `mungefs/src/particle.rs` 1038 — `fx__` particle-effect parsing and PS2 arithmetic · `Effect`, `Emitter`, `Range`, `ps2_mul`, `ps2_sub`; keys, defaults and rounding rules in the module header (`analysis/re-fx.md` §1–§4, [O]).
- `mungefs/src/sky.rs` 615 — `sky_` dome (its `Reflect` shells and `ReflectionColor`), sun, ambient, fog, far range · `Sky`
- `mungefs/src/light.rs` 308 — `lght` lights (BF2 only) · `Lights`
- `mungefs/src/locl.rs` 157 — CORE.LVL localised text tables · `parse`, `find`, `Locl`, `key`; binary format in the module header.
- `mungefs/src/coll.rs` 910 — `coll` meshes and `prim` primitives · `CollisionMesh`, `Primitives`; leaf triangulation and signed-fan repair route through `coll_fan.rs`.
- `mungefs/src/coll_fan.rs` 491 — signed-fan collision repair · `repairs`; region reconstruction and POL1 doorway rationale in the module header (STARC).
- `mungefs/src/path.rs` 442 — `PATH` spawn and AI paths · `Path`
- `mungefs/src/plan.rs` 839 — `plan` graph + BF2 `plnp` patches · `Plan`, `Plnp`
- `mungefs/src/soundbank.rs` 344 — `SampleBank` samples · `SampleBank`
- `mungefs/src/sound_props.rs` 702 — `snd_` properties, layered/parameterized sounds and `mus_` music records · `SoundProp`, `find_named_sublevels`, `MusicRecord`, `find_music`; graph, bus and take-lock fields in the module header and record docs.
- `mungefs/src/stream.rs` 330 — music/VO streams · `Stream`
- `mungefs/src/terrain/pc.rs` 500 — PC BF2 `tern` height/texture/color/cutters decoder alongside PS2/Xbox readers · `decode_pc_terrain`
- `mungefs/src/lua50.rs` 570 — bounded static Lua 5.0 LVL bytecode parser and table extractor (never executes arbitrary code) · `Chunk`, `Value`, `parse`
- `mungefs/src/lua50/eval.rs` 1150 — bounded opcode evaluator for registration and finite single-player mission branches, and calls into a script's functions with a stub table; `EvalEnv::stopped` says when a bound cut a run short · `evaluate_standalone_registration`, `analyze_standalone_variants`, `EvalEnv::call`
- `mungefs/src/lua50/tests.rs` 150 — Lua 5.0 static extractor unit tests.
- `mungefs/src/addon.rs` 1167 — generic legacy BF2 addon folder inspector (`addme.script`, `mission.lvl`, world LVLs, `locl`, unused-LVL isolation) · `inspect_addon_dir`, `AddonInspection`, `AddonMapGroup`
- `mungefs/src/addon/mission_fold.rs` 770 — static folding of evaluated Lua mission setup (Conquest, 1-flag/2-flag CTF, teams, classes, heroes, spawns, audio) · `fold_mission`
- `mungefs/src/addon/world_events.rs` 129 — bounded extraction of world animation, destruction, effect, and timer actions from mission setup and reachable callbacks · `compile`
- `mungefs/src/addon/tests.rs` 117 — addon inspection and mission-folding unit regressions.
- `mungefs/src/world_anim.rs` 145 — a `wrld` chunk's `anim` / `anmg` object animations and groups for the campaign scripts: 41-byte POSK/ROTK keys with tangents, play-at-load and NOHI flags · `Key`, `Anim`, `Group`, `WorldAnims`, `parse`; byte layout in the module header.
- `mungefs/src/inventory.rs` 366 — generic `ucfb` LVL resource inventory: SHA-256, detected game/platform, sublevel hashes, per-chunk FNV-1a-64 digests and per-class property digests · `scan_file`, `scan_bytes`, `sha256_hex`
- `mungefs/src/modscan.rs` 311 — shared mod-folder scanner combining addon inspection, cached LVL facts and stock-catalog target resolution · `inspect_mod_folder`, `ScanContext`, `FactsCache`

## bake — the `bake` binary (groups: `scripts/rebake.sh`)
- `bake/src/dlc.rs` 437 — selective optional Kit Fisto/Ventress bake: namespaced dependency classes, their effect layer and sound bank · `bake`, `bake_sounds`.
- `bake/src/dlc_attachment.rs` 106 — Fisto's separate head tentacles folded into his body with their own joints.
- `bake/src/dlc_output.rs` 383 — temporary DLC staging, texture aliases and installation without retail asset replacement.
- `bake/src/main.rs` 786 — the CLI, one subcommand per bake (`map`, `common`, `soldier`, `vehicle`, `effects`, `sounds`, …)
- `bake/src/lib.rs` 206 — module roots, the RON layout every bake output uses (LF on every OS) · `pretty`, `write_ron`
- `bake/src/gameplay.rs` 519 — apply a reviewed PS2 gameplay correction set before decoding a donor LVL; PS2 content is returned verbatim
- `bake/src/gameplay/program.rs` 518 — the correction set's collision, skeleton and animation-bank programs · `Programs`
- `bake/src/gameplay/rebuild.rs` 613 — rebuild corrected class chunks from the table · `chunk`
- `bake/src/gameplay/terrain.rs` 250 — simulation heights inside the play/query bounds, separate full drawing heights · `apply_terrain`, `apply_render_heights`
- `bake/src/gameplay/tests.rs` 506 — the gameplay table's tests.
- `bake/src/gameplay/water.rs` 125 — apply the donor water-mask correction inside playable bounds, with the authored water available to the renderer.
- `bake/src/map.rs` 929 — map/common public entry points, input-reduction helpers, manifest re-exports and regression tests · `bake_map`, `bake_common`; calls the private content baker.
- `bake/src/map/content.rs` 1727 — shared map/common LVL orchestration: models, terrain, collision, navigation, effects, classes and pulled SIDE turrets · `bake_content`; output contract in the parent header; `side_classes.rs` owns turret pulls.
- `bake/src/map/space_dust.rs` 90 — bakes the PS2 `SpaceDust` scope's `spacedust1` texture and 12 named properties to `space_dust.ron` · `write`.
- `bake/src/map/render_alignment.rs` 319 — fingerprinted donor-art transforms, end stretches and donor-vertex column caps; preserves PS2 outputs, gameplay headers and collision · `Alignment`
- `bake/src/map/render_groups.rs` 327 — fingerprinted rigid return of displaced donor vertex groups (BF1 Hoth chamber, PC Rhen Var cathedral window) and of the donor shadow vertices outlining them; PS2 never selects a recipe · `Groups`
- `bake/src/map/render_offsets.rs` 394 — fingerprinted donor vertex displacements and face removals on final recovered drawing models; guards unknown inputs and leaves PS2 untouched · `Offsets`
- `bake/src/map/render_offsets_table.rs` 430 — donor fingerprints, final primitive counts and fitted instruction references for Citadel and Felucia · `RECIPES`
- `bake/src/map/render_offsets_data0.rs` 946 — Citadel donor-relative vertex instructions, first group.
- `bake/src/map/render_offsets_data1.rs` 548 — Citadel donor-relative vertex instructions, second group.
- `bake/src/map/render_offsets_data2.rs` 814 — Felucia bladder donor-relative vertex instructions, shared by the Xbox, PC1 and PC2 fingerprints.
- `bake/src/map/render_reassembly.rs` 613 — rejoin verified donor-only Jabba room/pipe, Polis Massa platform and capital-ship LOWD panels into canonical render models without changing simulation placements or collision · `models`
- `bake/src/map/texture_alias.rs` 238 — bind native donor far artwork under the public corrected sky name, preserving both tiers and optional-file lifecycle · `far_alias`, `install`
- `bake/src/map/render_recovery.rs` 646 — exact shared-LVL presentation lookup, Jabba axe sheet and source-art recovery for differently partitioned map structures · `shared`, `pieces`; collision and world records remain unchanged.
- `bake/src/map/render_symmetry.rs` 450 — restore missing DEA1 door halves, fit the lower frame from donor opening profiles and share canonical leaf motion · `enabled`, `model`, `door_parts`.
- `bake/src/map/render_chamber.rs` 145 — fingerprinted Xbox HIGH/LOWD chamber annex drawing clipped from canonical contact surfaces, retaining the donor core and donor UV projection · `Chamber`.
- `bake/src/map/render_cloudcity.rs` 90 — copies fingerprinted donor bars into the Cloud City ramp drawing; retains donor topology/materials and canonical simulation inputs · `models`
- `bake/src/map/render_column.rs` 373 — fingerprinted Utapau donor-group deformation, donor-vertex stem bands and full corrected donor HIGH reuse inside the original LOWD header, preserving canonical collision · `enabled`, `model`, `lowd`.
- `bake/src/map/render_lookout.rs` 426 — fingerprinted Citadel donor roof/corner weld profiles, existing-rim floor reassembly and copied upper-lip face; retains donor UVs/materials and gameplay headers · `enabled`, `model`.
- `bake/src/map/render_entrance.rs` 462 — fingerprinted donor corner deformation, front-rim profile and existing-vertex floor/edge reassembly for the Rhen Var tunnel entrance · `Entrance`.
- `bake/src/map/render_faces.rs` 438 — fingerprinted donor edge flips for Rhen Var, Geonosis, Tatooine and Felucia, with one donor-vertex rock face closure; preserves drawing attributes and collision · `Faces`.
- `bake/src/map/render_conform.rs` 814 — fingerprinted plant/tunnel/cliff contact drawing from active collision with donor materials/UVs, planar hangar UV continuation and accepted HIGH-stream reuse for hangar LOWD, preserving gameplay headers · `Conformation`.
- `bake/src/map/collision_standin.rs` 719 — lower-detail missing-model stand-ins from corrected collision shapes and own-copy material/UV projection · `fit`; called only for measured absent model types.
- `bake/src/side_classes.rs` 66 — pull BF2 SIDE/TUR.LVL classes placed by a map but absent from its LVL · `side_classes_lvl`, `pull_side_classes`; joined by `bake/src/map/content.rs`.
- `bake/src/shell.rs` 537 — BF2 shell logo, menu movie packs and music bake · `bake_shell_with_campaign`, `mvs_segments`, `movie_segments`, `read_movie`; ISO fallback and transcode/output rules in the module header (`analysis/re-bf2-shell.md` §1, §4).
- `bake/src/galactic.rs` 1274 — Galactic Conquest galaxy definition: stock tables read from the BF2 shell's GC scripts by the static evaluator, cross-checked (names, sides, keys, the baked `bf2_gal1` scene, the pinned lanes and galaxy), merged with openbf's layer `bake/src/galactic/openbf_layer.rs` by the shared rules, written to `galactic/galaxy.ron` after `bf2_gal1`; never fails a rebake · `bake`, `build`, `merge`, `check_scene`, `check_pinned`, `PINNED_GALAXY` (`analysis/plan/GALACTIC_CONQUEST.md` §4.1-4.3).
- `bake/src/shell_pc.rs` 66 — fingerprinted PC galaxy loops and original Instant Action backdrop; preserves console screen structure.
- `bake/src/alpha.rs` 1482 — PROVISIONAL per-draw ALPHA RULE v2 and BF1/BF2 ELF overrides · `verdict`, `census_verdict`, `bf1_elf_verdict`, `bf2_elf_verdict`, `Bf1Class`, `disc_alpha_tests`, `keep_alpha`; rule, sky exception and census switch in the module header (`analysis/re-material-flags.md`).
- `bake/src/spec.rs` 237 — PROVISIONAL specular-pass bake and shared CORE textures/table · `spec_pass`, `SpecPass`, `pass_textures`, `bake_table`, `bake_core_texture`; alpha retention and pass rules in the module/API docs (`analysis/re-specular-pass.md`, [O]).
- `bake/src/tier.rs` 1110 — texture tiers: PS2, or a larger same-art donor · `Tier`, `tier2`, `same_art`
- `bake/src/detail.rs` 183 — `<name>_dtl` detail maps · `write_detail_for`, `ALPHA_TEST`
- `bake/src/glb.rs` 1056 — model GLB writer and per-primitive material/lighting metadata · `model_to_glb`, `world_model_to_glb`, `world_contact_surface_to_glb`, `LightPath`, `light_path`, `glow_path`; alpha and COL0/VU1 rules in the module/API docs.
- `bake/src/far_lowd.rs` 146 — far-scene LOWD geometry extension (UTA1 cliffs) · `extension`; selection rules and runtime routing in the module header (`analysis/re-far-lowd.md`).
- `bake/src/gltf_bin.rs` 129 — the shared GLB BIN builder · `Bin`
- `bake/src/skin_glb.rs` 273 — skinned GLB: skeleton, skin, clips (or a skeleton and clips alone) · `skinned_to_glb`
- `bake/src/terrain_glb.rs` 872 — terrain base/layer GLBs, vertex lighting and UVs · `terrain_to_glb`, `terrain_layers_to_glb`, `gs_vertex_byte`, `layer_uv`; layer order, quad splits and cutter handling in the module header.
- `bake/src/water_glb.rs` 658 — `WATR` → water GLB + config · `water_to_glb`
- `bake/src/terrain_glb/alignment.rs` 549 — donor drawing on corrected heights/cutters, query-grid prefix, donor painted layers · `Surface::build`, `base_glb`, `layers_glb`
- `bake/src/lowres_glb.rs` 230 — `LOWR` → `lowres_<name>.glb` · `lowres_to_glb`
- `bake/src/ktx2w.rs` 227 — KTX2 RGBA8 writer, full mip chain · `write_rgba8`
- `bake/src/lighting.rs` 1062 — map lighting, fog and sky reduction from `sky_`/`lght` · `lighting_from`, `sky_from`; per-game rules and PROVISIONAL choices in the module header.
- `bake/src/soldier.rs` 691 — soldier model/rig/clip conversion, shared types and regression tests; preserves output API exports · `SOLDIER_CLIPS`, `segment_blends`, `to_skinned_model`, `pose_rig`; cloth routes to `cloth.rs`; rules in the module/API docs.
- `bake/src/soldier/tests.rs` 843 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `bake/src/soldier/output.rs` 720 — soldier/weapon GLBs (a weapon's model and textures from several LVLs, a bone-space one at its bind pose), HUD weapon meshes with vertex colors, animation metadata and texture requests · `bake_soldier`, `bake_soldier_anims`, `bake_weapon`, `bake_textures_flagged`, `texture_flags`, `weapon_nodes`, `BakedWeapon`; alpha, gloss and fire-point rules in the API docs.
- `bake/src/soldier/sheets.rs` 217 — one side LVL's sheets parsed once and each written once from the models' requests, the last request deciding its alpha; the bake's ordered parallel map (`mod-convert` bakes a side's soldiers and weapons on it).
- `bake/src/soldier/render_clips.rs` 449 — Repairs visual clips from owned animation channels and writes meshless companions.
- `bake/src/fpm.rs` 187 — `bake fpm`: a first-person arm model (FPM LVL) as a skinned GLB with its clip-table clips, the `hp_camera` bone added where the rig lacks it · `bake_fpms`, `arm_model`, `BakedFpm`; `analysis/re-first-person-arms.md` §1.
- `bake/src/soldier/lod.rs` 257 — authored `GeometryLowRes` companions, high-rig bind/joint remap at bake time, PS2 strip-count and sphere metadata; issue #69.
- `bake/src/shadow.rs` 224 — BF1 vehicle shadow sidecars beside their models, never a reason to fail a bake · `write_model`, `bake`; `analysis/re-vehicle-shadow.md` §9.
- `bake/src/vehicle_render.rs` 1392 — fingerprinted donor nose/brace, Hailfire quad/crest/pack repairs; subdivided donor rack casings and ear-clipped fitted caps. Original vertex joints, collision and simulation headers stay unchanged; new casing/cap joints follow the donor missile assembly.
- `bake/src/vehicle_offsets.rs` 65 — vehicle selection of the shared fingerprinted vertex-offset mechanism and numeric-table guards.
- `bake/src/vehicle_offsets_table.rs` 118 — Hailfire donor fingerprints, final primitive guards and displacement references; Xbox and PC, both games.
- `bake/src/vehicle_offsets_data0.rs` 954 — Xbox BF1 donor-relative rack/cap vertex displacements.
- `bake/src/vehicle_offsets_data1.rs` 951 — PC BF1 donor-relative rack/cap vertex displacements.
- `bake/src/vehicle_offsets_data2.rs` 948 — Xbox BF2 donor-relative rack/cap vertex displacements.
- `bake/src/vehicle_offsets_data3.rs` 951 — PC BF2 donor-relative rack/cap vertex displacements.
- `bake/src/vehicle.rs` 1472 — SIDE vehicle assets and `vehicles.ron`, including destruction geometry, collision, bind poses and walker and flyer skins · `bake_vehicles`, `VEHICLE_BASES`; output and pose rules in the module header, donor artwork instructions in `vehicle_render.rs` and `vehicle_offsets.rs`; walker metadata in `walker.rs`.
- `bake/src/anim_sets.rs` 354 — resolve soldier animation inventories, sets, masks and root speeds · `Inventory`, `SoldierSets`, `plan_bf1`, `plan_bf2`, `masks`, `root_speed`; algorithms in `bake/src/anim_sets/bf1.rs` and `bf2.rs`; PS2-memory referee: `bake/tests/suite/anim_sets.rs`.
- `bake/src/anim_sets/bf1.rs` 211 — BF1 soldier animation tables and fallbacks · `build`, `Tables`, `FALLBACK`, `weapon_set`; rules in the module and parent `anim_sets.rs` headers.
- `bake/src/anim_sets/bf2.rs` 730 — BF2 soldier animation registration and inherited set resolution · `Registry`, `Registry::register`, `build`, `base_name`; loader rules in the module and parent `anim_sets.rs` headers.
- `bake/src/walker.rs` 313 — walker animation metadata, collision bind points and skin/layer bake · `bake`, `clips`, `prim_points`, `skin_glb`, `skin_glb_of` (the droideka's too), `layer_bones`, `ENTRIES`; entry and pose rules in the module header (`analysis/re-walker.md`).
- `bake/src/droideka.rs` 55 — the droideka's walkerdroid bake: the `cis_walk_droideka` bank's 14 state clips (fold, roll loop, unfold), its skin GLB and collision bind points into the side vehicle manifest · `ENTRIES`, `is_droideka_base`, `bake`, `skin_glb`; the LVL walk is `vehicle.rs`'s `bake_droidekas`; `analysis/re-droideka-unit.md` §4, §7.2 and `analysis/droideka-65.md`.
- `bake/src/bind_pose.rs` 588 — placed-model bind poses, BNAM segments and door/vehicle collision prims (also used by the vehicle bake) · `BindPose`, `pose_bnam`, `BindPose::rest_prims`; transformations and evidence in the module header.
- `bake/src/hardpoints.rs` 201 — model-space bind hardpoints for vehicles and armed buildings across map/common/side bakes · `attach`, `of`, `wants`, `Skeletons`; skeleton lookup and rider axes in the module header.
- `bake/src/turret_rig.rs` 559 — per-node rigid rigs for armed buildings and health/ammo droids · `TurretRigs::of`, `split`, `attach`; splitting, unsupported cross-node triangles and bind metadata in the module header (`analysis/re-turret-draw.md`, `analysis/re-powerup-station.md` §6).
- `bake/src/leafpatch.rs` 381 — leafpatch class properties and attachment replay · `leaf_class`, `attach`, `is_leafpatch`, `is_attach_prop`; replay/caps in the module header (`analysis/re-leafpatch.md` §2–§3, [O]).
- `bake/src/entity_light.rs` 322 — EntityLight classes and prop attachments · `light_class`, `attach`, `Miss`; missing-hardpoint policy in `Miss` (BF2 carrier origin), replay and light fields in the module header (`analysis/re-point-lights.md` §2, `analysis/re-kamino-decks.md` §5).
- `bake/src/cloth.rs` 322 — BF2 worn cloth as rigid-skinned soldier GLB segments; simulation remains deferred (CLOTH2) · `worn_cloths`, `cloth_segment`; eligibility, transforms and pinning in the module header (`analysis/re-cloth.md`, [O]).
- `bake/src/classes.rs` 595 — `entc`/`wpnc`/`ordc`/`expc` → `classes/*.ron` · `bake_classes`
- `bake/src/effects.rs` 470 — layered LVL particle effects and resources → `effects.ron` · `Collected`, `bake_side`, `names`; common/map/side outputs and name dictionary in the module/API docs (`analysis/re-fx.md`).
- `bake/src/door.rs` 463 — BF2 door rigs: triggers, collision/draw motion and sounds · `rigs`, `rig`, `DoorSpec`; clip/transform rules and caveats in the module header (`analysis/re-bf2-doors.md`, [O]).
- `bake/src/animated_prop.rs` 724 — BF2 `animatedprop` rigs (clips, triggers at the bind, catch tracks, bone-ridden prims), the carried-prop attach replay and the skinned GLBs in the map's animated folder · `Spec`, `rig`, `collect`, `Models`, `write`; rules in the module header (B2 `FUN_002321a0` / `FUN_002312c0`, [O]).
- `bake/src/foliage.rs` 770 — terrain foliage placement/tint, path props and grasspatch bake → `foliage.bin` · `bake`, `place`, `tint`, `path_props`, `rng_table`, `grass_class`, `grass_atlas`; ELF-table dependency and arithmetic in the module header (`analysis/re-foliage.md`).
- `bake/src/foliage/tests.rs` 509 — the placement and tint against instances read out of the PS2's RAM (the height is `game::viewer::foliage`'s); the ELF table and grass atlas, the grass class, the path props
- `bake/src/sounds.rs` 930 — SOUND LVL bank/property/stream bake → WAVs and `sounds.ron` · `bake_sounds`; per-sublevel inheritance and engine-graph resolution in `read_sublevels` / `engines`; stream outputs in the module header.
- `bake/src/audio_restore.rs` 178 — optional persistent Python PCM worker for bank tasks and voice encoder threads; little-endian requests, exact-size responses, EOF status checks and child cleanup · `AudioRestore`.
- `bake/src/audio_restore/tests.rs` 176 — synthetic worker protocol, reuse, disabled-byte stability and child lifecycle checks.
- `bake/src/foley.rs` 87 — the LVL's foley tables → `<map>/sounds/foley.ron` (card FOLY; written by `bake sounds`) · `table`, `write`
- `bake/src/sound_names.rs` 367 — names for hashed sound properties · `build_dictionary`
- `bake/src/music_restore.rs` 123 — restore decoded music and write seekable frame-exact FLAC cues.
- `bake/src/global_sound.rs` 615 — retail and restored voice and music indexes.
- `bake/src/adpcm.rs` 239 — SPU2 ADPCM decode · `decode`
- `bake/src/ogg.rs` 281 — Vorbis with a reproducible serial · `encode_mono`
- `bake/src/beep.rs` 150 — BF1 loading beep, optionally restored before the authored pitch variants · `bake_beep`
- `bake/src/hud.rs` 463 — common HUD layouts, fonts, sheets and localised text bake · `bake_hud`, `bake_fonts`, `bake_locl`; `bake_common` integration and spawn-screen resources in the module/API docs (`analysis/re-hud.md`).
- `bake/src/hud/art.rs` 232 — validate larger donor sheets and bake sharper UI-only frame, button and HUD art (#114).
- `bake/src/hud/art/filter.rs` 126 — bounded cubic reconstruction of selected small UI sheets with alpha-aware filtering (#114).
- `bake/src/hud/distance.rs` 136 — generate sub-texel glyph contours and padded signed-distance samples from the player's alpha coverage (#114).
- `bake/src/hud/fonts.rs` 292 — choose larger/cleaner matching glyphs from selected input cores, retain source layout metrics and write SDF atlases plus fingerprints (#114).
- `bake/src/map_icons.rs` 146 — write SIDE minimap textures named by class MapTexture properties into the HUD's shared side directories · `bake`; issue #114.
- `bake/src/hud/menu.rs` 404 — local BF2 Light menu glyphs, native advances, SDF alpha erosion, optional PS2 source and mirrored parentheses (#114).
- `bake/src/hud_layout.rs` 168 — shared stock single-player HUD geometry normalization · `normalize`, native source guards and essential PC hierarchy.
- `bake/src/hud_layout/geometry.rs` 969 — measured PS2 numeric geometry corrections, disambiguated by semantic owner · `Geometry`, `CORRECTIONS`.
- `bake/src/hud_layout/text.rs` 218 — native PC font-role cap origins and selected-atlas metrics · `normalize`, `shift_y`.
- `bake/src/hud_layout/tests.rs` 254 — stock source, hierarchy, duplicate mesh, controls and no-op regressions.
- `bake/src/xbox_icons.rs` 136 — the original Xbox pad's `icon_duke_*` sheets from the player's Xbox `common.lvl` · `bake_xbox_icons`, `ICONS`
- `bake/src/loadscreen.rs` 511 — BF1 loading images, authored zoom targets and overlays, and BF2 still pools and orbit views → KTX2 + RON · `bake_loadscreen`, `bake_loading_layout`, `bake_loading_orbits`
- `bake/src/xbox.rs` 863 — `bake xbox` and `bake xbox-prints`: an Xbox disc's maps, and the PS2 gameplay hashes every bake from one is held to · `bake_xbox`, `print_map`, `write_prints`
- `bake/src/donor.rs` 304 — Card COVR: a BF1 map's Cover hints from the BF2 version of the same map (lead_tmp botre xbox_pc note finding 1). BF2's Yavin Temple authors 973
- `bake/src/world_anims.rs` 68 — `bake world-anims <LVL> <map dir>`: writes every `wrld`'s animations and groups to `<map dir>/world_anims.ron` (`bake map` writes it too); backfills maps baked before the file existed · `read`, `bake`.
- `bake/src/mods.rs` 128 — CLI handlers for `bake mod-inspect` and `bake mod-convert` plus module exports · `inspect`, `convert`.
- `bake/src/mods/mission.rs` 243 — emits translated native OpenBF mission RONs (`mod_<ns>__*.ron`, incl. 2-flag CTF & audio/hero tables) into a mod's cache.
- `bake/src/mods/convert.rs` 350 — versioned content-mod conversion into `openbf_data/mod_cache/<namespace>/` without touching source mod files · `convert_mod`, `emit_progress`.
- `bake/src/mods/world.rs` 132 — assemble mission-selected companion and primary LVL sublevels, then share byte-identical files inside the addon cache · `read_world`, `SharedWorldFiles`
- `bake/src/mods/replace.rs` 1387 — generic stock LVL replacement converter (SIDE classes/soldiers/weapons/vehicles/effects, FPM arms, world textures/maps, load screens, removed companions, patch vs full mode) · `convert_replacements`, `class_patch`, `Replaced`
- `bake/src/stock.rs` 530 — stock asset reader (directory or packed archive), stock source resolver (PC/PS2/Xbox dirs or ISOs), and stock resource catalog writer (`bake stock-catalog`, `bake stock-record`) · `StockAssets`, `StockSources`, `write_catalog`, `map_output_dir`, `stock_outputs`

## manifest — the schema
- `manifest/src/lib.rs` 1468 — shared bake/runtime records and environment root re-exports · `Manifest`, `CommonManifest`, `VehicleManifest`, `ManifestWalker`, `ClassDef`, `FxSet`, `SoundsRon`, `FoleyRon`, `LoadScreen`, `LoadingLayout`, `SoldierSkins`, `ManifestTurretRig`, `music_body`, `foliage_bin`; schema compatibility rules in the crate header.
- `manifest/src/environment.rs` 857 — environment schema: weather, local lights/HDR, foliage and `foliage.bin` codec, water, lighting, fog and sky · `ManifestPrecipitation`, `ManifestWind`, `ManifestLightning`, `ManifestPointLight`, `ManifestHdr`, `ManifestFoliage`, `foliage_bin`, `ManifestWater`, `ManifestLighting`, `ManifestSky`; all names re-exported at crate root.
- `manifest/src/anim_sets.rs` 297 — `soldiers/<model>.sets.ron`: a soldier's animation sets over its GLB's clips, and the two games' slot name tables · `SoldierSets`, `Bf1Sets`, `Bf2Sets`, `bf1::weapon_set`, `bf2::base_name`
- `manifest/src/fpm.rs` 152 — the first-person arm clip tables (BF1 5 rows, BF2 4, 11 columns) and the arm GLB path · `COLUMNS`, `BF1_TABLE`, `BF2_TABLE`, `clip_names`, `glb_path`; `analysis/re-first-person-arms.md` §2.
- `manifest/src/hud.rs` 166 — `hud/*.ron`, `fonts/*.ron`, the `locl` text table · `HudIndex`, `HudLayout`, `HudNode`, `HudArg`, `HudFont`, `HudGlyph`, `HudLocl`, `locl_key`
- `manifest/src/galactic.rs` 357 — Galactic Conquest galaxy schema and the layer format openbf and mods merge over it · `GalaxyDef`, `Body`, `Site`, `Lane`, `LaneEras`, `EraDef`, `Scenario`, `Economy`, `GalaxyLayer`.
- `manifest/src/galactic/rules.rs` 368 — the galaxy's merge and graph rules shared by the bake, the runtime and mod overlays: layer application, derived site tags and default links, lane union, connectivity and two-lane validation · `apply_layer_bodies`, `apply_overlay`, `site_tags`, `site_links`, `union_lanes`, `validate`, `validate_era`, `check_loaded`, `hops`.
- `manifest/src/shell.rs` 139 — shell asset index and JPEG movie frame-pack schema · `ShellIndex`, `ShellMovie`, `FramePack`; format in the module header (`analysis/re-bf2-shell.md` §1, §4).
- `manifest/src/tests.rs` 1467 — the round trip: what the bake writes, the runtime reads
- `manifest/src/tests/hud_files.rs` 62 — HUD layout files round trip.
- `manifest/src/world_anim.rs` 46 — the `world_anims.ron` bake↔runtime schema: per-world animation and group records tagged with the `wrld` that carries them so unloaded mode layers play nothing · `FILE`, `WorldAnimKey`, `WorldAnim`, `WorldAnimGroup`, `WorldAnims`.
- `manifest/src/world_events.rs` 27 — closed action and anchor types for an Instant Action environment program · `WorldEvents`, `Action`, `Anchor`
- `manifest/src/animated_prop.rs` 129 — the `animated_props.ron` bake↔runtime schema: animated prop rigs and the props classes carry on hardpoints; absent on maps with none · `FILE`, `AnimatedProps`, `AnimatedRig`, `AttachedProp`, `PropClip`, `PropTrigger`, `PropAttach`, `PropPrim`.
- `manifest/src/class_patch.rs` 221 — side class patch sidecar schema (`<classes>.patch.ron`) and deterministic application over stock `ClassDef` lists · `ClassPatchFile`, `ClassPatch`, `patch_path`, `apply`

## core — the sim (tick order: the header of `core/src/sim.rs`)

- `core/src/vehicle/flyer/maneuver.rs` 241 — authored starfighter maneuver requests and fixed-tick motion.
- `core/src/vehicle/flyer.rs` 1414 — PS2 BF1/BF2 flight states, speed, attitude, boost and landing restrictions, and BF2's AI curve follower; scoped fidelity in analysis/re-flyer.md · FlyerParams, FollowerParams, FlyerState, FlyerAi, FlightPhase, step, spline_step, curve_at, untilted.
- `core/src/vehicle/flyer/tests.rs` 503 — flight equation, transition, boost, landing and parked-hash regressions.
- `core/src/sim/flyers.rs` 1091 — flight/world down rays, mission bands, hands contact to `core/src/sim/flyer_contact.rs` and an empty craft's rest, the BF2 follower's dispatch and normal-pad integration tests · FlightLimits, Sim::tick_flyers.
- `core/src/sim/flyer_contact.rs` 624 — a craft against hulls and terrain: sub-steps, damage, bounce, jolt and landing (`re-space-assault.md` §11) · `FlyerRow`
- `core/src/ai/flyer_drive.rs` 1126 — a bot at a flyer's pilot seat: BF1's fly agent, altitude and stick law; BF2's path planner and pursuit curve; invented policy named in its header · can_fly, throttle_for, speed_share, stick_to, drive.
- `core/src/ai/flyer_drive/tests.rs` 1559 — boarding through takeoff and flight, the switch, replay, stick/speed/altitude laws and the follower's curves.
- `core/src/ai/flyer_drive/transport.rs` 155 — AI transport departure, hostile hangar approach, landing-region ownership and return on worlds with authored transport routes. Clearance and turnaround timing are interim.
- `core/src/ai/flyer_drive/admission.rs` 178 — BF2 discovery/join class, enable, capacity and direction gates; live-pilot occupancy, atomic plan admission and refused-join loiter; named runtime enable toggles (test callers only).
- `core/src/ai/flyer_weapons.rs` 390 — flyer pilot weapon choice, target evaluation, dps calculations and secondary ordnance firing · `Choice`, `choose`, `object_foe`, `think`, `follow_threats`, `armed_shot`.
- `core/src/sim/flyer_seek.rs` 230 — flyer target seeker curves, human pursuit bias (the nearest human's ride, every slot in slot order) and follower trajectory dispatch · `Sim::tick_flyer_seek`, `Sim::flyer_seek_curve`, `seeks_human`.
- `core/src/sim/pilot_threats.rs` 564 — AI pilot threat tables, combat think schedules, perception cone checks and incoming fire attribution · `Sim::tick_pilot_threats`, `Sim::force_pilot_threat`.
- `core/src/lib.rs` 74 — module roots and fixed tick rate · `TICK_HZ`, `TICK_DT`
- `core/src/shared.rs` 125 — issue #168: `Shared<T>`, setup data a cloned `Sim` shares with its original (an `Arc`, read through `Deref`, written copy-on-write); used inside `CollisionWorld` (bodies, broad phase), `RouteTable` rows, `NavGraph`'s derived tables, `RoutePatches` records and `PositionTable` · `Shared`, `Shared::ptr_eq`
- `core/src/sim.rs` 240 — simulation facade, public re-exports and shared test fixtures · `Sim`, `PadState`, `InputLog`, `Event`, `buttons`; tick order and part ownership are specified in its module header.
- `core/src/sim/rider_health_tests.rs` 245 — a vehicle's health and its riders' are two pools: what reaches each.
- `core/src/sim/round_rules.rs` 47 — derived ground and space-round classification, including Assault, one-flag CTF and landing.
- `core/src/sim/state.rs` 1672 — simulation state (`Sim: Clone`, cheap: map data is shared, issue #168), counters, cheats (session and per player slot, issue #168), per-slot aim-assist profiles, construction and queries; events, the replay hash and the static digest have rows below · `Sim`, `NavStats`, `Cheats`, `AssistProfile`, `Sim::cheats_for_slot`, `Sim::set_slot_cheats`, `Sim::cheats_of`, `Sim::assist_profile`, `Sim::set_slot_assist`, `Hazard`, `LETHAL_LANDING_SPEED`, `omni_radius_for`; door methods and hash referees have separate rows below.
- `core/src/sim/state/events.rs` 536 — what the sim tells the game · `Event`, `Call`, `DeathCause`
- `core/src/sim/landing.rs` 72 — authored landing damage, shield handling, unattributed death and presentation event, plus shared uncredited collision damage helpers · `damage`, `Sim::landing_damage`.
- `core/src/sim/run_over.rs` 78 — hover/treaded run-over damage and speed thresholds for units struck by moving vehicles · `Sim::tick_run_over`.
- `core/src/sim/landing/tests.rs` 118 — safe, partial and lethal landings, both ground rule sets, immunity, cheats, contact vectors and parameter hashes.
- `game/tests/fall_damage.rs` 50 — local Kashyyyk platform-drop regression through the real class, collision and red-flash event path.
- `core/src/sim/state/hash.rs` 472 — the whole-state hash the replay gates read · `Sim::hash`
- `core/src/sim/state/digest.rs` 303 — issue #168: the static gameplay digest, everything the sim reads from map, class, mission and session data that `Sim::hash` does not cover, by named group; every `Sim` field is classified there · `Sim::static_digest`, `Sim::static_digest_groups`, `STATIC_DIGEST_GROUPS`

- `core/src/sim/state/tests.rs` 649 — sim state/query regressions and hash invariants, including the pinned `--sim-hash 100` referee.
- `core/src/sim/state/tests/static_digest.rs` 132 — static digest stability, per-group mismatch naming and the map-sized cost probe.
- `core/src/sim/state/tests/hash_bolts.rs` 177 — HASH field-by-field bolt serialization, predictive-hit continuation and 600-tick repeatability controls.
- `core/src/sim/state/tests/hash_history.rs` 416 — reachable history and continuation probes for state omitted from the sim hash; see its header for the limits of the collision claims.
- `core/src/sim/embed.rs` 456 — the read-only embed oracle (issue #182): is a unit inside a primitive, shut in a closed mesh or an open shell, under the uncut terrain with nothing overhead, overlapping a body, or off the level; shared by the leak census and `round_to_outcome SWEEP_EMBED` · `Sim::embed_state`, `Sim::embed_at`, `Sim::embed_capsule`, `Sim::solid_embed` (the rescue's classes), `Embed`, `EMBED_NAMES`, `EMBED_UNDER`, `EMBED_OVERLAP` (collision side: `CollisionWorld::inside_primitive`, `CollisionWorld::capsule_overlap`, `CollisionWorld::capsule_hull_overlap` for the rescue spot).
- `core/src/sim/axis_clamp.rs` 361 — the axis clamps (issue #182 B2): the level part of a soldier's tick that would carry an axis point (mid-capsule, 0.8, 1.25, 1.7 m of the end stance) through a static SOLDIER face (any face; on a descent, any floor or slope) is undone, and a tick that carries one UP through any face is undone whole, when his axis started outside the bodies · `Sim::keep_axis_side`, `Sim::keep_head_under`, `AXIS_HEIGHTS`, `AXIS_CLEAR`.
- `core/src/sim/rescue.rs` 662 — the rescue (issue #182 B4): a unit inside a primitive, a watertight mesh or under the uncut terrain for 3 checks 8 ticks apart goes back to his last clear spot (waiting up to 4 checks for a vehicle hull parked there to leave), else dies (`DeathCause::Embedded`, one ticket, a forced move's attacker credited as for a fall); a soldier falling in place (wedged) for 8 checks the same · `Rescue`, `Sim::rescue_embedded`, `RESCUE_EVERY`, `RESCUE_PATIENCE`, `RESCUE_HULL_WAITS`, `WEDGE_MOVE`, `WEDGE_PATIENCE`, `Sim::rescue_off`, `Sim::rescue_counts`, `Event::Rescued`.
- `core/src/sim/doors.rs` 82 — door ticking and opening-leaf queries · `tick_doors`, `door_opening`, `opening_leaf_over` (DR2 / MOUTH2 / DOORS).
- `core/src/sim/animated_props.rs` 163 — the animated props' tick: triggers and catches over live units, the held soldier's kill, moved bodies, the hold and pad lock · `tick_props`, `prop_hold`, `prop_locks`.
- `core/src/sim/trace.rs` 200 — SHASH read-only canonical per-tick hash stream, quantization and bounded full tuples · `TraceWriter`, `POSITION_QUANTUM`, `HEALTH_QUANTUM`, `CAPTURE_QUANTUM`, `TIMER_QUANTUM`.
- `core/src/sim/trace/tests.rs` 180 — SHASH replay equality/first divergence, independent wire vectors, field sensitivity, read-only controls and legacy hash pins.
- `core/src/sim/xdet_tests.rs` 262 — XDET's cross-CPU determinism battery (ignored `xdet_battery`: twelve fixture scenes, `scenario tick hash` lines) run by `scripts/xdet.sh` on Linux, Windows and aarch64 (LAN_MULTIPLAYER.md §7).
- `core/src/sim/input.rs` 983 — pad/button definitions, input logs and replay, player aim-assist acquisition and reticle picks; includes replay, pad-slot and assist tests · `PadState` (`fire_lag`: a press fired part way into its tick's turn; `pick`: a spawn-screen mouse pick, `ScreenPick`; `view_lag`: the LAN host's lag-compensation stamp), `buttons`, `InputLog`, `AimTarget`, `Sim::run_log`, `Sim::magnet_at`, `cone_score`; see the module header and `analysis/re-aim-assist.md`.
- `core/src/sim/input/tests.rs` 926 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `core/src/sim/foot_lock.rs` 417 — the on-foot launcher lock on every ground map (BF2's rule): the lock button's pick, the 2 s hold, the 25.8° dwell gate, the 175 m reach and the slower dwell past 100 m (ours) and the HUD getters (the lock box on a vehicle's weak part in sight); space rounds keep the magnet · `FootLock`, `Sim::tick_foot_lock`, `Sim::foot_lock_target`, `Sim::foot_lock_weak`, `Sim::foot_lock_charge`, `Sim::space_round`, `FOOT_REACH`, `foot_dwell_scale`.
- `core/src/sim/foot_lock/tests.rs` 685 — auto lock, pick limits, dwell reset, 2 s hold, press reload or cycle, the far dwell and the 185 m loss, on both games' ground rules; BF1 torpedo lock and its named deviation; space magnet unchanged, silent hash.
- `core/src/sim/lock_on.rs` 516 — flyer and vehicle target lock-on, target cycling, hold-to-clear and missile launch readiness · `LockOn`, `LockTarget`, `Sim::tick_lock_on`, `Sim::lock_on_target`, `Sim::lock_on_ready`.
- `core/src/sim/lock_on/tests.rs` 366 — lock-on acquisition, target cycle memory, hold clear, LOS obstruction and firing ready tests.
- `core/src/sim/target_hints.rs` 243 — pilot target hint candidate caching, cone pruning and friendly/enemy marker lists, one list per player slot · `TargetHint`, `TargetHints`, `Sim::update_target_hints`, `Sim::tick_target_hints`.
- `core/src/sim/population.rs` 91 — optional per-team combatant targets; reserved human slots, cap changes and replenishment limits.
- `core/src/sim/native_teams.rs` 638 — directed team relations, native member pools, objective and separate native spawn paths and waves · `AllySpawn`, `NativeSpawnPost`, `Sim::add_native_team_with_posts`.
- `core/src/sim/spawn.rs` 282 — shared spawn stages, class weights, wave clock, the round-start entrance window (`OPENING_STAGGER_TICKS`) and placement helpers; facade for runtime and regression modules.
- `core/src/sim/spawn/runtime.rs` 1689 — spawning, the round-start entrance (`Sim::stagger_opening_ai`: the opening bots back in on seeded delays over 10 s), no-overspawn shedding, AI class weights, spawn screens/post selection, the class gate with the slot's career costs (UNLK3) and spawn-floor reachability · `Sim::spawn`, `Sim::spawn_ai`, `Sim::spawn_posts`, `Sim::class_refusal`, `Sim::spawn_cost`, `Sim::floor_flood`, `Sim::floor_path`. Both floor searches track accepted cells by grid position and storey. Their queues determine traversal order.
- `core/src/sim/spawn/runtime/floor.rs` 210 — bounded floor floods, capsule-clear steps and floor paths · `Sim::floor_reach`, `floor_flood`, `soldier_clear`, `floor_path`, `floor_path_near`
- `core/src/sim/spawn/humans.rs` 236 — issue #168: a human joining a running round behind the spawn screens and leaving with a bot taking over, at no ticket cost · `Sim::join_human`, `Sim::leave_human`, `JoinError`, `MAX_PLAYER_SLOTS`.
- `core/src/sim/spawn/class_change.rs` 303 — issue #28: change class at a friendly command post while alive (use-button reach and facing, in-place swap, health carried, per-class per-life ammo) · `Sim::class_change_post`, `class_change_open`, `class_change_accept`.
- `core/src/sim/spawn/tests.rs` 1324 — spawn waves, the round-start entrance, class shares, command walkers, respawn seating and post selection regressions; shared screen fixtures.
- `core/src/sim/spawn/tests/class_change.rs` 354 — issue #28 class-change regressions: reach, facing, team posts, health carry, ammo memory and death reset.
- `core/src/sim/spawn/tests/walker_placement.rs` 260 — live command-walker spawn segments, collision filters, RNG and fallback placement.
- `core/src/sim/spawn/tests/humans.rs` 262 — issue #168 multi-human regressions: per-slot cheats and medal careers, mid-round join and leave, the combatant target.
- `core/src/sim/spawn/tests/screens.rs` 499 — spawn-screen flow, carousel timing, class refusal and replay regressions.
- `core/src/sim/abilities.rs` 86 — shared officer radius query and activation · `ability_targets`, `fire_ability`.
- `core/src/sim/blast.rs` 1070 — shared explosion area-damage path · `Sim::explode`, `soldier_blast_sphere`, `BLAST_GATHER_MAX`; gather, LOS, falloff and team rules are specified in the module header and `analysis/re-vehicle-death.md` §2–§5.
- `core/src/sim/adaptive.rs` 274 — adaptive difficulty (OURS): the bots facing humans on one side drift up to 10 % in aim error and reaction from the humans' ticket or points standing, dead band, 10 s smoothed integer updates, off bots-only and with humans on both sides, hashed only while drifted; tests in `adaptive/tests.rs` · `Adaptive`, `Sim::adaptive_factor`, `Sim::aim_widen`, `target_for`, `smooth`.
- `core/src/sim/bounds.rs` 1082 — playable-level floor resolution, arc/hub walkability, rim/kill-floor tests and lost-bot floor return paths · `Sim::resolve_nav_floors`, `Sim::level_at`, `Sim::rim_drop`, `Sim::return_point`, `Sim::return_path`, `Sim::floor_walk_to`, `Sim::floor_line`, `ReturnPath`, `Sim::arc_unwalkable`, `Sim::lands_under_the_map`, `Level`; floor/return rules are specified here and in `analysis/re-kill-floor.md`. Trapped hubs are pinned by `game/tests/suite/nav_walls.rs`; kill-floor/under-map deaths bypass invincibility.
- `core/src/sim/bounds/tests.rs` 667 — floor resolution, arc walled/walkable, per-hub start check, rim and kill-floor regressions.
- `core/src/sim/buffs.rs` 221 — shared timed buff state, refresh, hashing, healing and attributed poison · `Buffs`, `tick_buffs`.
- `core/src/sim/combat.rs` 1023 — the bolt sweep (`sweep_bodies`, `sweep_bolt`; a past tick's `SweepBodies` meet the hulls through their poses then, for lag compensation), bolt impacts, damage, kills/tickets and impact explosions; environmental death and cheat exemptions; includes damage/death regressions · `Sim::kill_environment`; see module header, with blasts routed through `Sim::explode`.
- `core/src/sim/combat/tests.rs` 1270 — the bolt, damage and kill tests, including the shield-depleting station impact.
- `core/src/sim/round.rs` 649 — command-post registration/capture, conquest bleed, difficulty handicap and round outcome; includes capture/defeat/handicap tests · `Sim::add_cp`; rules are in the module header.
- `core/src/sim/seats.rs` 1067 — human/bot vehicle entry, explicit AI-call/player-order claim-budget reconciliation, follower boarding, pickup clock/output and claim-maintenance write-back, all-AI bailout dispatch/census, takeover and exit placement, driver input and rider transport · `Sim::use_pass`, `Sim::ai_use_pass`, `Sim::enter_target`, `Sim::enter_seat`, `Sim::enter_vehicle`, `Sim::exit_vehicle`, `Sim::shut_in`, `Sim::shut_in_solid`, `driver_input`; see module header, `analysis/re-vehicles.md` §5 and `analysis/re-hover.md` §5.2.
- `core/src/sim/seats/tests.rs` 883 — vehicle entry/refusal/takeover, follower boarding/seat contention, driving, exit placement and input-shaping regressions on flat ground with the TAT1 skiff fixture.
- `core/src/sim/damage_regions.rs` 253 — authored `damage` regions (Mustafar's lava and steam): the name's keys, and per-update damage to soldiers and vehicles whose sphere touches one · `DamageRegion`, `Sim::tick_damage_regions`.
- `core/src/sim/self_turrets.rs` 1015 — placed BF2 self-piloted building controllers, targeting and shared seat-gun dispatch (issue #91).
- `core/src/sim/guns.rs` 884 — mounted weapon ticking, seat switching and live look/eye/barrel queries for human and bot riders · `Sim::next_seat`, `Sim::switch_pass`, `Sim::seat_gun`, `Sim::seat_look`, `SeatLook`; shared weapon firing and bot fairness checks are specified in the header and `analysis/re-vehicles.md` §5/§9.
- `core/src/sim/guns/tests.rs` 1207 — seat-switch/charge-tenure, human charge release, firing/aimer, occupancy-hash and bot-gunner regressions, including Mygeeto turret camera/building, barrel and muzzle alignment (TURR).
- `core/src/sim/step.rs` 1879 — fixed-tick orchestration (and `Sim::step_predicted`, issue #168: the same tick with no bot think, each bot replaying its last think's pad, no wall clock; presentation only), wait-start and routed-departure calls, unit separation, shared soldier wall response, uphill jump contact, flyer deck carry and floor contact, and descent preview · `Sim::step`, `Sim::step_predicted`; tick order is in `sim.rs`; regressions live in `core/src/sim/step/tests.rs`.
- `core/src/sim/step/aim.rs` 225 — human zoom state and aim rays extracted from `step.rs` · `Sim::aim_hit`, `Sim::human_shot`, `Sim::tick_zoom`, `AIM_RAY_START`, `AIM_RAY_LENGTH`, `SCOPE_AIM_LENGTH`, `FAR_AIM_LENGTH`; aim details in `analysis/re-aim-assist.md` §10 and zoom details in `analysis/re-zoom.md` §5.
- `core/src/sim/think_pool.rs` 376 — issue #168 (§8b): the bots' thinks on persistent worker threads in fixed interleaved partitions, results in unit-index order, so every thread count gives the same tick; `Sim::think_threads` (not hashed) defaults to available parallelism minus one, between 1 and 4, `OPENBF_SIM_THREADS=N` overrides (1 = the serial pass) · `default_think_threads`; the per-thread caches and why each worker's are its own are in the module header.
- `core/src/sim/step/tests.rs` 1806 — sim tick, salvo blast-clearance, separation and determinism regressions, extracted from the step implementation.
- `core/src/sim/step/tests/predict.rs` 166 — issue #168: a clone steps hash-identically for 300 ticks and keeps sharing its map; a predicted step moves the local player as the confirmed one when the bots leave him be, and diverges harmlessly near them.
- `core/src/sim/step/tests/scratch.rs` 45 — retained AI scratch versus fresh allocation: hashes, event order and buffer lifetime.
- `core/src/sim/vehicles.rs` 1271 — vehicle slots, pickup/charge-tenure, pending-call and boarding-maintenance lifecycle, occupancy/team synchronization, hull damage/death, pad spawning/decay, vehicle ticking and collision hull synchronization; includes lifecycle/hash/pad/hull tests · `Sim::spawn_vehicle`, `Sim::seat_unit`, `Sim::unseat_unit`, `Sim::vehicle_team`, `Sim::damage_vehicle`, `Sim::impact_vehicle`, `Sim::destroy_vehicle`, `Sim::add_vehicle_pad`, `Sim::tick_walkers`, `Sim::sync_hulls`. Only the seat/unseat writers update both `Seat.occupant` and `Unit.mount`; lifecycle rules are specified in the header.
- `core/src/sim/traffic.rs` 188 — walker/hover priority, fixed-tick hold and bounded bypass direction
- `core/src/sim/hover_pairs.rs` 129 — solid hover/treaded pair contacts, model-mass/relative-velocity response and collision impacts · `contacts`.
- `core/src/sim/hover_pairs/tests.rs` 250 — pair separation, subset/owner/death filtering, primitive/mesh contacts, mass/damage and player/AI/empty-seat regressions.
- `core/src/sim/traffic/tests.rs` 251 — strict priority, contact hold/hash, separation, nearest contact and mesh-mover controls
- `core/src/sim/vehicles/tests.rs` 1467 — the vehicle lifecycle tests.
- `core/src/sim/droidekas.rs` 446 — the droideka's sim step: pad edges into fold/deploy/shield/jump and the player's held ball sprint, the bot form order, collision capsules by form, bot barrel convergence within authored aimer limits, fire gating and barrels, events (`Event::Droideka`), shield and ordnance spheres in the world · `Sim::step_droideka`, `Unit::ai_eye`, `Unit::droideka_point`, `Unit::droideka_shield`, `Unit::droideka_spheres`, `Unit::droideka_gun`, `Unit::droideka_muzzle`, `Unit::lend_droideka_shield` (blasts through `Health`), `Unit::separation_radius`.
- `core/src/sim/droidekas/tests.rs` 881 — Droideka sim inputs, look preview and no-zoom contracts.
- `core/src/sim/droidekas/tests/aim.rs` 316 — bot droideka ramp hits, barrel convergence and aimer limits, world-level pitch, slope deployment, class-eye perception and human-shot controls.
- `core/src/sim/step/tests/jet.rs` 163 — JETP in the sim: the spawn tank and the second tap, the infinite-fuel cheat, a jet replay's hash, a hover against a wall, the mission ceiling.
- `core/src/sim/step/tests/ramps.rs` 124 — running jump clearance across uphill, level and downhill mesh floors, both games' rules, walk/sprint speeds and press timings; uphill jumps respect an overlapping ramp's approach side.
- `core/src/sim/deck.rs` 150 — a soldier standing on a flyer: the platform record, the carry, the throw, the tip, the let-go and the rider held at a hangar shield · `Sim::touch_deck`, `Sim::carry_on_deck`, `Sim::leave_deck`, `Sim::hold_at_walls`; `analysis/re-flyer-deck.md`.
- `core/src/sim/deck/tests.rs` 254 — the deck record, carry, throw, tip, let-go and the hangar-shield holds.
- `core/src/sim/look.rs` 296 — keyboard + mouse look: seat-gun look by angle, hover/walker mouse driving (walker free yaw with authored hull following), the between-tick view preview (the mouse's, and a controller's held stick with the aim assist), and the preview folded over several pads (a LAN peer's pending inputs, issue #168) · `LookPreview`, `MOUSE_STEER`, `Sim::look_preview`, `Sim::look_preview_over`, `seat_look`, `walker_aim`, `mouse_drive`; rules in `analysis/plan/FEATURE_SET.md` (Platform & meta).
- `core/src/sim/look/tests.rs` 397 — mouse aim/respawn independence, mouse look past the turn rate, pitch/prone limits, zoom scaling, preview == tick, folded preview == stepping the pads (mouse, stick, mixed, past the pitch limit; no write), old-log compatibility and mouse-log replay.
- `core/src/rng.rs` 49 — SCE `rand()`, the seeded RNG · `SimRng`
- `core/src/lcg.rs` 140 — the gameplay LCG (spread, delays) · `GameLcg`
- `core/src/fmath.rs` 712 — deterministic `libm` transcendental entry points · `sin_cos`, `atan2`, `asin`; `GLAM_SCALAR_MATH` (a compile-time refusal and the `glam_runs_scalar_math_on_every_cpu` test: glam must run `scalar-math`, LAN_MULTIPLAYER.md §7); the method/path/function-value/glam referees check recursive `core/src` and non-presentation `game/src` usage, with counted drawing-expression exceptions in mixed files; `no_wall_clock_in_core` allows wall-clock reads only in two diagnostic timers. Scope and allowed operations are specified in the header.
- `core/src/soldier.rs` 1265 — soldier stance, ground/air movement, floor contact, roll, the prone double tap, sprint/energy, jump and jet rules (card JETP: fuel, the jump-jet, the hover, the Jedi double jump, the fly-height ceiling) · `Soldier`, `SoldierConstants`, `GroundRules`, `AirEnv`; detailed rules and provenance are in the module header, `analysis/re-stance-roll.md` and `analysis/re-soldier-ground.md` (including SKIRT).
- `core/src/soldier/step.rs` 393 — one soldier tick on foot · `Soldier::step_looking`
- `core/src/soldier/air.rs` 467 — knockback, take-off, the jet pack and steering in the air · `Soldier::knock`, `take_off`, `step_jet`, `air_steer`
- `core/src/soldier/tests.rs` 1466 — soldier stance/ground/jump reference vectors and uphill/contact regressions, including Kamino pod-skirt behavior (SKIRT); see `analysis/re-stance-roll.md` §5.
- `core/src/soldier/tests/fc_timers.rs` 56 — FC-FALL measured BF2 stand/sprint one-second boundary, overrun and landing-reset controls.
- `core/src/soldier/tests/fc_sprint.rs` 58 — Issue #103 repeated refused-roll edges preserve sprint drain and empty-bar exit.
- `core/src/soldier/tests/juni.rs` 436 — JUNI merged BF2 jump laws: matched-class take-off and complete-flight rows, real Sim caller, eligibility/lock/energy boundaries and original Thrown controls.
- `core/src/soldier/tests/jet.rs` 682 — JETP jets against `analysis/re-jetpack.md` §6: the kick, the border and energy gates, the dark trooper's leap and fuel, the jet trooper's hover speeds, flight time and refill, BF1 on BF2's rules, the tap-off, landing, the ceiling, the Jedi double jump, Vader's hover, the hash.
- `core/src/soldier/tests/prone_tap.rs` 159 — the `[ours]` prone double tap (2026-10-28): every stationary tap and JUMP transition, the 1 s window edges, the roll unchanged, and the bots' press mirror (`stance_tap_after`, `jump_stands_after`) against the step.
- `core/src/unit.rs` 1434 — combat-unit state/handles, active weapon selection, camera sections/chase camera, aim/fire points, zoom and target aim-error blocks · `Unit`, `UnitSpec`, `UnitHandle`, `Unit::active_weapon`, `Zoom`, `CameraSection`, `camera_section`, `IdealCamera`, `AimBlock`, `AIM_BOX_MIN`/`MAX`, `SPAWN_PITCH`; camera/error rules and tests live with these types (AIMA, ZOOM, CLSE2).
- `core/src/unit/tests.rs` 216 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `core/src/droideka.rs` 429 — the droideka entity (card DEKU/DEKS): the 14-state form machine (fold, unfold, the step dispatch), shield toggle, ordnance spheres, water wear and deterministic hashing; class, shield, ball and walk forms in `core/src/droideka/` · `Droideka`, `Form`, `Order`, `Cue`, `Sphere`, `local_to_world`, `ray_sphere`; module rules in `analysis/re-droideka-unit.md` and `analysis/droideka-65.md`.
- `core/src/droideka/tests.rs` 888 — Native droideka form, motion and shield controls.
- `core/src/droideka/class.rs` 363 — the droideka's class keys from both discs (named keys and the uncracked `HASH_*` ones), clip frames, camera sections and the rates derived from them · `DroidekaClass`, `ClipInfo`, `default_clips`, `CAMERA_*`.
- `core/src/droideka/shield.rs` 116 — the shield's class keys and points: the damage it takes first and what it passes on (`analysis/re-droideka-unit.md` §2) · `ShieldClass`, `Shield::absorb`.
- `core/src/droideka/ball.rs` 160 — the ball form: the sprint and the jump on the shared bar (drain, jump cost, lockout) and the rolling integrator.
- `core/src/droideka/walk.rs` 138 — the walk form: leg steps, turns and the walked move.
- `core/src/vehicle.rs` 562 — vehicle entity/spec, seats/mounts, team/hull state and collision damage · `Vehicle`, `VehicleSpec`, `SeatSetup`, `VehicleHandle`, `Seat`, `SeatKind`, `Mount`, `is_ring`, `impact_damage`, `collision_desc`; see module header and `analysis/re-vehicles.md` §5–§8. Occupancy writers are in `core/src/sim/vehicles.rs`.
- `core/src/vehicle/hover.rs` 1079 — BF2-ground-handling hover integrator: drive, contacts, springs, boost/energy and bike jump · `HoverParams`, `HoverInput`, `HoverState`, `JumpParams`, `HullBody`, `HullShape`, `ContactSource`, `step`, `drive`, `springs`, `contacts`, `terrain_sphere`; called by `Sim::tick_hovers`. Order, frames, formulas and provisional cases are specified in the header, `analysis/re-hover.md` and `analysis/re-vehicle-rest.md` §5; input timer shaping belongs to the seat pass.
- `core/src/vehicle/tow.rs` 46 — Posed walker tow primitives and world-space ray query · `TowPrimitive`, `TowFrames`.
- `core/src/vehicle/walker.rs` 1010 — BF2-ground-handling walker integrator, clip-driven locomotion, terrain/leg/building contacts and drawn leg heading · `WalkerParams`, `WalkerState`, `Clip`, `LegPair`, `WalkerWorld`, `step`, `legs_rot`, `TRANSITIONS`; see module header and `analysis/re-walker.md` §2–§9.
- `core/src/vehicle/walker/tests.rs` 410 — walker reference-vector and locomotion/boost/turn/leg/clip regressions using `analysis/re-walker.md` §14.6's AT-ST fixture on flat ground.
- `core/src/vehicle/gun.rs` 992 — mounted-gun setup/state, aimer and model-frame angle helpers · `Aimer`, `GunSetup`, `GunWeapon`, `GunState`, `AIM_RAY`, `dir`, `angles`, `turned`, `wrap_angle`, `within`; see module header and `analysis/re-vehicles.md` §5/§9 for limits, rates, fire points and pilot behavior.
- `core/src/vehicle/hover/tests.rs` 1119 — hover equation/reference-vector, determinism, boost/jump and terrain/building/hull-contact regressions; owns the shared TAT1 skiff fixture · `skiff`; see `analysis/re-hover.md` §4/§6/§7/§9/§13.5 and HSTEP/HHUL.
- `core/src/vehicle_pad.rs` 190 — vehicle spawn-pad definitions and counters · `VehiclePad`, `PadDef`, `PadClass`; `analysis/re-vehicles.md` §7 and the module header specify countdown, spawn-count and idle behavior; faction class resolution belongs to `game::vehicle_pads`.
- `core/src/weapon.rs` 1435 — weapon class data, fire cycle (with the `ammo` and `clip` cheats, CHEAT2), spread, cyclic shot tilts and replay state, clips, grenade/zoom keys and AI range; re-exports ordnance/damage types · `WeaponClass`, `Health`, `WeaponState::with_clips`, `Thrown`, `floats` (an ODF value's N floats), `zoom_press`, `zoom_at`, `ai_range`; `Thrown::throw_as_bf2` applies BF2 throw behaviour to BF1 classes fielded on BF2 maps. BF1 maps use BF1 grenade rules (GRNP). Rules and provenance live in source docs and `analysis/re-blaster-damage.md`.
- `core/src/weapon/class.rs` 698 — weapon class parsing, native rifle presets, range, zoom and capability queries · `WeaponClass` methods; re-exported type and method paths unchanged
- `core/src/weapon/ability.rs` 65 — parsed BF2 radius ability configuration · `Ability`.
- `core/src/weapon/dispenser.rs` 62 — dispenser properties for pickups and placed explosives, launch speed and failed-shot ammo restoration · `Dispenser<I>::new`, `Dispenser::speed`, `WeaponState::refund_dispense`; reuses grenade cycle defaults; `analysis/re-grenades.md` §5.1.
- `core/src/weapon/repair.rs` 61 — authored repair-tool channels and amounts · Repair::from_props; analysis/re-build-zones.md.
- `core/src/weapon/ordnance.rs` 583 — ordnance/explosion class data and parsing, blast falloff, damage descriptors and health/shield application · `OrdnanceClass`, `ExplosionClass`, `Health`, `HealthType`, `DamageDesc`, `blast_falloff`; re-exported by `weapon`; provenance in the parent module.
- `core/src/weapon/tests.rs` 1124 — re-blaster-damage §9's reference vectors and the state-machine behaviours
- `core/src/weapon/tests/dispenser_bounds.rs` 85 — FC-BOUNDS held re-trigger, inactive weapon and unusual charge-duration regressions.
- `core/src/weapon/tests/ammo.rs` 136 — loaded and reserve clips, finite exhaustion, reload timing and conservation
- `core/src/sticky.rs` 621 — thrown-ordnance class and instance physics: flight, bounce, stick/rest and fuse · `StickyClass`, `Sticky`, `bounce`, `throw_dir`; see module header and `analysis/re-grenades.md` §4 `[O]`. World sweeps/blasts belong to `core/src/sim/ordnance.rs`.
- `core/src/laser.rs` 427 — render-only bolt/laser appearance and light properties · `LaserLook`; setter, fade, width and per-game light rules are in the header and `analysis/re-bolt.md` §1–§5 `[O]`.
- `core/src/flash.rs` 309 — render-only muzzle-flash class properties, fade and aim matrix · `MuzzleFlashLook`, `matrix`; see module header and `analysis/re-muzzle-flash.md` §1–§4 `[O]`.
- `core/src/impact.rs` 281 — render-only impact/trail/explosion effect selection · `Surface`, `ImpactLook`, `ExplosionLook`; see module header and `analysis/re-fx.md` §7 `[O]` for surface slots, defaults and per-game effect lists.
- `core/src/projectile.rs` 543 — bolts, one predictive ray at spawn and complete replay serialization · `Bolt`
- `core/src/sim/pickups.rs` 518 — dropped-item tables/state, drop and pickup ticking · `ItemClass`, `DropTable`, `Pickup`, `Sim::add_item_class`, `drop_item`, `dispense_shots`, shared `spawn_pickup`, `tick_pickups`; the buff state is `Buffs` in `buffs.rs`; rules are in the header and `analysis/re-powerups.md` §3–§5. Damage applies buffs through `buff_scale` in `combat.rs`.
- `core/src/sim/awards.rs` 513 — BF2 career medals (one career per player slot), per-life earning, the player’s earned and session award bits on ground maps, the unlock/lock rule the switch, guided launch, bot weapon choice and the unit screen share, and the in-hand swap when the medals change · `Sim::award_bits`, `Sim::weapon_locked`, `Sim::class_weapon_locked`, `Sim::install_slot_medal_career`, `Sim::slot_medal_counts`; tests in `core/src/sim/awards/tests.rs`; `analysis/re-grenades.md` §2.4.
- `core/src/sim/awards/tests.rs` 479 — player kit swaps, award effects, career thresholds, and earning while bonuses are disabled.
- `core/src/sim/abilities/tests.rs` 352 — officer effects, duration, radius, self targeting, bot policy, ammo and replay regressions.
- `core/src/sim/pickups/tests.rs` 499 — pickup drop-table, lifetime/pool, per-game touch/grant/velocity, energy/buff and hash referees; see `analysis/re-powerups.md` §3–§5.
- `core/src/sim/pickups/tests/dispensers.rs` 244 — dispenser supply, both firing channels, failed-spawn refunds, pool/owner limits, flight, lifetime, hashing and ammo-refill exclusion.
- `core/src/sim/stations.rs` 432 — health/ammo/vehicle station class/state and serving ticks · `StationClass`, `StationAnim`, `Station`, `Sim::add_station_class`, `tick_stations`; reach, clock, grants and destruction rules in `analysis/re-powerup-station.md` §3/§4/§14.
- `core/src/sim/repair.rs` 396 — fusion-cutter target acquisition, energy-gated pulses, station rebuilding and fallen building turrets (`Target::Building`) · Sim::repair_station; analysis/re-build-zones.md.
- `core/src/sim/building_turrets.rs` 356 — a map's building turrets: spawn on their building, the fall to wreck / pad / hidden (model and collision), no regeneration (ours), the cutter's rebuild at MaxHealth · `BuildingTurret`, `TurretFall`, `Sim::add_building_turret`, `Sim::repair_building`, `Sim::building_down`; analysis/re-build-zones.md 1 (card TBLD).
- `core/src/sim/building_turrets/tests.rs` 322 — a fallen turret's bodies and rise at MaxHealth only, no rise by itself in 300 s, the cutter's heal / rebuild / build rates (mutation-checked).
- `core/src/sim/repair/tests.rs` 522 — repair/rebuild progress, relation/range/occlusion/energy, collision restoration and hash regressions.
- `core/src/station_motion.rs` 93 — deterministic station idle/serving clock shared by collision and drawing; its state and private generator enter the replay hash.
- `core/src/sim/stations/tests.rs` 251 — station rate/remainder, reach, team/liveness, ammo-cap and serving-state referees; see `analysis/re-powerup-station.md` §3/§4.
- `core/src/sim/stations/tests/destruction.rs` 258 — station bullet and splash damage, building/team multipliers, wreck collision, service shutdown, chained explosions and deterministic fixed-step coverage.
- `core/src/sim/ordnance.rs` 799 — soldier weapon channels/cycles/switching, held projectile shots, grenade launches and flight/contact/fuse/blast ticking · `Sim::held_weapons`, shared `Sim::soldier_shots` dispatch, `Sim::launch`, `Sim::tick_stickies`; see module header and `analysis/re-grenades.md` `[O]`. Includes PS2 throw-vector referee `core/tests/data/grenade_ps2_bf2.txt`, BF1-as-BF2 and mesh-floor regressions (GRNP/GRFL).
- `core/src/sim/ordnance/tests.rs` 1432 — the soldier weapon and grenade tests.
- `core/src/aim_assist.rs` 654 — BF1 aim-assist magnetism · `apply`
- `core/src/water.rs` 136 — the water plane as the sim sees it: one level plus the WMAP wet-cell mask (a nibble per 32 m cell, the PS2's clamped lookup), and the downward crossing tested at the crossing's cell · `WetMask`, `Plane`; `Sim::water_plane` / `Sim::water_under`; `analysis/re-fx.md` §15. The mask and oscillation flag are load-time inputs like `water_level`; `Sim::water_plane` adds the deterministic flat-water bob from the sim tick.
- `core/src/sim/weak_lock.rs` 154 — OURS: a human's launcher lock goes to the vehicle's weak part in sight nearest the reticle, and the weak-spot factor a strike deals on a ground map, any round, locked or not (x4 on the AT-TE, the AT-AT and the spider walker, x2 on the rest, per class in `Sim::weak_spot_factor`; space keeps the data's) · `GROUND_WEAK_SPOT_FACTOR`, `HEAVY_WALKER_WEAK_SPOT_FACTOR`, `struck_factor`, `Sim::ground_weak_spot_factor`, `Sim::weak_part`, `Sim::weak_part_point`, `Sim::foot_weak_part`. Note: `analysis/re-ordnance-kinds.md` §5.1.
- `core/src/sim/weak_lock/tests.rs` 815 — lock point choice, hidden and covered parts, a part at 150 m, homing to the part, the class's factor for locked, unlocked and rifle strikes on the part (x2, and x4 on a big walker's row) and x1 beside it, a moving and a turned vehicle, the dwell and hold on a part, bots plain, space keeps the data's factor, the silent hash.
- `core/src/sim/water.rs` 55 — PS2 soldier drowning and fire-point submersion; fixed-tick breath state lives on `Soldier`, water height/mask/bob are shared map inputs. `core/tests/drowning.rs` pins measured timelines, both weapon channels, queued salvos, surface resets and replay hashes.
- `core/src/boundary.rs` 96 — the map boundary's point test and countdown time; only the remote droid reads it so far · `Boundary`, `leaving_time`.
- `core/src/heightfield.rs` 413 — terrain triangle height/normal queries and bounds-assisted ray-march probes · `Heightfield`, `HeightProbe`; interpolation and probe rules are specified in the module header.
- `core/src/collision.rs` 344 — collision facade, public re-exports, shared conversions/fixtures and step/ground constants · `STEP_HEIGHT`, `WALKABLE_MIN_NY`, `TERRAIN_BURY`, `NO_GROUND`; layer semantics, determinism and the parry 0.22.1 contact workaround are specified in its header.
- `core/src/collision/prim_contact.rs` 271 — deepest overlap of one hull primitive with the world, low point and bound radius · `PrimContact`, `bounding_radius`
- `core/src/collision/shape.rs` 1503 — collision geometry, body/layer/hull/cutter types and mesh construction · `Capsule`, `Aabb`, `Shape`, `trimesh`, `convex_hull_mesh`, `Layers`, `Body`, `HullPart`; includes layer-mask and analytic-cylinder oracle tests. `Body::ground_extent` supplies the vehicle footprints in `core/src/ai/avoid.rs`; detailed shape rules live here.
- `core/src/collision/shape/mesh_ray.rs` 81 — a mesh ray with parry's traversal and triangle hits, sharing the ray's reciprocals between the BVH's boxes · `cast`.
- `core/src/collision/shape/mesh_ray/tests.rs` 131 — the box cost and whole mesh rays against parry, bit for bit, ties and backfaces included.
- `core/src/collision/world.rs` 1488 — collision-world storage, deterministic broad-phase candidates, moving map bodies and live vehicle hulls (bodies and broad phase in `Shared`; the live grid stamp `grid_for` kept beside it, issue #168) · `CollisionWorld`, `CollisionWorld::shares_static_with`, `CollisionWorld::hull_poses`, `BodyGrid`, `CollisionWorld::move_body`, `CollisionWorld::set_hull`, `HullFilter`; ordering, mover envelopes and hull filtering are specified in the header/type docs.
- `core/src/collision/traffic.rs` 79 — swept walker/hover hull translations; local-to-world contact normals
- `core/src/collision/vehicle_pairs.rs` 35 — posed moving primitives against another vehicle's VEHICLE subset · `CollisionWorld::vehicle_part_contacts`.
- `core/src/collision/ceilings.rs` 153 — the capsule sweep a rising soldier stops under · `CollisionWorld::ceiling_sweep`
- `core/src/collision/rays.rs` 1594 — terrain-cut, ground/world/terrain ray, enclosing-mesh and lead queries · `is_cut_by`, `CollisionWorld::ray_down`, `CollisionWorld::ray`, `CollisionWorld::ray_with`, `CollisionWorld::ray_past`, `CollisionWorld::ray_past_owners`, `CollisionWorld::enclosing`, `ray_heightfield`, `ray_terrain_ps2`; `ray_past` skips a turret's own building (TURR), `enclosing` serves shut-in tests (VMESH). BF2 grenade terrain-segment rules are specified here and in `analysis/re-grenades.md` §13.2 `[O]`.
- `core/src/collision/cost.rs` 173 — what a tick's rays cost, counted for the slow-frame log and read by nothing in the sim · `RayCost`, `WorstCast`, `take`.
- `core/src/collision/walls.rs` 10 — facade for soldier wall queries and their tests; preserves wall-query constant exports.
- `core/src/collision/walls/queries.rs` 1620 — soldier wall push-out/sweeps, ledges (and lips: a floor-like face met over the step pushes level)/substeps, hull-shape contacts and parry contact workaround · `CollisionWorld::push_out`, `CollisionWorld::push_out_soldier`, `CollisionWorld::push_out_soldier_hulls`, `CollisionWorld::push_out_soldier_from`, `CollisionWorld::wall_sweep`, `CollisionWorld::wall_sweep_body`, `CollisionWorld::wall_sweep_small`, `shape_contacts`, `mesh_contact`, `pushes_past`; detailed rules are in source docs, `collision.rs` and `analysis/re-soldier-walls.md`.
- `core/src/collision/walls/tests.rs` 1374 — wall push/sweep, substep, ledge, hull contact and parry-mirror regression tests; paths remain `collision::walls::tests`.
- `core/src/region.rs` 260 — box / sphere / cylinder regions · `Region`
- `core/src/cp.rs` 623 — posts: capture machine, bleed, domination · `CommandPost`
- `core/src/digest.rs` 246 — the byte feeder of the static digest: the sim hash's FNV arithmetic over raw bytes or `Debug` text · `Fnv64`
- `core/src/door.rs` 291 — BF2 self-opening door state, triggers, sound edges and clip pose sampling · `Door`, `DoorBody`, `Trigger`, `Edge`, `sample`; see module header and `analysis/re-bf2-doors.md` `[O]`.
- `core/src/animated_prop.rs` 450 — BF2 animated prop state: idle loop, one-shot trigger clips, the catch, the blend chase of points and bodies · `AnimatedProp`, `Setup`, `Trigger`, `Catch`, `Body`; disc update B2 `FUN_002312c0` and the port's differences in the module header.
- `core/src/battle.rs` 372 — reinforcements, no-overspawn · `Battle`
- `core/src/announcer.rs` 798 — pure announcer request rules, serialized voice queue, speaker handles and script bleed state · `Announcer`, `VoiceQueue`, `PostLines`, `ScriptBleed`, `Line::speaker`; `game::announce` owns audio playback. Gates and timing are specified in the header and `analysis/re-announcer.md`.
- `core/src/music.rs` 740 — pure battle-music state, scheduling and playback/fade rules · `Ambient`, `Player`, `Music`, `Rule`, `state_bf1` (PROVISIONAL), `state_bf2`; `game::music` owns audio playback. See module header and `analysis/re-ambience-music.md` §3 `[O]`; includes PS2-state and Naboo timeline referees.
- `core/src/nav.rs` 1671 — authored planning graph, PS2 locate/router, XZ unit-locate deviation D17, barrier detours and switches (route rows and the derived `comp`/`adj` tables in `Shared`) · `NavGraph`, `NavGraph::shares_tables_with`, `locate`, `locate_unit_on`, `detour`, `set_barriers`; geometry/search rules and provenance are in the module header.
- `core/src/nav/barriers.rs` 147 — authored barrier geometry: containment, segment crossings and silhouette corners · `Barrier` methods
- `core/src/nav/tests.rs` 1177 — planning-graph locate, route-choice/BFS, jet-arc, route-byte, barrier and corner-detour regressions (LOC3/OBST2).
- `core/src/nav/flank.rs` 321 — derived alternative flank routes and match-share draws (OURS, D5) · `FlankTable`, `FlankRoute`, `NavGraph::flank_table`, `NavGraph::authored_route`, `share_draw`, `origin`, `join`; built by `Sim::build_flank`. Construction, acceptance and joining rules are in the header and `analysis/bot-design.md` 6.2.
- `core/src/nav/flank/tests.rs` 138 — flank-table alternate-route acceptance, traversal and share-draw regressions on small graphs; owns shared diamond-graph fixture · `graph`.
- `core/src/route_patch.rs` 323 — BF2 `plnp` route patches: Block/UnblockPlanningGraphArcs on the route table · `RoutePatches`
- `core/src/ai.rs` 885 — AI facade, public re-exports, shared fixtures and shared tuning constants (PROVISIONAL, including vehicle boarding/driving) · `HOLD_RANGE`, `THINK_PERIOD`, `PROBE_DIST`; layer ownership is in its header and `analysis/bot-design.md`, with source evidence in `analysis/re-soldier-ai.md`.
- `core/src/ai/supply.rs` 348 — local health/ammo bot deployment, recipient claims, quiet-combat scheduling and secondary-channel release · `SupplyState`, `DropPlan`; original evidence and named port rules in `analysis/re-powerups.md` §13.
- `core/src/ai/supply/tests.rs` 544 — self/ally collection, enemy/full/empty controls, independent pickup suppression, cooldown, secondary selection, combat, emergency/lifecycle, claims and deterministic hashing.
- `core/src/ai/items.rs` 149 — BF2 pickup detour scan, need checks, waypoint return and deterministic state · ItemSeek, ItemDetour; analysis/re-powerups.md.
- `core/src/ai/droideka.rs` 64 — bot droideka rules (`analysis/re-droideka-unit.md` §5): roll to travel and recover (OURS), deploy to fight, fights only inside 10 m or when hit, never targets flyers, stands to shoot and raises the shield over half · `form_order`, `takes_fight`, `steer`, `SIGHT_FIGHT`, `SHIELD_RAISE`.
- `core/src/ai/droideka/tests.rs` 193 — Droideka bot form and shield-choice contracts.
- `core/src/ai/items/tests.rs` 258 — pickup-seeking need, range, cooldown, route-return and replay regressions.
- `core/src/ai/state.rs` 1493 — persistent per-unit AI state and hash, including generation-safe pilot pickup clocks and BF1 departure attempt, BF1 release time, independent boarding maintenance and next-think call identities, human boarding issuer provenance and autonomous-search deadline, grouped by owning layer, plus un-hashed think diagnostics · `AiState`, `FightState`, `Route`, `NavTick`, `SteerPick`, `RouteSource`, `RideState`, `LostState`, `HoldState`, `StallState`, `MoverState`, `Walk`, `WalkAsk`, `Behaviour`. Field rules and hash regression live here.
- `core/src/ai/state/bookkeeping.rs` 396 — navigation tick diagnostics, neutral AI initialization and retained-state serialization · `NavTick`, `AiState::hash_into`; public paths retained by the facade
- `core/src/ai/state/tests.rs` 448 — AI state lifecycle and optional replay-hash regression tests; extracted unchanged to keep the runtime module below the strict size limit.
- `core/src/ai/stall.rs` 880 — last-resort stalled-bot recovery/recycling (OURS, PROVISIONAL) and its regressions · `watch`, `send_off`; net-progress/failed-window rules and the once-per-place floor-walk escape are specified in its header/source docs; off-level recovery belongs to `LostState`/bounds.
- `core/src/ai/command.rs` 358 — squad-order AI scratch state and cleanup, with follow/hold/release regressions · `CmdState`, `AiState::cmd_clear`; execution belongs to `squad::steer`.
- `core/src/ai/draw.rs` 427 — deterministic per-unit hash randomness, named salts and stance draws; includes stance regressions · `unit_rand`, `unit_unit`, `unit_dir`, `route_rand`, `stance_hold`; header specifies its separation from the sim LCG.
- `core/src/ai/route.rs` 1164 — bot objectives, graph legs, same-storey hub/waypoint/post selection, private route writes, route advancement and the progress window · `plan_leg`, `mover`, `advance_route`, `post_point`, `aim_last_leg`, `unit_goal_hub`. Rules are in the module/method docs; regressions are in `core/src/ai/route/tests.rs`.
- `core/src/ai/route/hubs.rs` 341 — the hub a unit routes from: waypoints, drawn points, floors and levels · `hub_waypoint`, `hub_point`, `start_hub`, `level_hub`, `post_hub`; `first_leg` / `floor_walked` serve SPNC's census
- `core/src/ai/route/retarget.rs` 540 — choose a post, approach point or hunt goal and resolve its hub on the correct floor · `retarget`, `retarget_to_post`, `retarget_board`, `retarget_hunt`
- `core/src/ai/route/tests.rs` 1488 — AI route, same-storey/arrival, post/hub waypoint and barrier/corner-detour regressions, including deck spawn, per-unit hub points and progress-window continuation (DAGS/HUBP/MOUTH).
- `core/src/ai/avoid.rs` 1247 — foot-bot obstacle avoidance and parked-vehicle footprints (OURS, PROVISIONAL) · `pick`, `clear`, `footprint`, `foot_ahead`, `at_foot_of`; side commitment, leave/corner/rim rules and traversal regressions live here; see `analysis/bot-design.md` 4.7. Probe ownership is `steer.rs`.
- `core/src/ai/steer.rs` 1366 — AI wall/hull, barrier, floor/steep-band/ramp and opening-door probes; includes walking regressions · `rotate_xz`, `way_ahead`, `Stop`, `StopKind`; `way_ahead` is diagnostic only. Probe rules are specified in the header/source docs; heading selection belongs to `avoid.rs`.
- `core/src/ai/tactic.rs` 1436 — card TPOS: the derived position/cover table and the Tactician’s fighter position selection, hold/cycle and reservations · `PositionTable`, `Position`, `Source`, `build`, `fight`, `grant`, `keep`; see the module header and `analysis/bot-design.md` 4.1 / 4.6 for generation, filtering and timing rules. Diagnostic ownership stays here: `covered_from_target` (B12), `NavTick::tpos_ev` / `tpos_funnel` and the sweep’s `fightsplit` / `tactician` / `tfunnel` lines.
- `core/src/ai/tactic/cover.rs` 96 — directional cover masks and indexed position queries · `Position` and `PositionTable` methods, `sector_bit`, `sector_pair`
- `core/src/ai/tactic/tests.rs` 1505 — position-table/Tactician regressions: generation/reachability, candidate scoring, reservations/spacing, cover cycle, arrivals/deadlines and friend/grenade safety (TPOS/TPOSR); cases and constants live in the tests.
- `core/src/ai/team.rs` 626 — derived think-window unit grid, follow spacing and team Cover/Flank roles · `UnitGrid`, `Sim::units_within`, `follow_ease`, `board`, `flank_cap`; shared perception stays in `perception::tell`. Grid lifetime/order, role rules and constants are specified in the header and `analysis/bot-design.md` 4.1/4.3/6.2; derived grid is not hashed.
- `core/src/ai/team/tests.rs` 471 — unit-grid equivalence/lifetime, follow spacing and Cover/Flank role regressions, including diamond-route behavior.
- `core/src/ai/brain.rs` 101 — per-unit dispatch, shared tick context, and movement/gun finish plans. Ground bots use the ground brain. Space and proxies use legacy.
- `core/src/ai/brain/ground.rs` 580 — ground bot tick pipeline, from perception and destination updates to intent, gunner, mover and settled behaviour, with last-resort descent before relocation.
- `core/src/ai/brain/ground/tests.rs` 220 — foot aim, vehicle approach and movement witnesses against the ground brain.
- `core/src/ai/brain/legacy.rs` 1160 — frozen priority chain for space bots and difficulty proxies.
- `core/src/ai/brain/situation.rs` 96 — per-think Sense and per-tick Frame, Cands and Post inputs, read at their original points.
- `core/src/ai/brain/selector.rs` 129 — fixed destination and walk priorities, numeric scores and late melee ownership.
- `core/src/ai/brain/selector/tests.rs` 155 — exhaustive comparison of selector owners, goals, arrival and diagnostic codes against the previous chain.
- `core/src/ai/brain/intent.rs` 208 — aim and goal composition, movement codes and requested actions.
- `core/src/ai/brain/doing.rs` 115 — settle the final behaviour tag and its existing reason after the walk outcome.
- `core/src/ai/brain/behaviours.rs` 58 — ordered walk outcome dispatch and its context.
- `core/src/ai/brain/behaviours/board.rs` 45 — boarding calls and claims, final approach and upkeep.
- `core/src/ai/brain/behaviours/fight.rs` 816 — fight and hold positions, reactions, grenade evasion and Tactician outcomes.
- `core/src/ai/brain/behaviours/fight/tests.rs` 1269 — fight positions, reactions, grenade and recovery regressions.
- `core/src/ai/brain/behaviours/melee.rs` 53 — late melee choice, releasing position state and overriding the walk request.
- `core/src/ai/brain/behaviours/order.rs` 47 — squad order travel and Cover-role upkeep.
- `core/src/ai/brain/behaviours/overwatch.rs` 10 — recovery when a sniper cannot reach its spot.
- `core/src/ai/brain/behaviours/pickup.rs` 20 — item candidate and failed detour cleanup.
- `core/src/ai/brain/behaviours/recover.rs` 754 — off-level return, failed-walk recovery, a descent from a stranded shelf and lost-bot jump probes.
- `core/src/ai/brain/behaviours/serve.rs` 10 — failed repair-walk claim release and recovery.
- `core/src/ai/brain/behaviours/travel.rs` 75 — route advancement, base travel goal and the final health-station approach.
- `core/src/ai/abilities.rs` 183 — pure officer support, remote-droid and auto-turret (the BF2 cluster rule) selection through secondary fire and switch inputs · `input` (re-exported as `ai::ability_input` in `ai.rs`).
- `core/src/ai/arsenal.rs` 993 — foot-bot weapon/grenade choice, vehicle/crowd preferences, throw claims/ballistics and sniper sidearm selection · `think`, `think_droid`, `choose`, `score`, `against_vehicle`, `against_droid`, `droid_suited`, `is_crowd`, `vehicle_bonus`, `grenade_forced`, `armed`, `Armed`, `lob`, `lob_aim`, `sidearm`; scoring has PROVISIONAL branches. Rules and provenance are in the header, `analysis/re-grenades.md` 7 and `analysis/re-soldier-ai.md` 22.
- `core/src/ai/arsenal/tests.rs` 1792 — AI weapon-choice/grenade solver, window/group/claim/safety and vehicle/crowd combat regressions, including full sim scenes (GRAI/GRAIA/HVYW).
- `core/src/ai/snipe.rs` 398 — purposeful sniper Overwatch selection, reservation, travel and hold upkeep (OURS, PROVISIONAL) · `is_sniper`, `pick`, `lane`, `upkeep`, `holds`, `arrive`, `walk_failed`; see module header and `analysis/bot-design.md` 4.3. Close-range sidearm choice belongs to `arsenal::sidearm`.
- `core/src/ai/think_memo.rs` 136 — what a tick's thinks already asked a frozen world: lane rays and floor walks, open only during the thinks · `during_thinks`, `lane`, `walk`
- `core/src/ai/fix.rs` 468 — a cutter carrier's broken-turret objective (OURS, card TBLD): the 50 m pick ahead of post / spot / ring, one claim a turret, give-up and release, the walk and the cutter plan for the mover and gunner · `FixState`, `cutter`, `upkeep`, `walk`, `serve_plan`.
- `core/src/ai/snipe/tests.rs` 482 — sniper lane/spot reservation, quiet-lane expiry, perch reachability and close-range sidearm regressions (SNPR).
- `core/src/ai/gunner_foot.rs` 1488 — foot-bot gunner, writer of look sticks and triggers, including the Serve and Droideka finish modes: aim/error tracking, bursts/charge/tap, weapon requests and friend line/blast safety · `run`, `AimRequest` (`Droid`: an enemy remote droid's lead point), `GunReport`, `yaw_toward`, `seen_aim`, `error_dir` (the aim error turns every tick, ours), `track_step` (the PS2's D9 tracker law), `fire_discipline`, `charge`, `track_error`, `radius`, `stance_factor`, `range_table`; BF1 shooter-error tracking is PROVISIONAL; BF2 uses the target error block. Detailed rules and regressions live here; see `analysis/bot-design.md` 3/4.8. BF2 target error state belongs to `unit::AimBlock`.
- `core/src/ai/gunner_foot/tests.rs` 1855 — foot-gunner aiming, burst, tap, hold, blast-clearance and dispersion regressions; reference assertions remain with their fixtures · `ai::gunner_foot::tests`
- `core/src/ai/gunner_foot/tests/droideka.rs` 54 — class-rate pitch control for droidekas with ordinary-soldier controls.
- `core/src/ai/gunner_foot/tests/radius_rows.rs` 89 — 80 rows of PS2 RAM (BF2 Kamino, units at rest: size term, stance word, error, visibility, cap, radius) that `gunner_foot::radius` must reproduce (card CLSE2)
- `core/src/ai/mover.rs` 1409 — foot-bot mover, sole writer of move sticks, ROLL_STANCE and JUMP: destination/arrival, stance, movement execution, finish modes and walk outcome · `run`, `MoveRequest`, `Moved`, `finish`; see module header and `analysis/bot-design.md` 3/4.7. Jet mode supplies flight input, `avoid::pick` supplies headings, and `route::progress` handles the leg window. The last-resort recovery belongs to `stall`. Arrival/floor and blocked-walk regressions live here.
- `core/src/ai/ride.rs` 911 — bot vehicle boarding claims/travel, delayed BF1 call delivery over retained Hold/Follow commands (WGORD), explicit unarmed-seat provenance (WGPAS/PILEIN), source-budget concurrent BF1 claims after think write-back (WGMUL), seated dispatch, first routed departure, subsequent reached-post command-walker departures (WGNXT), initial pickup, BF1 release expiry, BF2 human precedence and maintained-claim waits, low-health all-AI bailout and dismount decisions · `claim`, `deliver_call`, `claim_seat`, `board_goal`, `board_point`, `command`, `drive`, `set_out`, `at_drop`; `Sim::ai_use_pass` executes requests. Driver laws belong to `hover_drive`/`walker_drive`, building-turret decisions to `man`; includes boarding/driving/gunner regressions.
- `core/src/ai/ride/tests/mod.rs` 897 — existing mod regressions extracted from the facade; logical test module paths and selectors unchanged
- `core/src/ai/ride/tests/order_scene.rs` 79 — the order scene `get_out_tests` and `pile_in_tests` share.
- `core/src/ai/ride/tests/pile_in_tests.rs` 568 — actual PILE IN pad edges, capacity/delayed-think/eligibility/lifecycle/order/hash regressions and field/idle/follower controls.
- `core/src/ai/ride/tests/get_out_tests.rs` 648 — actual EVERYONE OUT pad edges, scheduled exits, own-search deadline and explicit reentry, membership, retained orders, lifecycle and hash regressions.
- `core/src/ai/ride/tests/call_board_tests.rs` 1250 — GBOARD natural BF1 call-to-next-think claim/entry/departure scenes, ten call/autonomous controls, identity/admission/order/lifecycle/arbitration/clock/hash referees; WGORD issuer-death cleanup and explicit player-slot generation reuse.
- `core/src/ai/ride/tests/passenger_call_tests.rs` 893 — WGPAS 48 and WGMUL 32 actual-step called-seat scenes; exact source budget/priority/freshness/generation, simultaneous think/write-back, AI/player occupancy, capacity shrink, departure in both issuer orders, no-call policy, provenance/hash/cooldown/lifecycle and long pickup controls.
- `core/src/ai/ride/tests/seat_call_tests.rs` 341 — WGSEAT actual-step 64-scene capacity/armament/source matrix, independent start/departure principals and next-think unavailable-seat admission in both unit orders.
- `core/src/ai/ride/tests/post_setout_tests.rs` 655 — WGNXT natural 48-scene post-stop/capture/next-route matrix, repeated success/failure, delayed recipient write-back/orders, seat/range controls and lifecycle/hash referees.
- `core/src/ai/ride/tests/setout_call_tests.rs` 484 — WGOUT actual-step natural/public phases, independent departure rolls, late recipients in either index order, route/turn/tenure controls and unaffected traces.
- `core/src/ai/ride/tests/wait_call_tests.rs` 462 — WGCAL actual wait-start calls: natural/public entry phases, delayed/failed rolls, both index orders, 3-D issue membership, next-think boarding/departure, lifecycle and unchanged trace controls.
- `core/src/ai/ride/tests/claim_wait_tests.rs` 634 — CWAIT natural long-approach/departure scenes, freshness/give-up/identity and slot-reuse continuations, progress/aim/bailout controls and permanent-completion referee.
- `core/src/ai/ride/tests/order_wait_tests.rs` 681 — WPOKE actual button-edge repairs and controls, mounted reach, scheduled consumption, maintained/expired claims, generation/tenure resets and hash continuations.
- `core/src/ai/ride/tests/human_wait_tests.rs` 488 — HWAIT natural boarding, human eligibility/geometry, deadline, slot-generation, completion and tenure regressions; direct predicate boundaries and route/RNG/event/bailout controls.
- `core/src/ai/man.rs` 570 — purposeful bot building-turret offers/claims with autonomous-search cooldown and obsolete ground-maintenance cleanup, threat/defense tests and exit rules (OURS, D11) · `offer_pass`, `purpose`, `hittable`, `defends`, `front_line`, `known`, `arc_holds`, `arc_of`, `exit_rule`, `endgame`, `seated`, `is_turret`, `seat_gun`; see module header and `analysis/bot-design.md` 6.1.
- `core/src/ai/man/tests.rs` 1515 — turret-purpose/offer, capacity, exit/cooldown and unreached-claim regressions; includes recoilless gunner aim, arc, own-building LOS, downward fire and charge/lifecycle controls (TURR/TAIM/STCHG).
- `core/src/ai/hover_drive.rs` 526 — bot hover stick law and path-driving wrapper · `sticks`, `Class`, `Body`, `Order`, `look_ahead`, `stuck`, `probe_ray`, `drive`; `RideState::hover` carries raw sticks. Equations, obstacle/unstick rules and provenance are in the module header and `analysis/re-hover-ai.md` `[O]`.
- `core/src/ai/hover_drive/tests.rs` 310 — hover-AI stick law against 347 PS2 RAM rows, with bike, obstacle probe, unstick, path look-ahead/stuck and segment-retention regressions; boarding/dismount scenes belong to `ride`.
- `core/src/ai/hover_drive/tests/ps2_rows.rs` 381 — the 347 rows (numbers read from PS2 RAM, card HAIS's ps2_rows.csv) · `ROWS`, `BRANCHES`
- `core/src/ai/walker_drive.rs` 450 — bot walker stick law and path-driving wrapper · `sticks`, `Class`, `Body`, `drive`, `ARRIVE`, `COMMAND_ENDGAME`; `RideState::sticks` carries raw sticks. Turn/strafe/arrival and command-walker/tauntaun rules are in source docs and `analysis/re-walker-ai.md` `[O]`.
- `core/src/ai/walker_drive/tests.rs` 1273 — walker-AI law against 145 PS2 RAM rows and flat-ground AT-ST/BF1/spider convergence, post travel, command-walker stay-aboard and natural empty/full pickup regressions (WAI/WALKB1/WAIT4).
- `core/src/ai/walker_drive/tests/ps2_rows.rs` 155 — the 145 rows (numbers read from PS2 RAM, the RE session's ps2_rows.csv) · `ROWS`
- `core/src/ai/gunner.rs` 450 — seated-bot aim/fire requests, shared foot-gunner charge release/fire gates and barrel-cone checks · `aim`, `Look`; `Sim::seat_gun` executes them. Rules and PROVISIONAL AI-gunner limitations are in the module header; building-turret aim state belongs to `ManState::aim`.
- `core/src/ai/arcm.rs` 221 — failed-link memory, team arc exclusions and back-and-forth detection · `ArcmState`, `Osc`, `ArcFails`; OURS, `analysis/bot-design.md` §9 D20.
- `core/src/ai/dfocus.rs` 280 — Card DFOCUS (D25, OURS): focus fire on HUMAN players at Hard and Elite. The holders of a human's hit tokens (`super::tokn`) are his focusers: at
- `core/src/ai/proxy.rs` 738 — fixed human proxy profiles, its frozen tier rows, shared tier targeting, health-droid and post choices · `Profile`, `Strength`, `FROZEN_TIERS`, `frozen_tier`, `objective` (an ordinary hunter keeps the commander's attack draw), `front`, `mend`, `pick`, `TARGETS`.
- `core/src/ai/census.rs` 494 — bot census (rework stage 0, diagnostics only): far-human preference (D1), tier-lever bits, think-cost histogram · `d1`, `think_levers`, `BotCensus` (by row, vs-human, proxy), `CensusCell`, `ThinkHist`, `LV_*`, `D1_*`.
- `core/src/ai/tokn.rs` 265 — Card TOKN (D24, OURS): damage pacing against HUMAN players - hit tokens. Each human has a budget of tokens per difficulty ([`budget`]); a bot's
- `core/src/ai/unseen.rs` 190 — Card UNSN (D23, OURS): a bot the stall watch gives up is moved on, not killed, when no human can see it happen. The recycle of card RCYC
- `core/src/ai/wake.rs` 135 — early bot think on hits, near misses and newly seen enemies, with wake cooldown · `HIT`, `NEAR`, `SEEN`; OURS, `analysis/bot-design.md` §9 D21.
- `core/src/ai/why.rs` 430 — Card WHY: a reason code on every behaviour change and on every failed walk of a bot (`analysis/bot-design.md` 4.4, 4.5: "every walk has an
- `core/src/ai/wake/tests.rs` 156 — Card HYST: the early think's tests.
- `core/src/ai/unseen/tests.rs` 215 — tests for `core/src/ai/unseen`
- `core/src/ai/tokn/tests.rs` 254 — tests for `core/src/ai/tokn`
- `core/src/ai/proxy/hand.rs` 136 — proxy-only player aim and held-trigger model · `Hand`, `aim`, `tolerance`, `holds`, `tap`.
- `core/src/ai/proxy/tests.rs` 874 — profile and goal tests, including health droid service and disconnected or stale route controls
- `core/src/ai/census/tests.rs` 157 — D1 bits, census fold, histogram and hash-independence tests
- `core/src/ai/dfocus/tests.rs` 371 — tests for `core/src/ai/dfocus`
- `core/src/ai/arcm/tests.rs` 290 — Card ARCM: the back-and-forth detector, the bot's closed arcs, the team's count and the route draw round them.
- `core/src/commander.rs` 1041 — persistent per-bot Conquest post goals and defend-hint allocation · `TeamPlan`, `plan`, `draw_post`, `defend_cap`, `post_threatened`; per-game redraw rules and port defender limits are specified in the header and `analysis/re-conquest-goal.md`.
- `core/src/ai/flyer_drive/tow.rs` 141 — openbf tow-crew coordination: a bot pilot seeks an exposed walker for a rear gunner within a cable-length budget and stands off for the rear arc; measure: a stock Hoth bot's approach with a human rear gunner.
- `core/src/sim/fall_credit.rs` 199 — issue #173: credit a fall death to the attacker who choked, pushed, pulled, shoved or blasted the victim, under the damage path's friendly-fire rule · `ForcedMove`, `Sim::forced_move_counts`.
- `core/src/sim/force/fall_credit_tests.rs` 480 — focused issue #173 fall-credit regressions over choke, push, pull, shove, blast and friendly fire.
- `core/src/sim/seat_assist.rs` 269 — issue #164: controller aim assist for a human gunner in a building turret, along the seat camera ray with the seat's first weapon · `seat_magnet`.
- `core/src/sim/seat_assist/tests.rs` 519 — issue #164 turret-gunner magnet regressions.
- `core/src/goals.rs` 1359 — the mission script's AI goal manager (`AddAIGoal` / `DeleteAIGoal` / `ClearAIGoals`): 20 weighted slots, per-team filing, Defend/CTF/escort steering and noise/hint policies, deterministic and hashed · `AiGoals`, `GoalKind`, `GoalTarget`, `Steer`, `CtfMember`, `DefendHold`, `SLOTS`, `add`, `delete`, `clear`, `step`, `hash_into`, `defend_walk`, `defend_look`, `target_pos`; `analysis/re-conquest-goal.md` §1.
- `core/src/commander/tests.rs` 1311 — the commander's tests.
- `core/src/perception.rs` 971 — contact memory, view/LOS, target acquisition and teammate contact sharing · `scan` (enemy remote droids are candidates too: `Foe`, `alive`, `foe_motion`, `droid_view_distance`), `tell`, `choose_target`, `choose_target_with`, `los_seat`, `past_buildings`; turret muzzle/own-building/arc behavior is specified with the helpers (TURR). Fairness requires a held perception contact; see module header.
- `core/src/perception/tests.rs` 1277 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `core/src/skill.rs` 1034 — the four difficulty tiers (Easy, Normal, Hard, Elite; the maintainer, 2026-10-28), skill vector, tier-dependent grenade/reaction choices and the per-team human-surplus rule (card DTEAM) · `Difficulty`, `Skill`, `Tier`, `Tier::react`, `TRACKER_SHARE`, `Skill::tracker_skill`, `team_skill`, `TeamSkill`; provisional tier values and provenance are specified in the module header.
- `core/src/squad.rs` 1301 — BF1 squad orders, pending-call cancellation on actual player orders, tenure-bound mounted release delivery, pending acknowledgments and follow/hold/release execution, generation-bound ground-pilot PILE IN/EVERYONE OUT, own-search suppression and follower vehicle goals · `Order`, `Pending`, `BoardIssuer`, `Command`, `steer`; rules and replay regressions live here and in `analysis/re-squad-orders.md` (SQACK).

## game — the binary and its library

- `game/src/dlc.rs` 109 — optional Republic and CIS heroes the Hero Options row can put on every BF2 map, labels and animation descriptors.
- `game/src/dlc/tests.rs` 556 — content-gated hero lifecycle, every-map, effect layer, tentacle and absent-addon hash checks.
- `game/src/vehicle_class/flyer.rs` 295 — flyer class defaults and property routing, including turret first refusal, destructible-chunk fallback and the path follower's numbers · FlyerClass.
- `game/src/main/sim_trace.rs` 436 — SHASH headless CLI, input validation and fixture or baked mission setup; a log's extra slots are their own player slots (`UnitSpec::player_in_slot`) · `run`.
- `game/src/main/round_setup.rs` 282 — the shell's Instant Action battle setup and a LAN `RoundSetup` through the same function, and every peer's round build (issue #168) · `shell_setup`, `battle_setup`, `build_round`; the round-trip/equality test.
- `game/src/main/net_soak.rs` 812 — `--net-soak`: host + guests in one process on a real baked map over `LinkSim` in virtual time; a mid-round join, a cut link and reconnect, host and guest cheat traffic, `--perturb-at` instrument check, `--predict` (every peer runs the local prediction; its cost, depth and corrections reported); per-tick hash checks, latency, catch-up and bytes/s as JSON · `run`, `SoakArgs`, `scripted_profile`, `default_armies`.
- `game/src/main/desync_report.rs` 191 — `--desync-report FILE [FILE]`: reads LAN desync reports, prints the first differing tick and group, compares static digests and re-simulates to say which side this build agrees with · `run`.
- `game/src/main/static_digest.rs` 279 — `--static-digest`: builds a round the way every LAN peer does and prints its static digest groups per map/mode, for the cross-source matrix · `run`.
- `game/src/main/net_real.rs` 446 — `--net-host` / `--net-join ADDR`: the same soak over real UDP between machines, headless, status every 2 s; both sides time `--seconds` from round start and end on a PASS/FAIL verdict that fails when nothing was compared (no other player, no hash checks, differing copies, a refused or lost connection); a `session-stats` build records each peer's round · `host`, `join`, `verdict`.
- `game/src/main.rs` 681 — binary CLI and mode dispatch; flags and environment variables are specified in its module header · `main`, `ViewerArgs`, `BattleSetup`. The binary loads its parts with `#[path]` because the library owns `game/src/`.
- `game/src/main/battle.rs` 1756 — battle construction and shared draw/HUD setup, including the installed-turret bounds/readout fixture; no spawn panel while the death camera runs (ground maps) · `make_walk`, `walk_draws`, `hud_model`, `spawn_model`.
- `game/src/main/battle/vehicle_start.rs` 289 — CLI vehicle matching, guarded pad spawning and startup tests · `seat_player_in_vehicle`.
- `game/src/main/battle/native_spawn_tests.rs` 468 — owned-content Dune Sea and Jabba native launches, post lifecycle, animation/audio inputs and deterministic controls through `make_walk`.
- `game/src/main/battle/ctf_hud.rs` 241 — CTF HUD markers: the sight line past the viewer's own vehicle and building, and a marker's clamped screen position · `visible`, `marker_screen`, `hud_hints`.
- `game/src/main/headless.rs` 1346 — offscreen bench, frame/orbit capture, walk/ride replay, scene reports and the asset-free scripted aim referee · `run_bench`, `run_headless`, `run_aim_replay`, `tick_event_feed` (drains unused HUD output each replay tick).
- `game/src/main/headless/detailed_bench.rs` 507 — opt-in raw CPU tick and full replay-render frame measurements (thread CPU, instructions, allocations, memory), cold GPU objects, periodic sim hashes and captures · `run`.
- `game/src/main/windowed.rs` 2424 — windowed shell/loading/battle state machine (the battle setup is `round_setup::shell_setup`; a LAN round's is the host's `RoundSetup`, built by `round_setup::build_round` with nothing local written into its sim) (the window opens maximized: `window_attributes`), the Instant Action playlist played row by row (a LAN round's end goes to the lobby: `net_round_over`, a LAN load that fails too), per-tick event/audio and black-box hooks, pause/cheats and profile autosave (a LAN round's pause never freezes the battle: `App::frozen`), including newly earned class kills · `App`, `run_windowed`, `run_shell`, `run_lan`, `play_event_sounds`, `start_take`.
- `game/src/main/windowed/tests.rs` 636 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `game/src/main/windowed/events.rs` 1942 — native window lifecycle and application event dispatch; the battle frame steps the single-player accumulator or a LAN peer's `LocalView` through one tick hook, draws the net meter (F7) and banners, the lobby screen (`Screen::Lobby`), a decided LAN round's `round_decided` · `ApplicationHandler for App`; headless automation never starts this path
- `game/src/main/extensions_host.rs` 324 — bundled extension discovery (`--list-extensions`), CLI overrides (`--vr`/`--desktop`/`--no-vr`/`--enable-ext`/`--disable-ext`), capability resolution, startup error reporting (`last_startup_error.ron` + `startup_error.log`), and launcher relaunch on startup failure · `resolve_startup`, `report_startup_error`, `clear_startup_error`, `print_extensions_ron`
- `game/src/main/windowed/xr.rs` 179 — per-frame host routing between `App` (`game`) and an active `ActiveDisplayExtension` (`extensions::runtime`), stereo eye preparation (`live_view`, `prepare_soldiers`, `place_tracked_muzzle`), menu cursor forwarding, stats screen pointing, and battle frame presentation · `App::renderer_for_window`, `App::begin_display_ext_frame`, `App::finish_redraw`, `render_battle`
- `game/src/main/windowed/tick_hook.rs` 159 — what the window does after every stepped tick, shared by single player and a LAN peer: stations, effects, shot points, event sounds and ambience, medal lines, black box, rumble, match log, session stats, frame record; a LAN tick skips single player's score write and mutes a predicted own shot · `TickHook`, `TickState`.
- `game/src/main/windowed/lan.rs` 1505 — the window's LAN session (issue #168): `--lan-host` / `--lan-join` straight into a networked Instant Action round, the session's events (loads, HUD lines, plain refusal texts, the end banner), the host's round start and its rounds for playlist rows, the host benching a guest whose copy plays differently or who lacks the map (`GameNotice`, `HostCommand::Bench`), the round's `EndRound` and ready check (an abandoned round goes to the same results, `NetAction::RoundOver`), pause actions as host commands or guest requests (Respawn as the RESPAWN bit, the host's cheat target), Morse words, the net meter's figures and panel · `NetplaySession` (`open`, `host`, `join`, `host_row_setup`, `round_decided`), `NetLink`, `LanArgs`, `NetAction`, `draw_meter`, `draw_banner`, `run_lan`.
- `game/src/main/windowed/spawn_feedback.rs` 72 — original navigation cues for accepted spawn picks (the local slot's screens) and the developer snapshot notice above the menus.
- `game/src/main/windowed/loading.rs` 1056 — loading art, timed scan sounds, two-press skip, input release, the owned CPU worker (scene parse, then the round's CPU side) and the loading's heartbeat thread (every 10 s: phase, worker done, frames, last frame; `STALL`: the unpainted step `App::loading_unpainted` runs from `about_to_wait` when no redraw comes) · `Display`, `Cues`, `Playback`, `Worker`, `Heartbeat`, `Phase`, `prepare_round`.
- `game/src/main/windowed/load_notice.rs` 129 — a failed single-player load's on-screen line over the menu and the next loading ("Couldn't load <map>: <reason>", 20 s, the session log's path) · `LoadNotice`, `App::note_load_failure`.
- `game/src/main/windowed/round_prep.rs` 274 — the round's CPU side on the loading worker (LAN §10.5): setup, walk (or every peer's `build_round`), the sound library loaded beside it and decoded for the battle, foley, engines, ambience, feed, effects, weather; GPU and single-player installs stay on the event thread · `RoundJob`, `PreparedRound`, `Extras`; the tick-0 hash equality test.
- `game/src/main/windowed/loading/tests.rs` 731 — loading cadence, input, error recovery, headless captures, and team-screen timings.
- `game/src/main/windowed/idle.rs` 304 — keeps the display awake while a round is played unpaused (Wayland idle-inhibit, X11 screen-saver reset, Windows `SetThreadExecutionState`; macOS no-op) · `IdleInhibit`, `wants_idle_inhibit`
- `game/src/main/windowed/career.rs` 14 — finished/abandoned battle profile save and career summary logging, using the event feed's battle totals · `record_round`.
- `game/src/main/windowed/lobby.rs` 1502 — Multiplayer → LAN Host Game (`ui::lobby::HostSetup`) and Join Game (LAN browser on the limited and the primary interface's /24 broadcast, Join by address resolved off the frame loop, recent hosts), the lobby screen: the host's Instant Action screen limited to everyone's content with a roster panel and Kick, the guests' read-only mirror of `LobbyState`, the round's results ready check (every connected player or 60 s) and the playlist's next row; a loopback test of join, ready check and kick · `Lobby`, `MpPage`, `JoinScreen`, `App::redraw_lobby`, `App::net_to_lobby`, `App::net_round_finished`, `browse_targets`.
- `game/src/main/windowed/lobby/host_layout_tests.rs` 167 — CPU-only installed-font Host page geometry and dispatcher regression; requires owned baked menu fonts.
- `game/src/main/windowed/front.rs` 1494 — shell front screens, movie/music (takes in turn), menu clicks, the BF2 Instant Action screen (`App::step_instant`, shared with the LAN lobby), Instant Action, settings and binding capture, Game Options' Player name box, the Multiplayer pages' hooks (a text box holds the menu keys) · `FrontShell`, `App::redraw_shell`; `ui::shell_ps2` owns the screen flow.
- `game/src/main/windowed/front/credits.rs` 329 — campaign credits, perspective lettering, and the planet backdrop · `Crawl`.
- `game/src/main/windowed/front/campaign.rs` 224 — Rise of the Empire launch, cutscene/movie-audio, save-sync and `bf2_gal1` planet flow · `queue_campaign_launch`, `queue_credits`, `step_cutscene_movie`, `campaign_command`.
- `game/src/main/windowed/front/controls.rs` 193 — the Controls pages' binding capture · `Controls`, `Layout`, `Binding`, `Capture`, `PAD_BUTTONS`.
- `game/src/main/windowed/front/tests.rs` 326 — existing shell front regressions extracted from the facade; logical test paths and selectors unchanged.
- `game/src/main/windowed/front/campaign_saves.rs` 429 — the shell's Rise of the Empire save glue: save-date formatting, profile save sync, New Game, save-command dispatch and the save-name keyboard step · `sync_campaign_saves`, `start_campaign_new_game`, `campaign_save_command`, `step_save_name` (all `pub(super)`).
- `game/src/main/windowed/front/gal.rs` 318 — the 3D spinning-planet campaign battle backdrop (`bf2_gal1`): `GAL1.LVL` rotate/tilt and star-glow animation, camera from the placed `<planet>_camera` instance · `load`, `advance_and_build` (`pub(super)`).
- `game/src/campaign_runtime.rs` 1150 — campaign script state, objectives, world/map markers and live flag identities · `CampaignRuntime`, `CampaignMarker`
- `game/src/campaign_runtime/world_events.rs` 143 — Instant Action environment actions, fixed-tick delays, and shared world-animation state · `WorldEventRuntime`
- `game/src/campaign_runtime/dispatch.rs` 458 — sim-event and state-change dispatch, including character generation tracking and timers.
- `game/src/campaign_runtime/markers.rs` 80 — the runtime's world/map marker state and queries.
- `game/src/campaign_runtime/objectives.rs` 81 — the runtime's objective and popup state.
- `game/src/campaign_runtime/world_ops.rs` 767 — the `impl World` operations: property/health writes, object and region queries, shared by script bindings.
- `game/src/campaign_runtime/tests.rs` 370 — campaign startup and tutorial objective/repair-marker regressions
- `game/src/campaign_runtime/tests/fel_dea_tan.rs` 399 — Felucia, Dea and Tantive campaign script regressions.
- `game/src/campaign_runtime/tests/hoth.rs` 131 — Hoth campaign cutscene and script regressions.
- `game/src/campaign_runtime/tests/kam_uta_cor.rs` 851 — Kamino, Utapau and Coruscant campaign script regressions.
- `game/src/campaign_runtime/tests/myg_mus.rs` 357 — Mygeeto and Mustafar campaign script regressions.
- `game/src/campaign_runtime/tests/spa.rs` 1301 — Spa1/2/3/4 campaign script regressions.
- `game/src/campaign_runtime/tests/startup.rs` 247 — campaign startup and mission-catalog smoke regressions.
- `game/src/campaign_runtime/tests/tutorial_geo.rs` 576 — tutorial and Geonosis campaign script regressions.
- `game/src/campaign_bindings.rs` 475 — native campaign script bindings into simulation state · `Ctx`
- `game/src/campaign_bindings/characters.rs` 219 — character, hero and team binding arms of `Host for Ctx`.
- `game/src/campaign_bindings/general.rs` 95 — general-purpose binding arms of `Host for Ctx`.
- `game/src/campaign_bindings/objectives.rs` 80 — objective, popup and hint binding arms of `Host for Ctx`.
- `game/src/campaign_bindings/sim_ai.rs` 263 — AI goal, spawn and combat binding arms of `Host for Ctx`.
- `game/src/campaign_bindings/timers_regions.rs` 140 — timer, region and marker binding arms of `Host for Ctx`.
- `game/src/campaign_script.rs` 1159 — data-driven campaign script interpreter · `Interp`, `ScriptDef`
- `game/src/main/desync_spawns.rs` 369 — `game --desync-spawns FILE`: re-simulates a LAN desync report and probes each human spawn's wall push over the first ticks · `run`.
- `game/src/session_log.rs` 449 — the shell's and a LAN launch's stdout and stderr also written to `openbf_data/logs/openbf-<UTC>.log` (pipe tee per stream, Unix only; the newest 5 kept; a panic with its backtrace written straight in; `OPENBF_LOG=0` off) · `start`, `finish`, `path`, `prune`, `file_name`.
- `game/src/seated_bodies.rs` 147 — issue #182: posed head/torso bolt prims for riders shown in a seat, sampled from the same baked skeleton and clip the draw uses · `SeatedBodies`.
- `game/src/walk/spectate.rs` 622 — issue #182: while dead with no spawn, follow a living teammate (humans by slot, then bots by unit) with the death camera; presentation only, no new sim input · `next`, `previous`.
- `game/src/world_anim.rs` 496 — the runtime world-animation player the campaign scripts drive (`PlayAnimation`, `PauseAnimation`, `RewindAnimation`, `PlayAnimationFromTo`, `SetAnimationStartPoint`): per-world base matrices, keyed pos/rot and instance poses from `manifest::world_anim::FILE` · `WorldAnimPlayer`, `load`, `play`, `pause`, `rewind`, `play_from_to`, `set_start_point`, `step`, `instance_poses`, `animated_instances`.
- `game/src/main/windowed/front/profiles.rs` 583 — profile selection after Start and rebinding the shell to the selected save · `App::step_profiles`.
- `game/src/lib.rs` 83 — module roots
- `game/src/mods_runtime.rs` 747 — runtime content-mod discovery, automatic `bake mod-convert` caching, dependency/conflict checks, load-order VFS/locl overlay mounting, and multiplayer override digest · `mount_enabled_mods`, `active_mod_maps`, `override_digest`.
- `game/src/world_fingerprint.rs` 101 — baked world compatibility identity for a future multiplayer handshake.
- `game/src/assets.rs` 1839 — baked-map loading into a CPU scene, texture tiers, collision/hull body extraction, the vehicles' hit locations (OURS: BF1's weak spots) and mesh-reader re-exports · `load_scene`, `Scene`, `TextureTier`, `mode_layer_index`, `body_layers`, `hull_parts`, `hit_locations`, `BF1_WEAK_SPOTS`, `BF1_ADDED_WEAK_SPOTS`, `added_weak_parts`.
- `game/src/assets/tests.rs` 406 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `game/src/assets/visual_clips.rs` 168 — Loads optional meshless clip companions for rendering while preserving the simulation body.
- `game/src/assets/mesh.rs` 527 — static/skinned GLB mesh readers, material and contact-surface extras, and streaming fixtures · `load_glb`, `load_glb_joints`, `load_skinned_glb`, `CpuSkinnedMesh`, `SkinnedAsset`.
- `game/src/assets/presentation.rs` 249 — audited static draw companions, stock placement/rigid-format checks and native archive additions; keeps stock model consumers intact · `stock_path`, `load_model`, `prepare_pack`; shared registry: `game/src/assets/presentation_models.json`.
- `game/src/assets/render_ground.rs` 125 — validate an explicit corrected presentation grid and anchor foliage without changing the simulation heightfield · `Scene::render_heightfield`.
- `game/src/main/windowed/menu_actions.rs` 120 — settings autosave for pause-menu actions (the Network meter row included) · `persist_setting`.
- `game/src/main/windowed/mouse.rs` 307 — native menu PNG cursor, focus/screen capture policy and mouse glue for `App` · `sync_grab`, `release_mouse`, `mouse_window_event`.
- `game/src/main/windowed/display.rs` 405 — the display mode (issue #172): the profile's Windowed / Fullscreen / Exclusive applied at window open, from the Graphics row, F11 (everywhere) and Alt+Enter (outside live play: Left Alt is the flyer trick), and after a profile switch; Exclusive's video mode pick and borderless fallback; the read-back of a system change after a resize (macOS green button, a Wayland compositor's shortcut), with a pending request counted until it lands · `Display`, `is_toggle_key`, `fullscreen_for`, `best_video_mode`, `App::set_window_mode`, `App::apply_window_mode`.
- `game/src/kbm.rs` 973 — keyboard + mouse → `PadState`: the stock bindings table (on-foot defaults of 2026-11-14), the table from before them that vehicles keep and old profiles hold (`pc_default_v0`, `vehicle_default`), held keys and latched taps, context swaps that keep held keys (`swap_context`), mouse look in `LOOK_UNIT`s with the on-foot factor, merging with the controller, pointer lock (Locked, else Confined + hidden) and menu keys · `Kbm`, `Bindings`, `Trigger`, `Bind`, `menu_key`, `menu_bits`, `RAD_PER_COUNT`, `ON_FOOT_LOOK_SCALE`.
- `game/src/kbm/tests.rs` 906 — every pad bit bound, the stock fallbacks press the same action, held keys survive a vehicle swap, the on-foot look factor, controller pass-through, WASD, taps, sensitivity/invert, stick takeover and a 144 Hz frame-to-tick replay.
- `game/src/viewer.rs` 62 — viewer facade and stable re-exports; its module header owns the XFRM transform convention and routes to the parts below.
- `game/src/viewer/walker_aim.rs` 542 — Walker drawn aimer transforms.
- `game/src/viewer/look.rs` 948 — manifest-derived water, fog, cull/LOWR, far-fade, lighting and scoped sky-layer tuning · `water_look`, `speckle_look`, `water_shading`, `far_cull`, `lowres_range`, `apply_lighting`.
- `game/src/viewer/look/tests.rs` 689 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `game/src/viewer/scene.rs` 1192 — scene GPU upload and draw ranges for terrain, water, foliage, models/LOWD and sky; moving door/turret/station records, texture cache and untextured census · `upload_scene`, `SceneGpu`, `SpeckleAnim`, `sky_wrap_v`, `pose_doors`; posing lives in `turret_pose` / `stations`.
- `game/src/viewer/scene/world.rs` 849 — world scene upload and its draw/source census · `upload_scene`, re-exported at its existing path
- `game/src/viewer/scene/terrain.rs` 169 — terrain draw chunks, layer uploads and chunk bounds; the scene’s terrain upload helpers.
- `game/src/viewer/scene/tests.rs` 543 — scene draw-range regressions for water replacement and the ranges that follow it.
- `game/src/viewer/foliage.rs` 223 — terrain foliage model placement, tint and fade · `records`, `models`, `matrix`; module header and `analysis/re-foliage.md` §6.
- `game/src/viewer/grass.rs` 452 — grass sprite templates and patch placement · `template`, `patch_matrix`, `build`; module header and `analysis/re-foliage.md` §6–§7; per-view quads belong to `render::grass`.
- `game/src/viewer/leaf.rs` 538 — leaf sprite templates and attached/world/FOLG object placement · `template`, `objects`, `object_matrix`, `build`; module header and `analysis/re-leafpatch.md` §4–§5; per-view quads belong to `render::leaf`.
- `game/src/viewer/upload.rs` 350 — GPU mesh/texture uploads and procedural primitives · `upload_submeshes`, `upload_skinned`, `upload_texture_file`, `upload_texture_file_scrolling`.
- `game/src/viewer/pickups.rs` 588 — field pickup models and visibility · `PickupVisuals`, `item_drawn`; submitted through `VehicleVisuals::draws`; module header and `analysis/re-powerups.md` §4.
- `game/src/viewer/vehicles.rs` 1502 — vehicle model/texture lookup and draws, including CPU-skinned walkers and flyers through `walker_pose` · `VehicleVisuals`, `VehicleSides`, `find_model`, `find_texture`; `ClassVis` (`draws`), `upload_parts` and `pose_class` are shared with `droidekas.rs`.
- `game/src/viewer/stations.rs` 485 — service-droid scene node poses driven by simulation motion · `StationAnimState`, `StationNodes`, `pose`, `StationDraw`, `SceneGpu::pose_stations`; `analysis/re-powerup-station.md` §6/§14.
- `game/src/viewer/turret_fall.rs` 63 — a fallen building turret's view: its intact draws left out and its wreck / pad drawn while the sim has it down · `FallenDraw`, `SceneGpu::fallen`; card TBLD.
- `game/src/viewer/turret_pose.rs` 673 — turret/recoil and rider node poses, scene turret records and zoomed-gunner visibility · `pose`, `part_matrices`, `PoseSpec`, `TurretDraw`, `rigged_turrets`, `GunnerHang`, `nine_pose`, `SceneGpu::hidden_for`, `view_draws`, `pose_turrets`, `pose_turrets_at`; module header and `analysis/re-turret-draw.md` 2–4.
- `game/src/viewer/walker_pose.rs` 730 — walker skeletal posing, CPU skinning, posed rider-node queries and stabilized gunner camera mount frames · `WalkerRig`, `node_now`, `skin`; module header and `analysis/re-walker.md` §5, §6, §10.
- `game/src/viewer/droidekas.rs` 522 — the droideka's draw: CPU-skinned model posed by state (the roll clip driven by the spin, the lean about the ball centre) and the shield bubble's additive shell with its grow/shrink · `DroidekaVisuals`, `walker_state`, `model_matrix`, `roll_time`, `bubble_scale`, `bubble_tris`, `bubble_color`.
- `game/src/viewer/props.rs` 136 — the animated props' draw: CPU-skinned rig models posed by the sim prop's clip, time and blend · `PropVisuals` (drawn with the vehicles).
- `game/src/viewer/droidekas/tests.rs` 258 — Droideka visual state, bubble and palette controls.
- `game/src/viewer/camera.rs` 199 — golden/overview camera poses and XFRM placement · `GOLDEN_CAM`, `instance_matrix`, `overview_bounds`, `look_at`; transform convention in `game/src/viewer.rs`.
- `game/src/walk.rs` 1369 — player integration with `core::Sim` (the local player is slot `local_slot`; `step_bundle` steps a lockstep bundle; `netplay` holds the round's per-slot state), respawn tracking, per-tick class kill attribution and shared battle accounting into the profile, the LAN host's checkpoint copy and correction (`checkpoint`, `adopt_round`: every field decided), chase/seat cameras with eased stance framing, reticle and zoom projection · `WalkSim`, `flush_class_kills`, `record_battle`, `vehicle_camera`, `turret_scope_camera`, `ps2_reticle_y`; seat camera remains PROVISIONAL (VSEAT); module header and `analysis/re-zoom.md` §5.
- `game/src/walk/camera_math.rs` 237 — pure FOV and camera placement helpers shared by the walk views; `chase_fovs`, `clamp_fov_scale`, `ps2_fov_y`, `vehicle_camera`, `team_color`.
- `game/src/walk/campaign.rs` 61 — the campaign runtime's fixed-tick step from the walk view; hands `core::TICK_DT` to `advance_while`.
- `game/src/walk/test_support.rs` 55 — turret-test walk fixture extracted from the facade; `turret_test_walk` (test-only module).
- `game/src/walk/visual.rs` 373 — class and HUD presentation types for the walk view; `ClassVisual`, `TeamTemplate`, `Cries`, `DroidHud`, `faction_row`.
- `game/src/walk/camera.rs` 856 — the chase, eye, seat and turret cameras, view pull, field of view and see-through rules · `WalkSim::camera_track`, `seat_camera`, `settle_camera`, `camera_see_through`
- `game/src/walk/death_camera.rs` 474 — the death camera after a ground-map death: the body from 6.22 m, then from the body toward the killer from 1.5 s, replayed under the spawn map · `DeathCam`, `WalkSim::notice_death`, `step_death_cam`; `analysis/re-spawn-flow.md` §6.5-§6.6.
- `game/src/walk/flyer_camera.rs` 839 — the PS2 pilot's camera for flyers: frame without the drawn tilt, TrackCenter/TrackOffset, per-axis MoveTension lag, the snap past 250 m · `FlyerCam`; `analysis/re-space-assault.md` §10.
- `game/src/walker_shots.rs` 261 — Walker shot ordinals, authored barrel frames and tracer styles.
- `game/src/walk/walker_view.rs` 160 — Walker camera and seat view state.
- `game/src/walk/tests.rs` 1459 — walk integration, camera easing, zoom, aiming, spawning and backdrop regressions extracted from the walk implementation.
- `game/src/map_boundary.rs` 92 — which baked paths form each map's boundary, a table read off both discs' `bnd_` chunks · `shape_names`, `boundary`.
- `game/src/layout.rs` 598 — manifest command posts, spawn paths and navigation graph · `MapLayout`, `nav_graph`.
- `game/src/layout/nav.rs` 1462 — nav-graph construction from a baked manifest and the per-map routing fixes; `nav_graph`.
- `game/src/layout/tests.rs` 374 — command post, mission and navigation graph fixtures.
- `game/src/mission.rs` 1277 — mission RON loading and army/team selection, planning/barrier calls, sound/music/voice and camera-shot data · `MissionDef`, `MusicCalls`, `Pick`, `pick`; generated by `scripts/gen_missions.py`; module header describes field-consumption limits.
- `game/src/native_teams.rs` 234 — native conquest class setup, invisible native spawn posts and authored ally paths · `install`.
- `game/src/netplay.rs` 73 — LAN multiplayer, the game side (issue #168, `analysis/plan/LAN_MULTIPLAYER.md` §4, §5, §6, §9): layout and module rules; re-exports.
- `game/src/netplay/dto.rs` 329 — what the host sends to build a round: `RoundSetup` (map, mode, armies, seed, tier, round options, handicap, cheat policy, humans, playlist row, environment switches), `PlayerProfile` (medals, unlock counters, assist, award bonuses), JSON codec · `RoundSetup::instant_action`, `RoundOptions`, `EnvSwitches::check_local`, `AssistSettings`, `HumanSeat`.
- `game/src/netplay/content.rs` 100 — content manifest (map keys only, games, addon heroes; the load barrier compares the copies), the host's intersection, the build identity (commit + uncommitted-diff hash) and target · `ContentManifest::{scan, intersect}`, `build_id`, `target`.
- `game/build.rs` 108 — stamps the commit (12 digits of the full hash) and, for a dirty tree, a hash of the uncommitted changes under `engine/crates` into the build (the LAN build id), asked for in one fixed diff format.
- `game/build_rules.rs` 126 — the build id's pure rules, shared by `build.rs` and the game's tests: OS and editor litter is not a change, CRLF reads as LF · `is_junk`, `lf`, `diff_hash`.
- `game/src/netplay/command.rs` 132 — in-round `GameCommand`s (per-slot cheats, cheat policy, team size, reinforcements, career awards) and guest `GameRequest`s checked against the policy · `validate_request`, `cheat_bits`, `cheats_from_bits`, `cheat_index`.
- `game/src/netplay/apply.rs` 253 — the deterministic game-layer writes of a lockstep tick: round humans installed, session commands, every human slot's class gate and medal points, joiners' points from their join; `step` hands the scored feed to the caller's hook · `install_humans`, `apply`, `apply_game`, `gate`, `score`, `step`, `RoundState`, `Applied`.
- `game/src/netplay/link.rs` 202 — what a peer needs of a session over a bare core or a `NetSession`: pacing, slack, the host's consumption reports · `Link`, `LinkEvent`.
- `game/src/netplay/peer.rs` 1924 — the per-frame lockstep driver for the windowed loop and the soaks: events to notices (a guest's `Ready`), the host's start/join/request policy, a guest's static digest checked also when it comes before the host's own build, input pacing (slack-driven), playback and catch-up, pending inputs numbered and dropped by the host's consumption reports, hash reports, leaving a round for the lobby, the host's self-check on a mismatch (checkpoint candidates promoted on `HashesAgreed`, a checkpoint's agreeing verdict confirmed from the setup, both sides' rows taken at the mismatch, the deadline scaled with the replay, a check without a verdict falling back to telling the guests, a second correction ending the round), stats · `Peer`, `Notice`, `FrameReport`, `Mode`, `PeerStats`, `PeerNotice`, `Guest`, `HASH_EVERY`, `CHECKPOINT_EVERY`, `Peer::poll_self_check`, `Peer::abandon_round`.
- `game/src/netplay/predict.rs` 711 — local prediction (LAN §6): a cloned confirmed sim stepped with `step_predicted` over the pending inputs, the local pose and vehicle swapped in and out for drawing, 0.25 s error easing, own-shot feedback numbered and de-duplicated, the 8-tick / 6 ms budget guard · `Predictor`, `PredictMode`, `PredictStats`, `LocalPose`, `Ease`, `ShotLedger`, `PredictedShot`, `MAX_DEPTH`, `FRAME_BUDGET_MS`, `EASE_SECS`.
- `game/src/netplay/predict_tests.rs` 297 — the swap leaves `Sim::hash` unchanged and the prediction equals the confirmed steps; a correction eases out over 0.25 s; own shots feed back once and mute the confirmed shot; the swapped aim folds the inputs not predicted.
- `game/src/netplay/view.rs` 169 — a windowed peer's per-frame step and drawn view: the host's self-check verdict first (a correction resets the prediction before the frame's steps), `Peer::frame` with the hook told of muted shots, the blend fraction (playback or the host's time since its step), the prediction update, the folded look and the predicted pose in and out · `LocalView`.
- `game/src/netplay/lobby.rs` 488 — the lobby's data (LAN §4.1-§4.3, §4.8): the host's setup screen as guests draw it (`LobbyState`, maps and playlist by key), the discovery blob, the host's notices to one guest, the content restriction of the host's map list and the addon heroes, refusal and digest-mismatch texts, recent hosts, the player name · `LobbyState`, `LobbyPhase`, `LobbyPlayer`, `HostInfo`, `GameNotice`, `restrict`, `reject_text`, `digest_mismatch_text`, `remember_host`, `player_name`.
- `game/src/netplay/lobby/tests.rs` 250 — lobby state round trip and key-based playlist mapping into a differently ordered guest catalog, the intersection's removals and the addon switch, refusal texts, recent hosts and names, the digest group text.
- `game/src/netplay/meter.rs` 167 — the net meter's figures (ping, input delay, queue and slack, jitter buffer, loss, bytes/s, hash check, prediction, the host's guests) and its lines; the black box records them · `NetMeter`, `MeterPeer`.
- `game/src/netplay/desync.rs` 518 — LAN desync reports: per-tick hash rows ring, the round's bundle log (and its sealed tail from a tick, decoded by the self-check's worker), report files, the analyzer's row comparison and re-simulation · `DesyncReport`, `HashRing`, `BundleLog`, `LogSince`, `resimulate`.
- `game/src/netplay/reach.rs` 322 — Host LAN/VPN endpoint readouts from existing routes (unidentified tunnels stay unavailable) and Join Test Connection · `local_ipv4s`, `host_addresses`, `ConnectionTest`.
- `game/src/netplay/reach/host_draw_tests.rs` 88 — owned-font headless GPU Host captures and safe-inset pixel bounds; requires owned menu fonts and output folder.
- `game/src/netplay/smooth_tests.rs` 824 — the drawn LAN view's steadiness against single player (mouse, stick, running; 60/144 Hz; busy frame times) · regression tests.
- `game/src/netplay/selfcheck.rs` 363 — the host's self-check on a hash mismatch: its round replayed from its latest agreed checkpoint (a copy of its own game) or, without one, rebuilt from the setup, through the bundle log (worker thread or inline; the build and the log's decoding on the worker), the verdict (its own game parted or the guest's) and the replay that takes the live game's place; a dropped check's builder stops between load stages · `Rebuild`, `Stop`, `Checkpoint`, `Start`, `Check`, `Differ`, `Verdict`, `Replayed`.
- `game/src/netplay/virtual_net.rs` 692 — several peers in one process on `LinkSim` in virtual time, per-tick hash checker, marker-based input latency, scripted pads, opt-in prediction per node (cost, depth, corrections) · `VirtualNet`, `Node`, `HashChecker`, `scripted_pad`, `Builder`.
- `game/src/netplay/tests.rs` 1003 — DTO round trips, content intersection by key and a scan that ignores manifest bytes (CRLF, PC extras), request checks, per-slot cheat commands, two fixture peers with a mid-round join and a leave in lockstep, the host's `LocalView` frames drawing without touching the sim hash.
- `game/src/normalize.rs` 548 — BF1's shared soldier numbers, item values and class-specific gameplay keys · `apply`, `covers`, `covers_map`, `HEALTH`, `PERSON_DAMAGE`, `KEYS`.
- `game/src/normalize/tests.rs` 554 — the soldier and vehicle rewrite rules on in-memory definitions.
- `game/src/normalize/vehicles.rs` 452 — ground hull and gun twins, BF1-only ratios, ordnance and shared-class variants · `HEALTH`, `TWINS`, `LIGHT_ARMS`, `ground_gun`.
- `game/src/round_end.rs` 517 — the end of a round (issue #33): the camera shot, the victory / defeat banner's time, then BF2's stats pages (issue #50) fed this frame's presses, Square's Done and the idle quit · `RoundEnd`, `Phase`, `RoundEnd::wants_stats`; `analysis/re-round-end.md` §2-§3.
- `game/src/rumble.rs` 217 — local player damage and aircraft impact feedback for the controller motors.
- `game/src/round_stats.rs` 734 — every soldier's round for the stats pages (points, kills, posts, sprees, team kills, vehicles, class / weapon time, who killed whom) read from the sim's events by the feed, and the pages built from it (awards, Personal Stats lines, the profile's Career Stats, the medals' table) · `RoundStats`, `UnitRound`, `Names`, `screens`, `MEDALS`, `medal_level`; module header and statsref README.
- `game/src/roster.rs` 1667 — class data into faction/unit/weapon rosters, soldier constants with the jet data (`soldier_constants`, BF1 borrowing BF2 jet keys), held-slot registration, BF2 SBD gameplay with native map audio on both map sets and weapon visual specifications · `FactionRoster`, `held_slots`, `ClassRoster::register`.
- `game/src/roster/weapon_db.rs` 601 — weapons read from the class db: HUD key, charge stages, ordnance, thrown and sticky weapons, donors · `weapon_from_db`, `thrown_weapon_from_db`, `weapon_hud`
- `game/src/roster/awards.rs` 349 — BF2's award weapons on BF1 classes (ours): the BF1 weapon to BF2 award table, the award built from BF2's class data and dressed as the BF1 weapon it stands for, BF2's clips, the medal a BF1 weapon earns and its lock, and our own Heavy Blast Cannon for BF1's Blast Cannon with its name and line · `BF1_AWARDS`, `bf1_award`, `add`, `sound_as`, `heavy_blast_cannon`, `own_texts`; `analysis/award-weapons.md`.
- `game/src/roster/looks.rs` 187 — muzzle flash, laser, impact and explosion looks read from the class db · `flash_look`, `laser_look`, `impact_look`, `explosion_look`, `explosion_class`
- `game/src/roster/items.rs` 289 — pickups, stations, drop tables and item pools read from the class db · `item_class_from_db`, `station_class_from_db`, `add_stations`, `item_pool`
- `game/src/roster/tests.rs` 345 — the roster's tests.
- `game/src/droideka.rs` 237 — the droideka class from its ODF (play-db gameplay keys, native shield sounds, camera sections, ExplosionName) and its baked record (clip frames and root travel, ordnance prims, gun hardpoints) for both teams of a battle, and the shield hum's loops · `droideka_class`, `camera_sections`, `install`, `bakes`, `apply`, `as_walker`, `model_point`, `shield_gain`, `shield_loops`.
- `game/src/droideka/tests.rs` 219 — Baked droideka class and rig loading checks.
- `game/src/space_assault.rs` 385 — mission capital ship names into stations, shield groups, linked sets and turret instances · `install`; `analysis/re-space-assault.md`.
- `game/src/stations.rs` 255 — service-droid model spheres, rotating collision setup, wreck collision and render models from map/common bakes · `install_collision`, `wreck_models`.
- `game/src/turret_fall.rs` 127 — a building turret class's fallen look (DestroyedGeometryName, the unbuilt pad, hidden; the common gun turret's pad deviation), its collision parts and the fallen models per placed instance · `fall_look`, `collision_parts`, `fallen_models`; card TBLD.
- `game/src/shell_ia.rs` 127 — the Instant Action screen's content from the bake: both games' names, baked maps, mission pairs; the profile tier ↔ Session Options' AI level · `instant_action`, `ia_level`, `port_difficulty`.
- `game/src/shell_movie.rs` 428 — shell movie frame-pack playback and background JPEG decoding · `ShellMovie`, `load_index`, `shell_dir`, `decode`; module header and `analysis/re-bf2-shell.md` §4.
- `game/src/classdb.rs` 701 — entity-class RON loading, BASE inheritance, case-insensitive resolution and ordered weapon-slot inheritance and an optional canonical SBD weapon database; BF1 class files and a BF1 map's own class file take the shared health and damage numbers as they load · `ClassDb`, `ClassDb::disc`, `resolve`, `weapon_slots`, `WeaponSlot`.
- `game/src/class_picker.rs` 282 — the dev class picker's classes per side · `ClassPicker`, `Choice`
- `game/src/class_picker/playable.rs` 116 — the class names the picker offers, per game · `BF1`, `BF2`
- `game/src/class_picker/tests.rs` 222 — the picker's lists and availability.
- `game/src/vehicle_class/walker.rs` 907 — walker class parsing, section/default conversions and BF1-body adaptation · `WalkerClass`, `WALKER_BASES`, `turret_claims`, `bf1_body`; census tests here; module header and `analysis/re-walker.md` §11, §13.9.
- `game/src/vehicle_class.rs` 1662 — vehicle/building-turret class properties, seat/gun/rider rules, hull-body selection and flyer rest height · `HoverClass`, `seats`, `SeatSpec`, `GunnerDraw`, `PilotPose`, `health_type`, `ai_size`, `neutral_when_empty`, `damage_effects`, `explosion_name`, `HoverClass::hull`, `hull_names`, `TURRET_BASES`, `is_turret`, `FLYER_BASES`, `landed_height`; module header, `analysis/re-hover.md` §13.2 and `analysis/re-vehicle-rest.md` §2.
- `game/src/vehicle_class/aim.rs` 113 — Authored vehicle aimer metadata and limits.
- `game/src/vehicle_class/tests.rs` 436 — vehicle class parsing, seat, hull and damage effect checks.
- `game/src/vehicle_pads.rs` 1758 — manifest vehicle pads/building turrets into sim vehicle, gun, hull and seat setup; extra mission side-file routing · `build`, `add_turrets`, `install`, `mission_side_files`, `seat_setup`, `seat_gun`, `hardpoints`, `hull_parts`, `hover_hull`, `walker_bakes`, `building_sphere`, `PadBuild`, `TurretDef`, `class_key_team`; module header and `analysis/re-vehicles.md` §7–§8.
- `game/src/vehicle_pads/tests.rs` 279 — pad, turret, seat and class routing referees.
- `game/src/vehicle_pads/flight.rs` 85 — authored BF2 path Properties into route setup, including retail type_EntityPath names, PS2 numeric readers, class limits and enabling-object bindings · `flight_paths`.

- `game/src/control_layout.rs` 628 — independent infantry, vehicle and starfighter action layouts, legacy defaults (`fallback`: the stock table gives vehicles and starfighters their own), the table and look factor each context plays (`context_bindings`, `look_scale`) and active control labels · `Layouts`, `current`, `fallback`, `context_bindings`, `look_scale`, `keyboard_defaults`, `hero_choices`.
- `game/src/conquest_defaults.rs` 207 — map/era combatants and calibrated ticket defaults; percentage resolution and pause population changes.
- `game/src/collision_layers.rs` 564 — which bodies are in a collision layer · `layer_bodies`
- `game/src/collision_fixes.rs` 390 — faces added to a shipped collision mesh's hole, joined from the player's own vertices (Theed's `nab2_bldg_i_20` wall-side stair slots, #182), and SOLDIER-layer solids added to close leak spots, per map in world space or per geometry in model space (boxes, triangle patches, convex hulls; Rhen Var's bridge piers and obelisk) · `ADDED_FACES`, `added_indices`, `fixed_indices`, `ADDED_SOLIDS`, `ADDED_MODEL_SOLIDS`, `AddedShape`, `shape_body`; referees `game/tests/suite/theed_stairs.rs`, `game/tests/suite/leak_fixes.rs`.
- `game/src/capture_feed.rs` 398 — command-post capture icon selection and meter presentation, including optional own-post/direction rules · `icon`, `for_unit`, `meter_sign`, `PostState`, `Rules`; module header and `analysis/re-capture-display.md` §3.1.
- `game/src/cheats.rs` 234 — the session's cheats (card CHEAT2): flags copied into each battle, the pause menu's Morse words (PS2 `sos` `ammo` `hud` `slow` `80s` `at` `alias`, ours `clip` `run` `all` `cheat`; `word` hands a LAN round the word unapplied), all off back at the main menu (`[ours]`) · `Session`; `analysis/re-cheat-codes.md` Port.
- `game/src/camera_collide.rs` 904 — chase-camera pull-in, prop fading and visible baked contact surfaces (PROVISIONAL) · `CameraBlockers`
- `game/src/camera_collide/tests.rs` 626 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `game/src/camera_shake.rs` 185 — explosion camera shake queue and per-frame rotational jolt from blast falloff (`MAX_SHAKES`).
- `game/src/alloc_count.rs` 64 — heap allocation counter behind the `alloc-count` feature, for bench builds · `so_far`.
- `game/src/ambience.rs` 359 — fixed world sound-emitter discovery and distances · `Ambience`, `Emitter`, `Kind`, `emitters`, `with_distances`; module header and `analysis/re-ambience-music.md` 1–2; referee `game/tests/suite/ambience_ps2.rs`, RAM data `game/tests/data/ambience_ps2.txt`.
- `game/src/animated_props.rs` 207 — animated props from `animated_props.ron` into the sim: placed and carried props, world catch tracks and bone-ridden prim frames · `build`, `setup`, `body_frames`; tat3 data test.
- `game/src/animator.rs` 1168 — visual soldier clip selection/layering and blending · `Animator`, `AnimInput`, `ClassAnim`, `RollClock`, `body`, `travel`, `find_clip`; module header and `analysis/re-soldier-anim-layers.md` §3, §7 / `analysis/re-roll-picture.md` §7.
- `game/src/animator/rig.rs` 643 — the animation rig: clip sets, body and action slots, blend times, and the clip player · `Rig`, `Player`, `Ctx`
- `game/src/animator/hit.rs` 191 — cosmetic directional hit pose, event consumption, clock and bone masks · `Direction`, `Animator::note_hit`.
- `game/src/animator/aim.rs` 518 — soldier alert state and head/torso aim posing · `Aim`, `AimStep`, `AimKind`, `global`; module header and `analysis/re-soldier-anim-layers.md` §3.4, §7.
- `game/src/animator/census.rs` 332 — headless animator diagnostics for clip layers, alert/aim and roll-root travel · `Census`; `ANIM_CENSUS` on `round_to_outcome`; module header describes the referee measurements.
- `game/src/animator/tests.rs` 1645 — the animator on a synthetic rig whose clips say which one a bone was sampled from
- `game/src/animator/tests/hit.rs` 319 — hit direction probabilities, fade, stance masks, action continuity and unchanged sim hash.
- `game/src/animator/tests/death.rs` 60 — directional death clip selection and missing-clip fallback.
- `game/src/animator/jump.rs` 111 — BF1's timed jump poses, landing selection and interruption, and fade back to locomotion · `Jump`; `analysis/re-soldier-anim-layers.md` §10.
- `game/src/animator/turn.rs` 136 — root twist, roll travel and stationary foot turns, with bounded waist rotation for mouse aiming; `analysis/re-soldier-anim-layers.md` §11.
- `game/src/animator/tests/legs.rs` 123 — firing and rapid mouse-turn regressions, including controller behavior and animation clocks.
- `game/src/animator/tests/jet.rs` 112 — Card JETP2: the jet stances play `jetpack_hover` on the baked jet classes of both games, a shot plays over it, and the soldier lands back
- `game/src/skin.rs` 445 — skeleton, pose and looping frame sampling → joint palette · `Skeleton`, `Pose`, `Clip`
- `game/src/soldier_vis.rs` 873 — shared soldier/weapon asset types, draw plans, rider/seat helpers and muzzle geometry; preserves the `soldier_vis` API · `SoldierVisuals`, `DrawPlan`, `WeaponAsset`, `FlashModel`, `weapon_in_hand`, `seat_now`, `rider_now`, `fire_point`.
- `game/src/soldier_vis/runtime.rs` 1454 — `SoldierVisuals` asset loading, animation updates, spawn-screen stills and body/weapon/flash draw submission · `for_walk`, `load`, `load_cpu`, `update_with`, `still_draws`, `step_hover_nines`, `predicted_shot` / `mute_shot` (a LAN peer's own shot fed back once).
- `game/src/soldier_vis/runtime/animation.rs` 311 — advance soldier animation from the current sim · `SoldierVisuals::update`, `update_with` and foot-step animation
- `game/src/soldier_vis/water.rs` 31 — posed left/right foot positions in model and world space for water contact: `WaterFeet`, `SoldierVisuals::water_feet`.
- `game/src/soldier_vis/first_person.rs` 481 — the player's first-person arms and weapon: loading per class, the clip choice and playback each frame, the draw and the muzzle on the 1st-person gun · `FirstPersonVisuals`, `first_person_draws`; `analysis/re-first-person-arms.md` §5-§6.
- `game/src/soldier_vis/tracked.rs` 511 — first-person tracked controller forearms, hands, held weapons, saber mounts, muzzle points, and held grenade visuals driven by spatial hand transforms · `tracked_draws`, `tracked_saber_draws`, `tracked_grenade_draws`, `tracked_guns`, `tracked_fire_point`
- `game/src/soldier_vis/lod.rs` 584 — per-camera PS2 soldier budgets/density, ten-body far queue, reusable selection scratch and low-companion validation; presentation only.
- `game/src/soldier_vis/grenade.rs` 168 — grenade strength variants, a class picked from the other disc fitted to the map's throw (`fit_throw_to_map`), and pack drop-action selection, including instant-release dispensers.
- `game/src/soldier_vis/grenade/tests.rs` 742 — real grenade and eight-faction pack drop-animation regressions, standing and moving, and the throw each map fields, the pause menu's picked class included.
- `game/src/soldier_vis/tests.rs` 1332 — soldier and weapon poses, movement, stance transitions and animation regressions; retains `soldier_vis::tests` paths.
- `game/src/soldier_vis/tests/seat_clock.rs` 66 — `SeatClock` and `turn_number` interpolation regressions for seated rider lean.
- `game/src/squad_vis.rs` 237 — the squad-order marker, a dev-mode overlay (off in normal play) · `squad_draws`, `markers_on`
- `game/src/event_feed.rs` 1710 — per-viewer HUD event/statistic messages (and every unit's positive points per tick for lockstep peers, `positive_points`), battle-long shot/hit/capture totals, every soldier's round (`round_stats`), localized names and spawn texts, the AI's PS2 names per team (`bot_names`), field/driver squad-order state, reticle target readout and hit-direction edges, the LAN host's checkpoint copy and correction of the scoring state (`checkpoint`, `adopt`) · `EventFeed`, `battle_stats`, `round`, `unit_name`, `Texts`, `points`, `order_arm`, `ambush_edge`, `POST_LINES`; module header and `analysis/re-event-messages.md`; post lines are the port's rule.
- `game/src/event_feed/tests.rs` 1354 — the event feed's tests.
- `game/src/bot_names.rs` 162 — BF2's AI names: the side's text-table lists and the PS2's per-team LCG (B2 `FUN_0036d880` / `FUN_0036f5f8`), seeded by the side · `BotNames`, `side_number`; module header.
- `game/src/event_sounds.rs` 1390 — once-per-tick event sounds, weapon-derived diagnostic names (contact property/position from Impact), unit cries and station ambience asks; headless `SOUND_LOG=<csv>` records starts and world emitters · `each`, `cries`, `hurts`, `station_asks`, `fire_sound_starts`, `listener`, `weapon_asks_of` (a LAN peer's predicted shots), `SoundLog`, `sound_names`; module/API docs and `analysis/re-weapon-sounds.md` §7.7 own trigger/cry rules; EVTK regression here covers sounds/effects/remnants at multiple frame rates.
- `game/src/event_sounds/tests.rs` 636 — device-free actual-sim impact audio caller regressions: fired weapon and exact contact position, seat gun, rocket splash, grenade contact/fuse/blast, terrain/world/hull, coincident and silent-contact controls (HITSND); caller reads preserve sim hash/events.
- `game/src/first_person.rs` 349 — first-person arm rows, clip choice, playback and placement from an eye pose · `Chooser`, `Playback`, `bf1_row`, `bf2_row`, `clip_name`, `run_rate`, `model_matrix`, `frame_scale`, `FpWeapon`; `analysis/re-first-person-arms.md` §2-§5, §8.
- `game/src/first_person/tests.rs` 335 — rows, clip choice (idle/run/shoot/reload/change/jump/fall/roll/prone/spawn), run rate, blend, placement and PS2 framing regressions.
- `game/src/viewpoint.rs` 190 — viewpoint preference and toggle state machine · `Viewpoint`, `ViewToggle`; `analysis/re-first-person.md` §3.
- `game/src/foley/droideka.rs` 242 — three native leg-bone contact sounds, cached animation-height curves and per-unit contact history; BF2 0.48 m downward crossing, no skeleton work in the tick.
- `game/src/foley.rs` 758 — soldier footsteps/stance sounds, surface selection and shared battle sound-sublevel ordering · `Foley`, `Table`, `Surface`, `clip_bf1`, `clip_bf2`, `View`, `Who`, `WHO`, `sublevels`, `battle_levels`, `foreign_armies`; prop-floor surface lookup remains PROVISIONAL-missing; module header and `analysis/re-foley.md`.
- `game/src/engine_sound.rs` 752 — presentation-only vehicle engine-loop graph evaluation and per-vehicle tick state · `graph`, `factors`, `Instance`, `EngineSounds`, `EngineClass`, `Voice`; module header and `analysis/re-vehicle-sounds.md`.
- `game/src/repair_feedback.rs` 40 — active cutter presentation and sound-loop requests shared by audio and effects; respects the active weapon channel and available energy.
- `game/src/repair_feedback/tests.rs` 352 — both discs' cutter channels, authored firing clips, muzzle particles, sound requests and feedback termination.
- `game/src/engine_sound/tests.rs` 881 — vehicle engine-loop regressions using inline AAT/AT-ST records and data-gated PS2 live-multiplier replay against the NAB1 bake.
- `game/src/engine_sound/walker.rs` 161 — animated foot collision undersides and per-foot PS2 stomp detection; presentation-only step voices, idle and generation cleanup · `Class`, `Steps`.
- `game/src/dev.rs` 40 — dev mode, default-on while the game is unfinished, including packed builds (`OPENBF_DEV=0` disables it) · `on`
- `game/src/unlocks.rs` 419 — the eight unlockable classes (BF2's officer + special per side, BF1's four specials mapped to them; ours, cards UNLK1-UNLK3): one career counter each from `Career::class_kills`, BF1's lock at the BF2 cost, the cost earned down by career kills (25 half, 100 none), the slot's costs into the sim (all 0 under the `all` cheat, CHEAT2), the Career Stats rows · `UNLOCKABLES`, `Unlockable`, `of_class`, `bf1_cost`, `effective_cost`, `class_cost`, `set_player_gate`, `apply_costs`, `apply_slot_costs` (any slot, issue #168), `class_cost_by`, `rows`; module header.
- `game/src/unit_probe.rs` 538 — shared read-only unit diagnostic row for sweep `UNIT_SAMPLES` and black-box snapshots · `Probe`, `locus_of`, `Doing`, `LEGEND`; field/API docs own steering-stop, hold/boarding, obstacle-commitment and droid-target semantics.
- `game/src/blackbox.rs` 2720 — dev-mode playtest history and rotating snapshots on F9, quit, panic and stuck alarm; read-only on the sim and excluded from its hash · `BlackBox`, `Snapshot`, `Meta`, `on`, `write_rotating`, `read`, `SoundRow`, `sound_digest`, `NetRow` (a LAN round's net meter every 0.5 s, schema 17). `blackbox::SCHEMA` owns schema age and supported older reads; module header owns history/build diagnostics; operation in `analysis/dev-tools.md`.
- `game/src/blackbox/rotating.rs` 173 — serialized snapshot file rotation shared by the hotkey writer and panic hook, with same-thread recursion protection and filesystem regression tests · `write`, `PREVIOUS`.
- `game/src/blackbox/session.rs` 323 — Card DPRX: the black box's MATCH-LONG tally of one subject - the human, or in a headless round the sweep's human proxy (`core::ai::proxy`). The rings
- `game/src/fx.rs` 1468 — particle-effect lookup with disc-specific rules for imported SBD trails, lifecycle and draw submission, event-driven impact/explosion hooks, gain effects that follow their unit (one live per unit and kind) and PROVISIONAL fallback quads · `Fx`, `Library`, `LiveEffect`; module header and `analysis/re-fx.md` §5–§7; muzzle flashes come from `soldier_vis`.
- `game/src/fx/space_dust.rs` 284 — PS2 `SpaceDust` flight streaks: the baked scope, 80-sample bank, speed-scaled spawn rate, backward drift, depth fade and additive capped ribbons · `SpaceDust`, `Fx::advance_space_dust`; `analysis/re-space-assault.md` § SpaceDust and takeoff plume implementation.
- `game/src/fx/flyer_spray.rs` 380 — flyer exhaust attachments and ground plumes at takeoff, BF2 landing approach and BF1 touchdown · `Fx::follow_flyer_exhaust`, `Fx::flyer_spray`.
- `game/src/fx/hover_water.rs` 125 — hover `WaterEffect` wake tracking over water surfaces · `Fx::follow_hover_water`.
- `game/src/fx/sky.rs` 128 — dome-attached decorative effects, authored hardpoints and rotation.
- `game/src/fx/storm.rs` 139 — BF2 Kamino lightning groups, skybolt placement and temporary dome, fog and sun lighting, including the ocean. See `analysis/re-weather.md` §§7–8 and `analysis/re-kamino.md` §2.
- `game/src/fx/water_contact.rs` 385 — soldier water-contact clocks, class-authored entry/fall splashes and posed-foot wakes, using the existing ripple and floating-effect pools; issue #115, `analysis/re-water.md` section 9.6.
- `game/src/fx/underwater.rs` 107 — PC BF2's underwater tint per frame: the map's `UnderwaterColor`, the drawn surface's level and the wet near-plane corner gate · `Underwater`, `Fx::tint_underwater`; `analysis/re-water.md` section 9.8.
- `game/src/fx/ingest.rs` 393 — a tick's sim events into live effects · `Fx::ingest_sim`
- `game/src/fx/abilities.rs` 95 — officer activation effects and timed recipient auras · `follow_buffs`.
- `game/src/fx/repair.rs` 72 — repair-pulse muzzle effects, owner following and initial-burst placement at the drawn weapon tip.
- `game/src/fx/children.rs` 129 — EMITTER particles replay their child templates along native path nodes (0.3 s samples, 0.1 s merge, secant velocities), with the parent's colour replacing the child's and native child offsets · `path`, `frame_at`, `draw`; `analysis/re-fx.md` §13; referees `game/src/fx/tests/resupply.rs` (live PCSX2 node captures) and `game/tests/suite/resupply_feedback.rs`.
- `game/src/fx/emitter.rs` 1005 — particle emitter spawning, burst/lifetime state and Transformer evaluation · `Instance`, `Particle`, `Frame`, `Lcg`; module header and `analysis/re-fx.md` §5.
- `game/src/fx/tests/resupply.rs` 195 — resupply gain effects: both games' red/blue child emitters drawn from the bake, BF1 child bursts spaced along the parent path, path-node replay against live BF1 captures, and the gain that follows its unit once per kind.
- `game/src/fx/draw.rs` 472 — effect particle draw shapes, view fades and density thinning · `view_terms`, `emitter_draws`; module header and `analysis/re-fx.md` §6.
- `game/src/bolt_vis.rs` 924 — laser bolt ribbons, fire-point placement, fired-class impact and air-expiry remnants, surface/event correlation, fades and BF2 light output · `BoltVis`, `bolt_draw`; module header and `analysis/re-bolt.md` §3–§4, §5.2.
- `game/src/bolt_vis/tests.rs` 1075 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `game/src/bolt_light.rs` 227 — BF2 terrain omni-light gathering and patch selection · `gather`, `OmniLight`; module header and `analysis/re-bolt.md` §5.3.
- `game/src/point_light.rs` 364 — local-light source preparation, colour packing, model bounds and frame submission · `still_lights`, `submit`, `command_post`, `model_sphere`, `Relation`; module header and `analysis/re-point-lights.md`; gather/shading belongs to `render::point_light`.
- `game/src/holo.rs` 1198 — command-post hologram state, beam/icon/axial-flare draws and authored scan-line scroll in viewer relation colours · `Holos`, `Holo`, `HoloArt`, `holo_draws`, `still_draws`, `switched_on`; module header and `analysis/re-point-lights.md` §3, §10, §15–16.
- `game/src/water_anim.rs` 1204 — moving water: FFT ocean, foam and flat-water bob · `Ocean`, `Foam`, `WaterMotion`, `cells_in_range`, `cell_draws`; unwrapped f64 water time and CPU cell routing; module header owns whole-cell far-pass limits and `analysis/re-water.md` references.
- `game/src/weather.rs` 931 — precipitation, wind, rain-shadow cell selection and splash draws · `Weather`, `Precip`, `Wind`, `Shadow`, `View`, `cell_walk`; module header and `analysis/re-weather.md`.
- `game/src/sounds.rs` 1639 — runtime sound banks/stream lookup (the shell's with the CORE clicks: `load_shell`), map-specific SBD fire/equip/reload fallbacks, shared state, attenuation/bus/pan laws, engine/ambient loop voices, mixer handoff and instrumentation · `SoundLib`, `Refused`, `attenuation`, `Handed`, `AmbientHeard`, `AmbientTake`, `MusicTrack`, `load_for`, `for_battle`, `music`, `loop_voices`, `ambient_voices`, `ambient_heard`, `ambient_take`; playback methods live in the private child; black-box starts via `handed`; rules in module/API docs and `analysis/re-sound-distance.md` / `analysis/re-unit-chatter.md`; sublevel referees `game/tests/suite/sound_sublevels.rs`.
- `game/src/sounds/bf1_heroes.rs` 272 — selected BF2 hero sound dependencies, native-priority foley rows and cross-game stream/music resolution for BF1 Conquest.
- `game/src/sounds/mixing.rs` 105 — distance attenuation, per-ear levels, mixer conversion and authored bus gains · `attenuation`, `side`, `ears_3d`, `mixer_pair`, `bus_table`
- `game/src/sounds/walker.rs` 55 — Walker weapon and movement sound routing.
- `game/src/sounds/overheat.rs` 144 — weapons' overheat loops (`OverheatSound`) at their owners · `Voice`, `voices`, `play_overheat_loops`.
- `game/src/sounds/turret.rs` 307 — mounted turret aim whir, activate/deactivate and ambient loop voices · `SeatKey`, `Axis`, `Whir`.
- `game/src/sounds/playback.rs` 839 — private SoundLib prepared voices, shared loop playback for engine and repair sources, one-shots, cries, station playback and layer scheduling · `play_loop_voice`, `play_loop_set`, `play_repair_loops`, `play_shield_loops`, `voice_take`, `play_voice`, `ask_line`, `play`, `play_2d`, `cry`, `cries`, `play_cries`, `station_ambient`, `play_station_ambient`, `start`, `tick`.
- `game/src/sounds/tests.rs` 1448 — sound lookup/mixing/gate regressions, generated VOICEP banks and device-free playback preparation; explicit-output public callers and input-driven bank census are opt-in tests.
- `game/src/spawn_page.rs` 540 — spawn-screen text/class-panel content for the player's slot, the equipment list by the player's medals (an award in place of what it replaces, named by its own class) · `page`; module header, `analysis/re-spawn-flow.md` §2–§4, `analysis/award-weapons.md` §10.
- `game/src/spawn_preview.rs` 938 — spawn-screen side soldier and class line-up placement/animation · `shown`, `stands`, `place`, `place_at`, `lineup_at`, `ring_place`, `ring_at`, `Preview`; module header and `analysis/re-spawn-flow.md` §2, §4.1 own fitted perspective, tint, scale and ring constants.
- `game/src/spawn_backdrop.rs` 244 — mission camera-shot selection and level-start spawn-screen backdrop · `CameraShot`, `ShotPicker`, `Backdrop`; module header and `analysis/re-spawn-flow.md` §1.1.
- `game/src/music.rs` 564 — mission/bank music into `core::music`, playback changes and headless `MUSIC_LOG` · `BattleMusic`, `HeadlessLog`, `volume_option`; profile / `OPENBF_MUSIC_VOLUME` control; module header and `analysis/re-ambience-music.md` §3.
- `game/src/announce.rs` 1141 — mission/post commander lines and unit combat/squad/low-health voice requests into `core::announcer`; BF2 unit voice through `crate::vo` · `Commander`, `CallAsk`, `battle_lines`, `calls`, `gate_calls`, `vo`, `vo_body`; playback in `game/src/main/windowed.rs`; module/API docs and `analysis/re-unit-chatter.md`.
- `game/src/vo.rs` 1224 — BF2 `VOSound` entry parsing, context/ranking (the PS2's library sort and slot tie-break on ground battles), speaker selection and event requests · `Vo`, `VoLines`, `Entry`, `Said`, `Who`, `Body`, `context`, `best`, `class_lines`, `EVENTS`, `ASKED`; module header and `analysis/re-unit-chatter.md` 3.
- `game/src/pause.rs` 579 — pause-menu action dispatch, the Game Menu's page and Yes/No popup state (Respawn, Restart, Quit), its text keys, and the rows' share of the D-pad (Left/Right kept for the Morse cheats, CHEAT2) · `PauseMenu`, `apply_menu_action`, `texts`, `rows_input`, `pause_sound`; `analysis/re-spawn-flow.md` §7, BUGX scene tests.
- `game/src/profile.rs` 1104 — autosaved settings (versioned: `SETTINGS_VERSION`, `Settings::migrate` and its dev-phase `migrate_dev_v0`, slated for removal before v1; `MOUSE_SENSITIVITY_DEFAULT` 1.0), validated custom controls and career stats, including backward-compatible per-class kills and recorded capture totals · `Profile`, `Career`, `BattleStats`; `Settings::network_meter` (the LAN net meter, issue #168), `Settings::recent_hosts` (LAN Join Game)
- `game/src/profile/store.rs` 216 — named saves, legacy import, last-used selection and locked atomic catalog updates · `Store`.
- `game/src/profile/store/tests.rs` 118 — catalog, import, uniqueness and locking tests.
- `game/src/name_tags.rs` 266 — `[ours]` other players' names over their heads in LAN rounds: line of sight by the AI's sight test, distance fade, team colours · `NameTags`.
- `game/src/render_blend.rs` 1265 — presentation interpolation of modelled projectiles and the eased camera position and AI-driven walker gunner heading stabilization, with snap handling and bit-exact restoration before sim readers; seat looks and aimers blended; a controller's aim drawn the frame's share into the next tick's turn and a FIRE press stamped with it; a LAN peer's look folded over its pending inputs · `Blend`, `Blend::stamp`, `Pose`, `UnitPose::{of, write_to}`, `VehiclePose::{of, write_to, toward}`, `blend`, `blend_in_looking`, `folded_look`, `blend_in_previewed`, `fraction`, `lerp_angle`; `OPENBF_RENDER_BLEND=0` disables it; module header owns fields, thresholds and restore contract.
- `game/src/render_blend/walker.rs` 270 — Between-tick walker pose interpolation, the clip clock carried through a tick that changes the clip (the footfall handover) · `WalkerPose`, `handover`; `game/examples/walker_jitter.rs` measures a pilot's camera and the drawn body per frame.
- `game/src/hud_feed/grenade.rs` 49 — BF1 grenade identity and tint selection for the shared HUD.
- `game/src/hud_feed.rs` 1315 — BF2 HUD art loading and per-frame `ui::hud_tree` / `ui::hud_draw` → `render::hud` wiring, including weapon model/icon fallbacks · `HudView`, `instant_device`; module/API docs own BF1 row keys and material-alpha rules.
- `game/src/hud_feed/tests.rs` 362 — HUD font loading regressions and the single test root for nested Cutter and weapon-layer tests.
- `game/src/hud_feed/item_layer_tests.rs` 283 — weapon-row compositing in nested and flat HUD trees, mesh/bitmap order and headless real-content overlap · `weapon_pills_precede_both_rows_and_bitmap_fallback_in_nested_and_flat_layouts`, `weapon_pills_real_content_overlap`.
- `game/src/hud_feed/cutter_tests.rs` 132 — secondary Cutter pose, missing-model/pose and existing-placement regressions.
- `game/src/hit_flash.rs` 59 — BF2 local damage flash threshold, alpha, duration and fade · `Flash`.
- `game/src/input_icons.rs` 644 — the Button prompts setting, the device Auto follows and the shipped SVG icons (`game/assets/input_icons/README.md`: sources, licences) · `IconChoice`, `DeviceTracker`, `icons`, `rasterize`
- `game/src/minimap.rs` 1309 — map/class minimap configuration and per-frame battle/spawn-map feeds, including registered command walkers on every view; mission-resolved still feeds and asset-free caller regressions for captures/goldens · `MapStatic`, `ClassIcon`, `bounds_of`, `still`, `spawn_still`; module/API docs and `analysis/re-hud-map.md` §8.
- `game/src/minimap/command_tests.rs` 138 — command-walker visibility, team color, death, duplicate-marker rejection and live friendly spawn-ring selection.
- `game/src/gallery.rs` 1414 — headless map/unit/walkabout sheets with floor placement and class-specific held weapons, including installed DLC classes · `map_sheet`, `vantage_camera`, `model_class`, `discover_units`; `soldier_spot` owns grounding and `step_water` pins water per eye for goldens.
- `game/src/gallery/unit_discovery_tests.rs` 127 — unit-gallery class/weapon/animation discovery regressions; broken installed DLC class data fails the gallery instead of selecting generic rifle poses.
- `game/src/bench.rs` 583 — `--bench` per adapter · `Report`; `--bench-toggle`: one feature off and on in alternating blocks · `Toggle`; `OPENBF_FRAMEAB`'s paired prices · `price`.
- `game/src/frame_profile.rs` 902 — windowed frame timing, GPU-object census, dev hitch record/black-box integration and `OPENBF_FRAME_PROFILE=<csv>` output · `FrameProfile`, `Record`, `Hitches`, `FrameRow`; module header owns switches, thresholds, warmup and CSV fields.
- `game/src/dyn_res.rs` 240 — the Low Power Resolution setting's controller: steps the world's size down when frames run long and probes back up · `DynRes`, `STEPS`.
- `game/src/quality_governor.rs` 432 — Automatic quality (LAN §8b.2, on by default): p95 frame time over 3 s against the display budget steps the render scale down, then graphics tiers through `TierHook`; back up after 10 s of headroom on trial, with doubling holds; never reaches the sim · `Governor`, `Quality`, `TierHook`, `NoTiers`, `SCALES`.
- `game/src/session_stats.rs` — DEV ONLY (cargo feature `session-stats`, `pack.py --session-stats`): one JSON file per round played (single player, LAN host or guest, headless `--seconds`) in `openbf_data/session_stats/`, pruned after 3 days; header, result, a 10 s score/adaptive timeline and a row per soldier slot, read-only on the sim so the LAN build id and lockstep stream are unchanged; the adaptive-difficulty factor through the `AdaptiveProbe` slot; `scripts/session_stats.py` summarises a folder · `SessionStats`, `RoundInfo`, `AdaptiveProbe`, `ENABLED`, `prune`, `side_score`, `how_decided`.
- `game/src/matchlog.rs` 864 — The MATCH LOG (card DPRX) — DEV SCAFFOLDING beside the black box: one compact file per battle with everything the human did, for the WHOLE
- `render/src/lib.rs` 557 — renderer facade, shared state and public re-exports · `Renderer`, `RenderError`, `TIME_WRAP`, `Renderer::clear_scene` (drops a map's look on leaving a battle); public submodules: `hud`, `affine`; crate header owns sky rules and unbuilt features.
- `render/src/lighting.rs` 400 — renderer lighting/fog/fade/water data and CPU light-sum reference · `Lighting`, `DirLight`, `Fog`, `FarFade`, `WaterShading`, `light_sum`; shader-unit rules in the module/API docs.
- `render/src/stars.rs` 403 — the star fields of the maps that author them (issue #16): the PS2's own star generator and twinkle, drawn in the sky pass after the first dome shell · `analysis/re-stars.md`.
- `render/src/sky.rs` 530 — sky-shell placement and material modes, with their tests · `Renderer::set_sky`, `SkyShell`, `SkyMode`, `Placement`, `mirror_squash`; rules in the module docs and crate header.
- `render/src/fog_cloud.rs` 192 — Authored FogCloud tiled dust, source annular fade and heightfield placement; one-time load warning for a potentially oversized cloud, retaining the per-frame guard.
- `render/src/rand.rs` 10 — seeded random sampling for decorative sky and atmosphere.
- `render/src/sky/flight.rs` 177 — decorative sky-object flight state, source movement and spawn RNG; no simulation state.
- `render/src/draw.rs` 741 — static/skinned draw-list types, lighting paths, fades and LOD switching · `DrawCmd`, `DrawLayer`, `LightPath`, `Fade`, `LodSwitch`, `LodSide`, `SkinnedDrawCmd`; cull/dither rules in type docs; GPU referee: `render/tests/suite/lod_switch.rs`.
- `render/src/device.rs` 615 — GPU/device setup, upload and resize · `Renderer::new_windowed`, `Renderer::new_headless`, `HEADLESS_FORMAT`; adapter selection (`OPENBF_ADAPTER`) in the module header. The offscreen constructor checks nonzero extents and the device’s texture limit before target allocation. Constructors finish in `pipelines.rs`.
- `render/src/bindings.rs` 62 — layout entries and borrowed bind-group resource constructors · `uniform_layout`, `texture_layout`, `sampler_layout`, `texture_view`, `sampler`, `entire_buffer`
- `render/src/resources.rs` 45 — unmapped buffers and single-level D2 textures through GPU creation instrumentation · `buffer`, `texture_2d`
- `render/src/pipelines.rs` 1000 — renderer pipeline/layout construction and initial GPU resources · `finish_init`, `PipelineDesc`; pass inventory in the module header.
- `render/src/frame.rs` 623 — frame submission, culling, instancing, pass/draw ordering and overlay · `Renderer::render_frame`, `FrameStats`, `OverlayFn`; full pass sequence in the module header.
- `render/src/frame/submit.rs` 1428 — frame validation, instance/palette uploads and ordered render-pass submission · `Renderer::render_frame`; frame helpers and public paths remain in the facade
- `render/src/frame/output.rs` 1103 — multi-view `begin_frame`/`Frame`/`render_to(..., ViewProjection::Asymmetric(fov), ...)`/`finish`, flat panel capture (`capture_flat_frame`/`flat_frame`), desktop eye mirroring (`mirror_frame`), and stereo visor GPU composition tests
- `render/src/frame/tests.rs` 373 — frame sort keys, pass ordering and interface light regressions.
- `render/src/frame_ab.rs` 136 — per-frame interleaved pricing states for the bench (`OPENBF_FRAMEAB`) · `FrameAb`.
- `render/src/world_scale.rs` 180 — world upscaling and optional edge smoothing before the full-resolution HUD · `Renderer::set_world_scale`, `Renderer::set_world_antialiasing`, `world_scale.wgsl`.
- `render/src/hud.rs` 521 — window-pixel HUD rendering (clamped and repeating sheets) from `ui::hud_draw` · `HudPass`, `HudVertex`, `HudBatch`, `HudTexture`; display-value blending and mesh depth rules in the module header (`Renderer::display_view_format`).
- `render/src/visor.rs` 233 — stereo 16:9 curved helmet visor pass (`visor.wgsl`), projection math and per-eye compositing of the native HUD onto each rendered stereo target · `Visor`, `VisorEye`, `VisorPass`
- `render/src/visor/tests.rs` 24 — curved visor projection, aspect and seam unit regressions.
- `render/src/water_reflect.rs` 290 — planar reflection pass and scene-refraction targets for PC `LightPath::WaterNormal` (`water_normal.wgsl`) · `WaterReflectState`, `mirror_y_matrix`, `reflect_view_proj`.
- `render/src/underwater.rs` 183 — PC BF2's `UnderwaterColor` over the view whose near plane is under the water, blended in display bytes before the world overlays and HUD · `UnderwaterTint`, `Renderer::set_underwater`; `analysis/re-water.md` section 9.8.
- `render/src/underwater.wgsl` 35 — full-screen near-plane unprojection and level test for `underwater.rs` · `vs_underwater`, `fs_underwater`.
- `render/src/grass.rs` 553 — grasspatch sprite buffers and draws (also shared by leaves) · `Renderer::set_grass`, `GrassClass`, `GrassPatch`, `GrassSprite`, `sprite_quad`; view geometry/fade in the module header; GS blend remains PROVISIONAL ([O]).
- `render/src/leaf.rs` 378 — leafpatch per-view sprite buffers and object draws over the grass pass · `Renderer::set_leaves`, `LeafClass`, `LeafObject`, `LeafSprite`; twist, wind and fades in the module header (`analysis/re-leafpatch.md` §6–§7); BF2 lighting remains PROVISIONAL.
- `render/src/light_beam.rs` 748 — command-post hologram lightbeam geometry and visibility · `Beam`, `vertices`, `view_factor`, `fan`, `crosses_near`; fan/alpha rules and near-plane caveat in the module header (CPHOL).
- `render/src/grass.wgsl` 111 — `vs_grass` / `fs_grass` (grass and leaves; BF2 leaves' static `Lit` on the vertex
  normal), appended to `shader.wgsl` as one module
- `render/src/bolt.rs` 413 — laser-bolt ribbon geometry and draws · `Renderer::set_bolts`, `BoltDraw`, `ribbon`; geometry, blend/depth rules and shared particle ordering in the module header (`analysis/re-bolt.md` §3, [O]).
- `render/src/particles.rs` 810 — per-view particle geometry and sorted runs shared with bolts (`ParticleShape::Shaded`: world triangles with their own vertex bytes, the water ripple) · `Renderer::set_particles`, `ParticleDraw`, `ParticleShape`; shape/blend rules in the module header (`analysis/re-fx.md` §6, [O]).
- `render/src/particle_blur.rs` 259 — scene reduction and BLUR particle composite with visible-character coverage.
- `render/src/particle_blur.wgsl` 30 — alpha-masked sampling of the reduced scene in display space.
- `render/src/shadow.rs` 414 — capped z-fail stencil counting shared by character and legacy BF1 vehicle volumes · `ShadowMesh`, `Renderer::set_shadow_triangles`; `analysis/re-vehicle-shadow.md`.
- `render/src/character_shadow.rs` 185 — screen-resolution volumes from the current character pose, held weapons and opaque cloth.
- `render/src/sun_shadow.rs` 393 — camera-local scenery shadow map and one display-space darkening where the scene depth or character stencil marks a shadow · `Renderer::set_sun_shadows`.
- `render/src/sun_shadow.wgsl` 93 — light-space scenery depth and the stencil-aware shadow composite.
- `render/src/bolt.wgsl` 97 — `fs_bolt_core` / `fs_bolt_glow` (GS MODULATE, unfogged), appended after `grass.wgsl`
- `render/src/terrain_light.rs` 478 — BF2 terrain light projection pass · `Renderer::set_omniproj`, `Renderer::set_terrain_lights`, `TerrainLights`, `LitPatch`; gather contract, gamma addition and frame-copy sequencing in the module header (`analysis/re-bolt.md` §5.3, [O]).
- `render/src/terrain_light.wgsl` 94 — `vs_terrain_light` / `fs_terrain_light`, appended after `shader.wgsl`
- `render/src/affine.rs` 154 — screen-space vertex-colour blend constants and CPU shader twin, with UTA1 pen-floor referee · `guard`, `guard_w`, `layer_bit`, `AFFINE_BIT`; shader partner: `shader.wgsl::affine_w`; rules in the module header (`analysis/re-vertex-colour-interp.md` §3–§5).
- `render/src/point_light.rs` 291 — BF2 per-view local-light filing and per-model gather · `Renderer::set_point_lights`, `PointLight`, `LitSphere`, `SpotCone`; selection/upload rules in the module header; shader term: `shader.wgsl::point_sum`.
- `render/src/filter.rs` 415 — the DomeInfo frame postprocess · `FrameFilter`, `box_side`, `Renderer::set_frame_filter`; see the module header and `analysis/re-glow.md` §3 for its display-byte formula and separable GPU passes (BFLT / ISPF). The optional scene-softness path shares the low-pass machinery; `Renderer::set_softness`.
- `render/src/filter.wgsl` 88 — DomeInfo filter shader (separate module) · `vs_filter`, `fs_filter_rows`, `fs_filter`; paired-sample box implementation: `box_sum`; CPU owner: `filter.rs`.
- `render/src/specular.rs` 179 — specular lookup-table upload and tex-gen CPU reference · `Renderer::set_specular_table`, `SpecParams`, `spec_texcoord`; pass/blend rules and PROVISIONAL status in the module header (`analysis/re-specular-pass.md`, [O]).
- `render/src/capture.rs` 164 — the headless readback and the PNG encoders (with and without the alpha plane); the
  padding and encoder tests · `Renderer::capture_rgba`, `encode_png`, `encode_png_rgb`
- `render/src/shader.wgsl` 1295 — world/skinned shader: vertex lighting, alpha, fog, water/speckle, sky, specular and terrain · `shade_unfogged`, `gs_lit`, `point_sum`, `MASK_CUTOFF`; grass/bolt/terrain-light/filter have separate `.wgsl` files; HUD shader is in `hud.rs`.
- `render/src/made.rs` 192 — GPU-object creation wrappers and frame-recorder inventory · `Made`, `note`, `take`, `texture_bytes`; enable/cap and wrapper contract in the module header; consumer: `game::frame_profile` (HITCH).
- `render/src/mesh.rs` 502 — vertex formats, GPU meshes and opt-in rigid character silhouettes · `Vertex`, `MeshData`
- `render/src/texture.rs` 293 — RGBA8 → bind group; samplers · `TextureDesc`
- `render/src/camera.rs` 143 — the fly camera (Y-up, −Z forward) · `Camera`
- `render/src/frustum.rs` 175 — frustum culling, a box's distance range from the eye (card LODP) · `Frustum`, `distance_range`
- `render/src/gpu_timer.rs` 207 — GPU ms per section of the frame (card ISPD): `OPENBF_GPU_TIMING=1`, timestamp queries and an async readback ring · `GpuTimer`

## pak — the game's data, on disk or packed (card PACK)
Every runtime read of baked data goes through `pak` (`read`, `read_to_string`, `exists` / `is_file` / `is_dir`, a
sorted `read_dir`, a seekable `open` for the music); a direct `std::fs` read of `assets_baked/` or `missions/` in
`game` or `audio` is a bug the packed game shows as a missing asset. Files the player owns (profile, black box, logs)
stay on `std::fs`. `game`'s `main` mounts `assets_baked` and `missions`: the directory when it exists, else the
archive. The archive is the one inside the executable, else `openbf.pak` in its folder (`find_archive`). `game
--write-pack <out> [--pak <file>] [--split-at <bytes>] [--replacements <json>] <name>=<dir>...` writes the packed copy (`scripts/pack.py` runs it
on a stripped copy): one file below about 3.9 GiB, an executable and `openbf.pak` from there on, on every OS; unfinished packed builds keep dev mode on by default (`OPENBF_DEV=0` disables it; `dev::on`).
- `pak/src/lib.rs` 881 — packed/disk runtime data facade · `Archive`, `write_pack`, `write_pack_at`, `replace_sources`, `find_archive`, `collect`, `mount`, `packed`, `read`, `read_dir`, `open`, `Reader`; archive layout, deduplication and mount policy in the module/API docs.
- `pak/src/overlay.rs` 264 — virtual overlay stack separating isolated mod namespaces (`NamespaceDir`, `NamespacePrefix`) from priority-ordered explicit overrides (`Overrides`) over disk or packed mounts · `set_overlays`, `clear_overlays`, `OverlayLayer`, `OverlayRule`.
- `pak/examples/pack_load.rs` — writes and reads a pack as the game does (`scripts/tests/test_pack_limits.py`) and measures load cost: `bench <dir> <scratch> [rounds]` times reading every file raw and zstd.
- `pak/src/tests.rs` 530 — round trip, re-pack, a damaged footer, ranged reads, dedupe, disk fallback and atomic source substitutions

## ui, input, audio, net
- `ui/src/lib.rs` 50 — module roots; re-exports `egui`
- `ui/src/campaign.rs` 350 — the Rise of the Empire campaign catalog: static metadata for the 18 missions (script stem, map, era, text keys, planet/star camera stem, transition/crawl/intro/outro movies) · `CampaignMissionEntry`, `RISE_OF_THE_EMPIRE`, `find_by_script`.
- `ui/src/hud_popup.rs` 85 — campaign objective/hint popup events and objective-update reminder · `HudPopup`
- `ui/src/hud_text.rs` 286 — HUD text wrapping and device/binding-aware control tokens
- `ui/src/campaign_map.rs` 114 — campaign whole-map objective browser, selection, scrolling and device prompts · `Model`, `draw`
- `ui/src/hud.rs` 1877 — HUD models/events, round-end banner geometry and egui compatibility drawing (the banner and stats use the HUD pass) · `HudModel`, `RoundEndModel`, `HudWeapon`, `HudTarget`, `HudMessage`, `HudStats`, `message_color`, `target_color`, `feed`, `draw_hud`, `draw_pad_warning`; event coverage in the module header.
- `ui/src/hud_tree.rs` 1493 — BF2 HUD tree state, events, fades/colours and message queue · `Hud`, `Elem`, `Fader`, `BarFlash`, `EventValue`, `MultiLine`, `Line`; interpretation scope in the module header (`analysis/re-hud.md`, `analysis/re-target-hud.md`, `analysis/re-event-messages.md`).
- `ui/src/hud_tree/fixture.rs` 194 — existing shared HUD test fixtures; test-only module and visibility unchanged
- `ui/src/hud_tree/styles.rs` 70 — HUD tree style tables: the 512×448 frame, hint, lock, flag, carrier and objective style names, and the event value kinds · `FRAME_W`, `FRAME_H`, `HintStyle`, `EventValue`, `HINT_STYLE_NAMES`, `FLAG_STYLE_NAMES`.
- `ui/src/hud_flag.rs` 66 — CTF flag HUD feed: carried or dropped status, friendly and first-person checks, and team colours · `FlagStatus`, `feed`, `TEAM_COLORS`.
- `ui/src/input_icons.rs` 629 — the one lookup every drawn control prompt goes through · `Icons`, `IconSet`, `Prompt`, `PadButton`, `pad_sheet`, `pad_name`
- `ui/src/hud_tree/tests.rs` 531 — HUD-tree regressions for faders, messages, number colour, bar flashes and group tint · same private `hud_tree::tests` identities.
- `ui/src/hud_draw.rs` 1573 — HUD layout → window-pixel triangles, mesh parts scrolled by the HUD clock · `draw`, `HudFrame`, `HudArt`, `anchor_shift`, `MESH_UNIT`; coordinate/Hor+ rules in the module header; spawn pages/veil route through `spawn_draw.rs`.
- `ui/src/hud_capture.rs` 292 — command-post capture icon and direction mark · `CaptureIcon`, `Side`, `Mark`, `Part`, `picture`, `BOX`; split-colour layout and port additions in the module header (`analysis/re-capture-display.md` §3.3–4).
- `ui/src/hud_ambush.rs` 316 — hit-direction chevrons and per-edge timers · `Ambush`, `Edge`, `edge`, `visible_box`, `SHEET`; direction, fade and measured/Hor+ layout rules in the module header (`analysis/re-hud-attacker.md`).
- `ui/src/hud_map.rs` 830 — minimap and spawn-map model/layout · `MapModel`, `MapView`, `MapIcon`, `heading`, `view_radius`, `post_color`, `window_point`; view rules and unbuilt portions in the module header (`analysis/re-hud-map.md`); spawn page uses `spawn_draw.rs`.
- `ui/src/hud_squad.rs` 443 — squad-order cross model/layout · `SquadCross`, `Part`, `centre`, `label_anchor`, `CENTRE`; sheet/label/fade/Hor+ rules and taker-count addition in the module header (`analysis/re-squad-orders.md` §2b).
- `ui/src/population.rs` 211 — shared percentage rounding, asymmetric pair ceiling and resolved menu text.
- `ui/src/menu.rs` 1691 — the battle Game Menu (Main, Options, Cheats, Yes/No popups) and the shell's flat settings list (Graphics' Network meter row and Game Options' Player name row: issue #168), settings and editable controls menus (mouse sensitivity in 5 % steps, `MOUSE_SENSITIVITY_RANGE`), session cheats, the PS2 Morse recogniser and its words (PS2 seven, ours `OUR_WORDS`) · `MenuModel`, `PausePage`, `Popup`, `settings_rows`, `draw_controls`, `MorseCheats`, `CHEAT_WORDS`, `OUR_WORDS`
- `ui/src/pause_draw.rs` 629 — the BF2 Game Menu presentation over the battle, using the shell button art and animation. One layout serves drawing and pointer actions · `Animation` (UI time and the list's `ScrollView`), `click`, `pick`, `scroll`, `row_in_view`.
- `ui/src/menu/settings.rs` 188 — shared settings pages, FOV limits, rumble levels and FPS display.
- `ui/src/menu/game_menu_tests.rs` 408 — ground pause-menu rows, subpages and confirmations, with space and shell controls; the Player name row (edited in the shell, locked in battle).
- `ui/src/menu/pointer_navigation_tests.rs` 316 — existing pointer_navigation_tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `ui/src/menu/morse_tests.rs` 97 — existing morse_tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `ui/src/menu/tests.rs` 753 — existing tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `ui/src/menu/class_picker_tests.rs` 64 — existing class_picker_tests regressions extracted from the facade; logical test module paths and selectors unchanged
- `ui/src/match_length.rs` 39 — generated mean Instant Action match length by team size and reinforcements (`scripts/calibrate_match_length.py`).
- `ui/src/shell.rs` 919 — BF2 PS2 Instant Action screen and Session Options model: the merged both-games map list, the five states and every press, playlist add/remove/All/128 cap, option ranges/steps/defaults, dimmed rows, the launch list · `InstantAction`, `Launch`, `IaCommand`; rules and `[ours]` calls in the module header (`analysis/re-bf2-menus.md` §1, §2, §6, §7).
- `ui/src/shell/catalog.rs` 384 — eras, both games' maps and the catalog built from them · `MapEntry`, `catalog`, `Era`, `BF1_MAPS`, `BF2_MAPS`
- `ui/src/shell/options.rs` 399 — the Session Options page: groups, rows, values · `SessionOptions`, `Opt`, `Group`, `pieces`
- `ui/src/shell/texts.rs` 399 — the screen's localized text · `IaTexts`, `OPTION_TEXTS`
- `ui/src/shell/keys.rs` 238 — one frame of the screen's input · `InstantAction::step`
- `ui/src/shell_ps2.rs` 1285 — BF2 shell title/front-menu flow (main menu ends in the port's Quit Game row; Multiplayer → LAN Host / Join Game, Online dimmed with its note: issue #168), focus, its clicks, pulse and flashy entrance, and stack layout · `ShellMenus`, `Stack`, `StackRow`, `RowId`, `Page`, `ShellCommand`, `stack_layout`; disabled screens and measured geometry in the module header (`analysis/re-bf2-shell.md` §2–§4, §9).
- `ui/src/shell_ps2/profiles.rs` 612 — profile list, name keyboard, difficulty and delete panels with shared pointer hit regions · `Picker`.
- `ui/src/shell_ps2/campaign_saves.rs` 1256 — the `ifs_campaign_load` save/load screen: prompts, the 32-slot list, name keyboard, overwrite/delete/list-full popups and their layouts · `CampaignSaves`, `SaveMode`, `SaveStep`, `SaveReturn`, `SaveWrite`, `MAX_SAVES`, `NAME_LIMIT`, `LIST_SHOWN`, `open_campaign_saves`, `campaign_save_named`, `campaign_save_written`, `row_at`, `popup_layout`; `analysis/re-bf2-menus.md`.
- `ui/src/shell_ps2/campaign.rs` 192 — Rise of the Empire mission-list state, navigation and local text keys; `visible_campaign_count`, `rebuild_campaign_stacks`, `step_campaign`.
- `ui/src/shell_ps2/tests.rs` 715 — existing shell_ps2 regressions extracted from the facade; logical test module paths and selectors unchanged.
- `ui/src/shell_feel.rs` 526 — how the shell's menus sound and move · `MenuSound`, `Cues` (select click 0.1 s limit, list move rule), `Pulse` (`BUTTON`, the only pulse; a list's cursor box stays solid), `flashy`, `ShellPlaylist`; numbers in the module docs (`analysis/re-bf2-menus.md` §4, §5).
- `ui/src/shell/tests.rs` 1062 — Instant Action model regressions: merged list order/keys, dimmed rows skipped, state presses, All Maps/Modes/Eras and the cap, option ranges, Session Options pages, the launch list · private `shell::tests`.
- `ui/src/shell_ia.rs` 1501 — the Instant Action screen and Session Options pages drawn in the HUD pass (backdrop, list windows, command bars fitted to the device screen measured on each bake's backdrop, info box, option rows, help lines) · `Ctx::instant_page`, `LEFT_WINDOW`, `RIGHT_WINDOW`, `INFO_BOX`, `DEVICE_SCREEN`, `device_screen`, `command_bars`; script vs `[M]` geometry in the module header (`analysis/re-bf2-menus.md` §1.2, §2.2).
- `ui/src/spawn.rs` 509 — the spawn screen's egui panel (the battle without spawn screens, and the fallback with no HUD pass) · `SpawnModel` (post and class selections are the sim's, card SPSEL)
- `ui/src/stats.rs` 658 — the end of the round's stats pages as BF2's PS2 has them (issue #50): lists, sorting, the cursor, paging, the pad's buttons per page, the career box's unlocks page (UNLK3, ours) · `StatsScreens`, `StatRow`, `TeamList`, `Award`, `Career`, `CareerView`, `Medal`, `Pad`, `Command`, `sort_rows`, `clock`; module header.
- `ui/src/stats_draw.rs` 816 — Team / Personal / Career Stats drawn in the HUD pass over black, every place measured on the statsref PS2 frames · `Ctx::stats_page`; `[M]` geometry in the constants' docs; text styles and colours from `ui/src/typography.rs` (`TITLE`, `LIST`, `tint::STATS_*`).
- `ui/src/typography.rs` 441 — `[ours]` every menu text style, defined once: the one face's metric sets (`Face`), the roles (`TITLE`, `ITEM`, `HELP`, `BODY`, `LIST`, `READOUT`) with size, stretch, tracking, case and line, the colour roles (`tint`), `ROW_H`/`ROW_PITCH`/`TEXT_INSET`, `width`/`ellipsize`/`wrap`, the native `Ctx::text*` and egui `egui_font`/`egui_text`/`points_per_unit`/`menu_height`.
- `ui/src/typography/face.rs` 665 — traces the menu face's distance pages into a TrueType font per metric set at load and installs it as egui's faces, so egui text matches the native pass · `install`, `build`, `stretch`.
- `ui/src/typography/tests.rs` 463 — the roles' values, Title Case of our labels, and the guard that fails when a menu module styles its own text (`menu_modules_take_text_styles_from_typography`, with `strip_tests` and the case-rule check).
- `ui/src/scroll.rs` 233 — `[ours]` the one scrolling-list behaviour, configured once · `ScrollView` (fractional view, eased by `EASE_SECONDS`; `wheel`, `reveal` with `MARGIN`, `clamp`, `snap`), `wheel_lines`, `PX_PER_LINE`.
- `ui/src/spawn_draw.rs` 1083 — BF2 side/class/spawn-map screens in the HUD pass · `SpawnPage`, `window_point`; veil, button/help geometry and Hor+ layout in the module header (`analysis/re-spawn-flow.md` §2–§4, `analysis/re-bf2-shell.md` §3).
- `ui/src/lobby.rs` 1060 — `[ours]` the LAN pages (issue #168): Host Game's setup (max players 2-16, port box, cheat policy and per-cheat rows, lag compensation) and Join Game's rows (found hosts, address box, recent hosts) as models on `MenuInput`, their egui pages (Host uses a compact safe-inset scrolling form), the lobby's roster panel and status line, the Player name box · `HostSetup`, `JoinPage`, `FoundRow`, `PageRow`, `draw_page`, `draw_host_page`, `draw_roster`, `draw_status`, `draw_name_box`.
- `ui/src/scoreboard.rs` 282 — `[ours]` the in-battle scoreboard held on Select/Tab (not during the seat chord): both teams' rows and a LAN ping column · `Hold`, `Scoreboard`.
- `ui/src/lobby/tests.rs` 516 — Host Game's defaults, ranges, cheat rows and port check; Join Game's rows, focus kept across host-list changes, refusals and Connect.
- `ui/src/loading.rs` 483 — BF1 loading scan, zoom, dial and skip prompt · `Choreography`, `draw_choreography`, `draw_loading`
- `ui/src/overlay.rs` 241 — egui ↔ winit ↔ wgpu glue; reapplies the game-owned native cursor after platform output · `EguiOverlay`
- `ui/src/cursor.rs` 149 — the shell's pointer activity gate: hover moves menu focus only on fresh motion or a click; native cursor image and policy live in `game/src/main/windowed/mouse.rs` · `Pointer`
- `ui/src/hud_scope.rs` 125 — The sniper scope's overlay — the PS2's `ScopeDisplay` HUD element (`analysis/re-zoom.md` §8 [V][O]; BF1 vtable 0x540880, update
- `ui/src/hud_space.rs` 214 — Space Assault capital ship status diagrams, shield gauges, subsystem health icons and coordinates on the HUD layout · `SpaceStatus`, `SpaceSystem`, `HudLock`, `feed_lock`, `Draw::space_status`.
- `input/src/owners.rs` — who owns which pad when several people share a machine (#194): `PadOwners` seats up to `MAX_LOCAL_PLAYERS` players, one pad each, one keyboard-and-mouse player; unplugging keeps the seat
- `input/src/lib.rs` 1498 — gilrs → deterministic PS2-layout `PadState` (keyboard + mouse merge in `game/src/kbm.rs`) · `Mapping`, `pad_from_gamepad_with_arms`, `stick_arms`, `look_axis`, `TRIGGER_PRESS`; the left stick's learned per-axis range for a short pad (#142): `StickRange`, `STICK_FULL_MIN`; always initialize via `open_gilrs` (project SDL mappings/DB/env); diagnostics: `log_pads`, `pad_warning`, `input/examples/pads.rs` (`pads --live` prints stick values and peaks); mapping rules in the module/API docs.
- `input/src/flight.rs` 161 — Classic and RC Mode 2 controller axes · `FlightControls`, `flyer_sticks`; remaps the sampled sticks before the keyboard and mouse merge.
- `audio/src/lib.rs` 486 — kira playback through the master limiter; a looping voice with settable gain, rate and pan; a one-shot that can be cut (card UCRY); the game bus the pause menu pauses (menu clicks play on `Bus::Menu`) · `Audio`, `Voice`, `Shot`, `Bus`, `Audio::set_game_paused`, `Audio::clear_game_bus`, `Audio::play_oneshot_on`, `PAUSE_FADE_SECS`
- `audio/src/limiter.rs` 170 — master lookahead limiter · `Limiter`; stereo linking, full-scale behavior and PROVISIONAL timing constants in the module header/API docs (MIXH).
- `audio/src/stream.rs` 698 — retail ADPCM and restored FLAC over the same streaming controls.
- `net/src/lib.rs` 179 — crate root and rules (`analysis/plan/LAN_MULTIPLAYER.md`); time and timeouts · `Micros`, `Clock`, `RealClock`, `SharedClock`, `TICK_HZ`, `HEARTBEAT`, `TROUBLE_AFTER`, `DROP_AFTER`, `DROP_AFTER_LOADING`, `BARRIER_TIMEOUT`, `RESERVE_FOR`, `fresh_u64`, `fresh_conn_id`
- `net/src/wire.rs` 261 — range-checked byte codec: LE integers, varints, zigzag, length-prefixed bytes · `Writer`, `Reader`, `WireError`
- `net/src/packet.rs` 513 — datagram header (`OBF1`, protocol, connection id, seq, ack + 32 ack bits), chunk framing, the inputs and bundles stream bodies, the host status (depth, starvations, slack, the last closed tick's consumed input), drop counters · `Header`, `Chunk`, `PacketWriter`, `parse_header`, `parse_chunks`, `encode_inputs` (each input's view tick after its pad), `ViewedPad`, `encode_bundles`, `DropCounts`, `MAX_DATAGRAM` (1200), `PROTOCOL` (6: a class screen's pick on the pad; 7: hash reports and desync notices name their round; changelog at the constant), `DEFAULT_PORT` (37450)
- `net/src/bundle.rs` 429 — tick bundles, session commands, the delta pad codec, zstd round logs and the edge-preserving pad merge · `TickBundle`, `SessionCommand`, `write_pad`, `read_pad`, `compress_log`, `decompress_log`, `merge_pads`, `repeat_pad`, `MAX_SLOTS`, `TEAM_AUTO`
- `net/src/msg.rs` 487 — reliable-channel messages and their limits · `Msg`, `RejectReason`, `RosterEntry`, `valid_name`, `LOG_CHUNK_TICKS`
- `net/src/conn.rs` 451 — one link: seq/acks, RTT EWMA (1/8, 1/4), the reliable ordered fragmented channel (RTT + 4·RTTVAR, min 50 ms) · `Conn`, `Rtt`, `ConnStats`
- `net/src/scheduler.rs` 469 — the host's per-slot input FIFO: pop, starvation repeat, a slip merged after a starvation, merge past target + 3, each input's view tick stamped into the closed pad's `view_lag` (min(cap, T - view_tick)), arrival slack published per 15 closes, the consumed input sequence · `SlotQueue`, `SLACK_WINDOW`
- `net/src/host.rs` 843 — host core: datagrams, lobby, timeouts, per-peer packets, stats · `HostCore`, `HostConfig` (`lag_comp_cap`, default `DEFAULT_LAG_COMP_CAP` 8, 0 off; `fell_behind_ticks`, default `DEFAULT_FELL_BEHIND_TICKS` 300, 0 off), `NetEvent`, `LeaveReason` (`FellBehind`), `HostStats`, `PeerStats`, `FELL_BEHIND_TEXT`
- `net/src/host/admission.rs` 225 — `Hello` checks, slot choice and 90 s reservations, kick/ban (with a reject detail and leave reason), benching a guest out of the round (still connected), leave · `HostCore::kick`, `HostCore::kick_with`, `HostCore::bench`
- `net/src/host/round.rs` 711 — load barrier, 30 Hz tick clock, bundle closing, round log and catch-up streams, hash checks (and `HashesAgreed` once every live guest matched a check tick), the fell-behind drop (§8b) · `RoundPhase`, `HostCore::{load_round, start_round, end_round, add_human, issue_command, report_hash, tell_desync}`
- `net/src/client.rs` 731 — client core: handshake, input stream (each input with the confirmed tick its player was viewing), ordered bundle delivery (log then live), arrival jitter, the host's slack and consumption reports · `ClientCore`, `ClientConfig`, `ClientEvent`, `ClientState`, `ClientStats`, `DisconnectReason`, `consumed_through`, `CONSUMED_KEPT`
- `net/src/pacer.rs` 431 — game-thread input pacing (±4% dilation following the host's slack; depth rules without it) and the playback jitter buffer (target = arrival jitter, smoothed level control) · `InputPacer`, `Playback`, `SLACK_TARGET_MS`, `JITTER_MARGIN`
- `net/src/discovery.rs` 143 — `Find`/`Found` and the browser · `LanBrowser`, `FoundHost`
- `net/src/transport.rs` 123 — datagram transport, non-blocking UDP, name resolution · `Transport`, `UdpTransport`, `resolve`
- `net/src/linksim.rs` 259 — seeded in-memory network: latency, jitter, loss, duplication, reorder, broadcast, cuts · `LinkSim`, `LinkParams`, `LinkSimTransport`, `Lcg`
- `net/src/session.rs` 365 — one network thread per session over mpsc channels · `NetSession`, `SessionCore`, `HostCommand` (`Bench`), `ClientCommand`
- `net/src/tests.rs` 13 — virtual-time test root (everything but the UDP smoke test runs on `LinkSim` with fixed seeds)
- `net/src/tests/harness.rs` 283 — a host and clients on one `LinkSim`, stepped 1 ms at a time, each player a frame loop with an `InputPacer` fed the host's slack (no hash reports, so the fell-behind drop is off)
- `net/src/tests/codec.rs` 361 — random pad/bundle/input/message round trips, zstd logs, hostile bytes never panic
- `net/src/tests/reliable.rs` 81 — reliable channel in order under 20% loss, duplication and reorder; RTT settles
- `net/src/tests/session.rs` 741 — handshake accept/reject (version, full, bad name, protocol), mid-round join at tick 900, timeout → `RemoveHuman` in 12-13 s and token reconnect, desync and resync, leave/kick/ban, discovery, the fell-behind drop (and its off switch), benching (out of the bundles, connected, seated again next round)
- `net/src/tests/soak.rs` 148 — host + 4 clients for 3,000 ticks at 40 ± 10 ms and 3% loss, and at 1 ms: identical bundle streams, input conservation, mean queue depth in [0.5, 2.5]; the host's view-lag stamps (host median ≤ 1, guests' 2-5, never past the cap, none at cap 0)
- `net/src/tests/udp.rs` 76 — real UDP loopback through two `NetSession`s for 1 s

## Tests, examples, goldens, data

- `bake/tests/suite/hailfire_skin.rs` 44 — owned PC/Xbox Hailfire full-bake regression and GLB skin shape checks (#179).

- `game/tests/ui_sharp.rs` 755 — serial headless owned-source menu/HUD captures, option-value visibility and treated font labels and loaded-font pointer checks (#114).
- `game/tests/presentation_meshes.rs` 374 — native companion install/rejection, owned stock archive/camera invariance and serial headless world draw binding checks (#177).
- `game/tests/ui_sharp/cutter.rs` 195 — real-content Fusion Cutter model selection, missing-model fallback, and headless both-era captures (#114).
- `game/tests/ui_sharp/playtest.rs` 303 — owned native HUD countdown anchoring, mounted Hailfire art/death-map captures and Graphics limits/reset probes (#50, #114, #128).

- `game/examples/sim_clone_cost.rs` 420 — issue #168: a real baked round (BF2 Geonosis by default, `--bots N` a side, `--warm N` ticks): 1,000 `Sim` clones timed with the bytes one allocates and a per-field split, a clone stepped 300 ticks hash-identically, `step` vs `step_predicted`, a LAN prediction frame (clone + 2 / 8 predicted ticks), which map data the copies still share.
- `game/examples/flyer_drive.rs` 143 — scripted pad flight on a real map with PS2 class numbers; deterministic headless replay.
- `game/tests/flyer.rs` 1067 — original PS2 class extraction/census, flight property/limit decoding, owned bake identity, seeded class-restricted Space Yavin rounds, heavy launcher locks on aircraft, LAAT pilot reticle convergence, and paired LAAT/MAF beam convergence.
- `game/tests/maf.rs` 119 — BF1 MAF rear turret/aimer/barrel matrices against the supplied PS2 node table.
- `engine/ci.sh` runs workspace fmt, all-target clippy `-D warnings`, build, tests and doctests.
  It uses nextest's `ci` profile when installed, otherwise `cargo test`; both select
  `--lib --bins --tests --example arena`. Other examples are compile-checked by clippy
  without linking each as a test binary (WEARC). Run the script for the full CI gate.
  Unit tests sit in each module's
  `mod tests`; `<crate>/tests/` holds integration tests, which skip without `extracted/` or `engine/assets_baked/`.
  Each file directly under a crate's tests dir is its own binary linking the whole engine (~130 MB written per link), so
  `<crate>/tests/suite/main.rs` gathers game's, render's, bake's and mungefs' integration tests as modules of ONE binary each (card WEARY, SSD wear; a
  test id is `suite <file>::<name>`); a new test file goes there with a `mod` line. Beside game's stay the goldens and
  `walkabout_stats` (found by name by gates.py / goldens.sh) and `texture_tier` / `capture_display_ps2` (they set the
  process-wide texture tier).
- `game/tests/suite/bug_checks.rs` 592 — BUGX synthetic corpse targeting, station-service control, hit-chevron fade through respawn and death-region-under-water spawn flow; Suicide menu paths remain uncovered.
- `game/tests/suite/officer_abilities.rs` 237 — disc-based officer class census, secondary activation and deferred hero ability regressions.
- `game/tests/suite/pack_dispenser.rs` 256 — all twenty class variants and eight faction dispensers; real class data, self/friend/enemy touch collection, health/ammo and refill exclusion, plus bot self-deployment/collection for all twenty variants.
- `game/tests/suite/career_class_kills.rs` 473 — UNLK2 real Utapau officer/Wookiee kills and capture, respawn/class switching, whole-battle shot/hit totals, catch-up ticks, autosave/reload and victory accounting; synthetic same-tick dead-shooter credit and damage eligibility/tick deduplication.
- `game/tests/suite/cheat_ammo.rs` 156 — CHEAT2 on BF1's stormtrooper rifle off the disc: infinite ammo (reserve fixed, free reloads), no reloading (clip full, the reserve pays, 275 rounds in one burst), both (nothing drawn) and neither, per tick.
- `game/tests/suite/spawn_lineup_clear.rs` 298 — the class screen's real soldiers stay clear of its panel and the window's edge at each aspect (GPU), its outlines are not measured on opening, and a capture of the real page.
- `game/tests/suite/unlocks_bf1.rs` 179 — UNLK1/UNLK3 on real BF1 Kamino and Yavin: the jet trooper, dark trooper and Wookiee smuggler refuse the class accept at 11 points and spawn at 12; career kills (BF2's and BF1's jet trooper together) halve the cost at 25 and free it at 100.
- `game/tests/suite/normalization.rs` 984 — baked-class coverage, health and damage equality, pinned hit counts and BF2 class-file identity.
- `game/tests/suite/vehicle_normalization.rs` 603 — vehicle, turret and infantry ordnance twins, gun damage and fire cycles, and shared-class isolation.
- `game/tests/suite/turret_damage.rs` 720 — building turrets take the ordnance's damage (playtest 2026-10-28): BF2 Kamino's Minigun Turret with a bot gunner under the EMP launcher, rocket launcher and rifle (the drop by the building scales, direct + blast; destroyed at 0 with the gunner killed), BF2 Hoth's dish and BF1 Kamino / Naboo / Geonosis turrets, and a gunner's own rounds sparing his turret.
- GPU referees: `render/tests/suite/` (one binary, card WEARY), run only by `scripts/gpu_tests.sh` (then `scripts/goldens.sh --check`).
- Goldens: *engine/goldens/maps/*, *engine/goldens/units/* and the HUD / shell / spawn PNGs beside them; referees
  `game/tests/golden_gallery.rs` and the other `golden_*.rs`; drawn by `game/src/gallery.rs`.
  *engine/goldens/walkabout_stats.ron* is per-panel numbers, not a picture: `game/tests/walkabout_stats.rs` renders
  every walkabout at 1/4 and fails the named panel whose mean / σ / flat-grey share moved (`OPENBF_TEST_DROP_TEXTURE`
  in `game/src/viewer/scene.rs` is its test hook); run it by hand, `cargo test -p game --test walkabout_stats -- --ignored`.
- `game/examples/play_census.rs` tries every usable thing on every map with a player's input (spawns, posts, vehicles, pads, stations, doors, round ends, roaming traps, and a bot round's unused objects and non-shot deaths); its header lists the probes.
- Gate tools are examples: `game/examples/round_to_outcome.rs` (the sweep; `scripts/sweep_seeds.py` runs it over N seeds
  and tables finish rate, stuck_max spread and deaths by cause per map, card SWPN;
  no-progress follows foot travel and active ground pilots, excluding flyer/passenger seats and arrived parked walkers (#113); its `recycle_lv` lines, `FLOOR_GRID`
  and `NAV_FLOORS` show a recycle against the routing's own floors, the floors round a spot and every hub's resolved
  floor, card STLVL; its `endgame` line times a round from the tick a side stands clamped at 3 alive or fewer, and
  `TRACE_UNIT` names a rider's vehicle, card STEND; `BOT_SAMPLES` writes every unit at 4 Hz and the shots / hits /
  kills that `scripts/bot_quality.py` turns into bot-quality numbers beside the PS2's `scripts/bot_quality_ps2.json`,
  `sweep_seeds.py --botq`, card BOTM), `game/examples/arena.rs` (one tier per run, or `vs a:b` / `vs all`: a tier per team through `Sim::team_difficulty`, the higher tier's kill share and paired t over seeds, card ARVS),
  `game/examples/walkabout.rs`, `game/examples/water_frames.rs`, `game/examples/leak_census.rs` (the collision
  leak census v2, card LEAK / issue #182: a soldier driven at every wall of every map in 11 modes and every speed
  group, a probe grid of the walkable floors with every stance change, every cutter edge, every vehicle exit and
  spawn node; runs that cross a face or end where the embed oracle says no soldier may be, counted by mechanism and
  grouped into sites; its per-site ratchet `leak_census_accepted.txt`), `game/examples/ordnance_census.rs`
  (the ordnance floor census, card GRFL: 4 grenades on every floor a soldier stands on, the ones that pass it keyed
  by the body crossed; its accepted list `ordnance_census_accepted.txt`), `game/examples/pose_render.rs`
  (the port at a PCSX2 pose, water stepped, no soldier or HUD — `scripts/parity.py`'s PS2 parity score and gate, card PARITY), `game/examples/fx_capture.rs`
  (one particle effect spawned on the ground and rendered over its life from a pose, card FXP2), `game/examples/blackbox_read.rs`
  (the digest of a black box snapshot: the header, the human's last 10 s, the focus unit, blocked bots, events; card BLKB —
  `round_to_outcome` writes one headless with `BLACKBOX_AT` / `BLACKBOX_ON`); census tools beside them (`hover_drive.rs`: one hover driven on a real map; `walker_drive.rs`: a human-driven walker's phases, the speed each settles at, the planted foot's slip and a replay, `--frames` its chase view;
  `turret_ride.rs`: one building turret entered, fired and left; `spawn_node_census.rs`: every post's spawn node on every map against the first leg a bot spawned there plans, before and after card DAGS's rule, against its accepted list `spawn_node_census_accepted.txt`, card SPNC) and in
  `mungefs/examples/`. Replays and hashes: `scripts/sim_gates.sh`.
- `engine/missions/` — 61 ground Conquest RONs from `scripts/gen_missions.py`, including 27 alternate-era missions.
  `engine/assets_baked/` (gitignored) comes from
  `scripts/rebake.sh`; `scripts/scratch_bake.sh` + `scripts/cmp_bake.sh` check it.

- `mungefs/tests/suite/support.rs` 34 — shared LVL/terrain fixture reads and LVL traversal; callers retain their gates, sorting and reference assertions.
- `game/examples/support/ordnance_grid.rs` 70 — bounded finite diagnostic grid parsing and probe limits for the ordnance census · `parse_cell`, `bounds`.
- `game/examples/support/pose_ride_spec.rs` 75 — asset-independent positional `POSE_RIDE` parsing · `RideSpec`, `parse`.
- `game/examples/support/replay_check.rs` 54 — vehicle/turret example replay hash comparison and process-status regression · `check`.

## Where do I change X?
| to change … | start in | also |
|---|---|---|
| weapon fire rate, spread, damage | `core/src/weapon.rs` (`WeaponClass::from_props`) | `bake/src/classes.rs`, `game/src/roster.rs` |
| the muzzle flash (model, size, colour, fade, where on the gun) | `core/src/flash.rs` (`MuzzleFlashLook`), `game/src/roster/looks.rs` (`flash_look`), `game/src/soldier_vis/runtime.rs` (`flash_draws`, `fire_points`) | `bake/src/soldier/output.rs` (`weapon_nodes`), `bake/src/alpha.rs` (`flash_textures`), `manifest/src/lib.rs` (`WeaponNodes`), `render/src/particles.rs` (`ParticleShape::Mesh`), `game/src/fx.rs` (`submit_with`) |
| how a laser bolt looks (ribbons, lengths, colours, the impact remnant) | `core/src/laser.rs` (`LaserLook`), `game/src/roster/looks.rs` (`laser_look`) | `game/src/bolt_vis.rs`, `render/src/bolt.rs`, `render/src/bolt.wgsl`, `render/src/pipelines.rs` |
| BF2's bolt lights on the terrain (the pink wash) | `game/src/bolt_vis.rs` (`omni_lights`), `game/src/bolt_light.rs` (`gather`) | `core/src/laser.rs` (`LaserLook::light`), `render/src/terrain_light.rs`, `render/src/terrain_light.wgsl`, `render/src/frame.rs`, `game/src/viewer/scene.rs` (`install_omniproj`), `bake/src/spec.rs` (`bake omniproj`) |
| soldier speed, stances, energy | `core/src/soldier.rs` (`SoldierConstants::from_props`) | `game/src/classdb.rs` |
| jet and jump packs (fuel, the leap, the hover, the Jedi double jump, the fly-height ceiling; card JETP) | `core/src/soldier/air.rs` (`Soldier::jet_on`, `step_jet`, `fly_ceiling`) | `game/src/roster.rs` (`soldier_constants`, `BF1_JET_BORROW`, `BF1_LEAP_REFILL`), `core/src/sim/step.rs` (`AirEnv`, the cheat), `game/src/mission.rs` (`max_player_fly_height`), `scripts/gen_missions.py`, `analysis/re-jetpack.md` §13 |
| a faction's classes | `game/src/roster.rs` | `game/src/mission.rs` |
| award weapons: the switch rule, the cheat, the damage award; BF1 classes' award slots | `core/src/sim/awards.rs`, `core/src/sim/buffs.rs` (`WAR_HERO`), `game/src/roster/awards.rs` | `core/src/sim/state.rs` (`Cheats::all_awards`), `game/src/roster.rs` (`load_classdb`, `ClassRoster::build`), `game/tests/suite/award_weapons.rs`, `game/tests/data/class_kits.txt`, `analysis/award-weapons.md` |
| slicing: the cutter on an enemy vehicle, slice times, cutter reach | `core/src/sim/repair.rs`, `game/src/vehicle_class.rs` (`slice_time`, `BF1_SLICE_TIMES`) | `game/src/normalize.rs` (`KEYS`: BF1's cutter reach), `game/tests/suite/squad_vehicle_maps.rs`, `game/tests/suite/vehicle_class.rs` |
| soldier health and weapon damage shared by both games' maps (the BF1 rewrite tables) | `game/src/normalize.rs` | `game/src/classdb.rs` (`ClassDb::load`, `ClassDb::load_map`, `ClassDb::disc`), `analysis/gameplay-normalization.md`, `game/tests/suite/normalization.rs` |
| which class a bot or a respawning player takes | `core/src/sim/spawn/runtime.rs` (`ai_class`, `respawn_slot`) | `game/src/roster.rs` |
| a mission's teams, tickets, timing | `scripts/gen_missions.py` → `engine/missions/` | `game/src/mission.rs` |
| post capture, bleed, domination | `core/src/cp.rs` | `core/src/region.rs`, `core/src/sim/round.rs` (`update_cps`) |
| reinforcements, respawn | `core/src/battle.rs` | `core/src/sim/spawn.rs` (`SpawnWaves`), `core/src/sim/spawn/runtime.rs` (`respawn_slot`) |
| one tick's order, a new tick stage | `core/src/sim/step.rs` (`Sim::step`) | the header of `core/src/sim.rs` |
| a bolt's damage, a kill, an environmental death | `core/src/sim/combat.rs` (`resolve_bolt`, `kill_environment`) | `core/src/weapon/ordnance.rs` (`Health`) |
| a class's weapon slots, the two channels, the switch inputs, a thrown grenade (cycle, flight, bounce, stick, fuse, blast) | `game/src/classdb.rs` (`weapon_slots`), `core/src/sim/ordnance.rs`, `core/src/sticky.rs` | `game/src/roster.rs` (`held_slots`), `game/src/roster/weapon_db.rs` (`thrown_weapon_from_db`), `core/src/weapon.rs` (`Thrown`), `core/src/unit.rs` (`HeldWeapon`), `game/src/main/battle.rs` (the HUD's grenade row) |
| pickups: what a class drops, the item's numbers and box, the pool size; the drop, the item, the touch | `game/src/classdb.rs` (`drop_table`), `game/src/roster/items.rs` (`drop_entries`, `item_class_from_db`, `item_pool`), `core/src/sim/pickups.rs` | `core/src/sim/combat.rs` (`unit_killed`, `kill_environment`: the drop; `buff_scale`), `core/src/unit.rs` (`UnitSpec::drops`, `Unit::buffs`), `game/tests/suite/roster.rs` (`drop_tables_are_the_discs`), `game/src/viewer/pickups.rs` (the draw), `game/src/event_sounds.rs` (`PowerupSound`, the landing), `game/src/fx.rs` (the taker's gain effect) |
| health / ammo / vehicle droids (`powerupstation`): the class numbers, the placed stations, the pass | `game/src/roster/items.rs` (`station_class_from_db`, `add_stations`), `core/src/sim/stations.rs` | `game/src/vehicle_pads.rs` (`install` places them), `core/src/sim/pickups.rs` (`give_ammo`), `game/tests/suite/vehicle_pads.rs` (`the_showcase_maps_place_their_droids`), `game/src/event_sounds.rs` (`PowerupSound`, `station_asks`: the chatter), `game/src/sounds.rs` (`station_ambient`), `game/src/fx.rs` (the gain effect) |
| a droid's idle turn and serving moves (the FX-7's arms and socket, the gonk's rock and bob) | `core/src/station_motion.rs`, `game/src/viewer/stations.rs` | `bake/src/turret_rig.rs` (the per-node parts), `core/src/sim/stations.rs` (`StationAnim`, `Station::motion`, rotating collision), `game/src/roster/items.rs` (`station_anim`), `game/src/viewer/scene.rs` (the draws), `game/tests/suite/station_draw.rs` (BF1 Naboo's 15 droids end to end) |
| an explosion's area damage, a vehicle's death blast, a rocket's impact blast | `core/src/sim/blast.rs` (`Sim::explode`) | `core/src/sim/combat.rs` (`bolt_explodes`), `game/src/roster/looks.rs` (`impact_explosion`, `explosion_class`), `core/src/weapon/ordnance.rs` (`ExplosionClass`, `OrdnanceClass::explosion`, `blast_falloff`), `game/src/vehicle_pads.rs` (`blast_setup`), `game/src/vehicle_class.rs` (`blast_sphere`) |
| how a bot aims, moves, fires | `core/src/ai/brain.rs` (dispatch), `core/src/ai/brain/ground.rs` (ground pipeline), `core/src/ai/gunner_foot.rs` (the look sticks and FIRE), `core/src/ai/arsenal.rs` (which weapon, and the grenade), `core/src/ai/mover.rs` (the move sticks, stance, roll, jump) | `core/src/perception.rs`, `core/src/skill.rs`, the constants in `core/src/ai.rs` |
| where a bot walks: its objective, its route leg | `core/src/ai/route/retarget.rs` (`retarget`), `core/src/ai/route.rs` (`plan_leg`; `leg_point`: the PS2's aim along a leg, from the last corner passed) | `core/src/commander.rs`, `core/src/nav.rs` |
| how a bot gets round a wall, a crate, a parked vehicle | `core/src/ai/avoid.rs` (`pick`: the side, the corner, the leave rule, the early turn; `foot_ahead`: a standing vehicle's footprint) | `core/src/ai/steer.rs` (the probes: `wall_ahead`, `floor_ahead`), `core/src/ai/route.rs` (`progress`: a bot going round is not stuck), `core/src/collision/walls/queries.rs` (`wall_sweep`) |
| which posts the AI attacks | `core/src/commander.rs` | `core/src/nav.rs` |
| AI routes, barriers, where a post or a unit is on the graph | `core/src/nav.rs` | `mungefs/src/plan.rs`, `game/src/layout.rs`, `game/tests/suite/locate_ps2.rs` (locate against 1,004 live PS2 path goals, `game/tests/data/locate_ps2.txt`) |
| blocked route groups (`plnp`) | `core/src/route_patch.rs` | `game/src/mission.rs` (`arc_blocks`), `scripts/gen_missions.py` |
| squad orders | `core/src/squad.rs` | `core/src/ai/command.rs`, `game/src/event_sounds.rs` (the player's line), `game/src/announce.rs` (the units' answers through the voice queue, `Commander::orders`), `game/src/squad_vis.rs` (the dev-mode marker), `ui/src/hud_squad.rs` (the D-pad cross in the HUD), `game/src/event_feed.rs` (the cross's state and its count of takers, `EventFeed::squad`), `game/tests/suite/hud_layout.rs` (the cross against three PS2 frames), `game/tests/suite/squad_orders_ps2.rs` (the PS2's scenes on the port) |
| squad vehicle map regressions | `game/tests/suite/squad_vehicle_maps.rs` | Loaded BF1/BF2 ground vehicle calls, retained Hold/Follow, full-seat refusal, pilot release orders and lifecycle cancellation; registered by `game/tests/suite/main.rs`. |
| aim assist | `core/src/aim_assist.rs` | `core/src/sim/input.rs` (`acquire_magnet`, `apply_assist`) |
| the zoom (R3): a weapon's steps, what cancels it, the zoomed turn rate, the shoulder and scope cameras, the zoomed FOV | `core/src/weapon.rs` (`zoom_press`), `core/src/sim/step.rs` (`tick_zoom`), `core/src/unit.rs` (`Zoom`, `camera_section`, `scope_point`) | `game/src/walk.rs` (`step_tick`), `game/src/walk/camera.rs` (`fov_y`) |
| first-person view, camera and arms (cards FPV, FPA): eye camera, FOV ease, toggle, FPM arms and 1st-person weapon | `core/src/unit.rs` (`first_person_view`, `eye_view`, `scope_path`), `core/src/sim/step.rs` (`first_person`) | `game/src/viewpoint.rs` (`Viewpoint`, `ViewToggle`), `game/src/walk/camera.rs` (`eye_camera`, `in_eye_view`, `shows_first_person_arms`), `game/src/first_person.rs` (`Chooser`, `Playback`), `game/src/soldier_vis/first_person.rs` (`FirstPersonVisuals`), `bake/src/fpm.rs`, `manifest/src/fpm.rs`, `analysis/re-first-person.md`, `analysis/re-first-person-arms.md` |
| where a human's shot goes, the chase camera's tilt, the reticle's height | `core/src/unit.rs` (`camera_section`, `ideal_camera`, `aim_ray`, `fire_point`), `core/src/sim/step.rs` (`aim_hit`, `human_shot`) | `game/src/walk/camera.rs` (`WalkSim::camera`), `game/src/walk/camera.rs` (`reticle_y`), `ui/src/hud.rs` (`HudModel::reticle_y`, `reticle_y`), `game/tests/suite/hud_layout.rs`, `analysis/re-aim-assist.md` §10 |
| how a soldier follows the ground (ramps, folds, fall by airtime; per game) | `core/src/soldier.rs` (`Soldier::step`, `resolve_ground`, `GroundRules`) | `core/src/sim/step.rs` (3a': contact after the wall pass), `core/src/sim/state.rs` (`ground_under_n`, `Sim::ground_rules`), `core/src/ai/steer.rs` (`steep_ahead`: too steep to climb = a wall for the AI) |
| walking on models, walls | `core/src/collision/walls/queries.rs` (the wall pass), `core/src/collision/rays.rs` (`ray_down`) | `core/src/sim/state.rs` (`ground_under`), `game/src/collision_layers.rs`, `game/src/collision_fixes.rs` (a hole in a shipped mesh), `game/examples/leak_census.rs` (the check) |
| BF2 doors (triggers, the open clip, the moving box, the drawn door, the sounds; a bot at a door that is opening) | `core/src/door.rs`, `game/src/assets.rs` (`Scene::collision_and_doors`), `game/src/viewer/scene.rs` (`SceneGpu::pose_doors`), `game/src/main/windowed.rs` (`play_event_sounds`) | `bake/src/door.rs`, `core/src/collision/world.rs` (`move_body`), `core/src/sim/doors.rs` (`door_opening`, `opening_leaf_over`), `core/src/ai/steer.rs` (`StopKind::Door`; no steep floor in an opening leaf's box) |
| what a bolt or a line of sight hits | `core/src/collision/rays.rs` (`CollisionWorld::ray`) | `core/src/projectile.rs`, `core/src/perception.rs` |
| the pad mapping | `input/src/lib.rs` (`Mapping`) | `core/src/sim/input.rs` (`PadState`, `buttons`) |
| keyboard + mouse (bindings, pointer lock, mouse look, the view between ticks) | `game/src/kbm.rs`, `core/src/sim/look.rs` | `core/src/sim/input.rs` (`PadState::mx`/`my`, `MOUSE_AIM`), `core/src/soldier.rs` (`mouse_turned`), `game/src/render_blend.rs` (`blend_in_looking`), `game/src/main/windowed/mouse.rs`, `analysis/plan/FEATURE_SET.md` (Platform & meta) |
| where the shot came from (the hit-direction chevrons) | `ui/src/hud_ambush.rs` (the rule, fade, draw) | `game/src/event_feed.rs` (`ambush_edge`: which hits, whose frame), `core/src/sim/combat.rs` / `blast.rs` / `vehicles.rs` (`Event::Hit` / `VehicleHit`'s `dir`), `ui/src/hud.rs` (`HudModel::ambush`), `game/tests/golden_hud.rs` (`hud_ambush.png`), `analysis/re-hud-attacker.md` |
| the event messages (who killed you, posts, orders) and the points + kills pop-up | `game/src/event_feed.rs` (the gate, names, colours, points), `ui/src/hud_tree.rs` (`MultiLine`) | `ui/src/hud.rs` (`HudMessage`, `HudStats`, `feed`), `ui/src/hud_draw.rs` (`multiline`), `bake/src/hud.rs` (`bake_locl`), `mungefs/src/locl.rs`, `manifest/src/hud.rs` (`HudLocl`), `game/src/walk.rs` (`post_keys`), `game/tests/suite/hud_layout.rs` (the PS2-frame checks), `analysis/re-event-messages.md` |
| the end of the round's stats pages (Team / Personal / Career Stats) and the AI's names | `ui/src/stats.rs` (model, buttons), `ui/src/stats_draw.rs` (layout), `game/src/round_stats.rs` (the numbers, awards, pages), `game/src/bot_names.rs` (names), `game/src/unlocks.rs` (the career unlocks' rows) | `game/src/round_end.rs` (`RoundEnd::stats`), `game/src/main/battle.rs` (`stats_pages`), `game/src/main/windowed.rs` (presses, Square), `game/src/event_feed.rs` (`round`, `unit_name`), `game/src/profile.rs` (`Career::points`), `analysis/re-round-end.md` §3.2 |
| the HUD (BF2's tree, drawn) | `ui/src/hud_tree.rs` (elements, events, fades), `ui/src/hud_draw.rs` (layout, anchors) | `ui/src/hud.rs` (`HudModel`, `feed`, the egui lines), `game/src/hud_feed.rs` (`HudView`: art + per-frame run), `render/src/hud.rs` (the pass), `game/src/main/battle.rs` (`hud_model`), `game/src/roster/weapon_db.rs` (`weapon_hud`), `bake/src/glb.rs` (`hud_model_to_glb`: HUD meshes keep COL0), `game/tests/suite/hud_layout.rs` (the PS2-frame check), `game/examples/hud_capture.rs`, `analysis/re-hud.md` |
| the minimap (where a post or unit sits, the backdrop, the wedge) | `ui/src/hud_map.rs` | `game/src/minimap.rs` (the feed: map square, icons, detection), `game/src/main/battle.rs` (`hud_model`, `make_walk`), `game/src/hud_feed.rs` (`map_point`), `game/tests/suite/hud_layout.rs` (the PS2-frame check), `analysis/re-hud-map.md` |
| control prompts' icons (the Button prompts setting, which button a prompt shows, Auto) | `ui/src/input_icons.rs`, `game/src/input_icons.rs` | `input/src/lib.rs` (`family_of`, `ActivePad::deliberate`), `game/src/hud_feed.rs` (`set_icons`, the paint fallback), `bake/src/xbox_icons.rs`, `mungefs/src/texture_xbox.rs`, `game/src/profile.rs` (`input_icons`), `game/tests/golden_shell.rs` (`help_lines_draw_every_icon_set`), `game/tests/prompt_capture.rs` (each set's screens as PNGs, to look at) |
| menus, shell, spawn screen | `ui/src/menu.rs` and `ui/src/pause_draw.rs` (battle pause), `ui/src/shell.rs` + `ui/src/shell_ia.rs` (Instant Action), `ui/src/shell_feel.rs` (clicks, pulse, entrance), `ui/src/spawn.rs`, `ui/src/spawn_draw.rs` (the PS2 screens) | `game/src/main/windowed.rs`, `game/src/pause.rs` (`apply_menu_action`), `game/src/main/battle.rs` (`spawn_model`), `game/src/spawn_page.rs`, `game/src/spawn_backdrop.rs`, `game/src/spawn_preview.rs` (the screens' soldiers), `game/tests/golden_spawn.rs` |
| the sky dome darkened by the Lightning effect (Kamino, BF1 Yavin 2: shell 0 at 153/255) | `game/src/viewer/scene.rs` (`sky_shell_tint`), `manifest/src/environment.rs` (`ManifestLightning::dome_tint`) | `mungefs/src/fx.rs` (`LightningConfig`), `bake/src/map/content.rs` |
| the DomeInfo frame filter (the whole-frame lift of every BF1 map and BF2 TAT2) | `bake/src/lighting.rs` (`filter_from`), `render/src/filter.rs` | `mungefs/src/sky.rs` (`DomeInfo`), `manifest/src/environment.rs` (`ManifestFilter`), `game/src/viewer/look.rs` (`frame_filter_from`), `render/src/frame.rs` |
| fog, sun, ambient, sky | `bake/src/lighting.rs` | `game/src/viewer/look.rs`, `game/src/viewer/scene.rs` (sky shells), `render/src/shader.wgsl` |
| how vertex colour and the local lights blend across a triangle (the PS2's screen-space blend, its guard band, the off switch) | `render/src/affine.rs`, `render/src/shader.wgsl` (`affine_w`, `AFFINE_COLOUR`) | `render/src/frame.rs` (the instance's bit, the frame's guard) |
| how a world model is lit (COL0, prelit, unlit, Light2, `Static()`) | `bake/src/glb.rs` (`light_path`) | `render/src/draw.rs` (`LightPath`), `render/src/shader.wgsl` (`shade_unfogged`), `game/src/assets/mesh.rs` (`light_of`), `bake/src/lighting.rs` |
| BF2's local lights on models (lamps, EntityLights, the command post's light) | `game/src/point_light.rs`, `render/src/point_light.rs` (`gather`), `render/src/shader.wgsl` (`point_sum`, `gs_lit`) | `bake/src/lighting.rs` (`point_lights_from`), `bake/src/entity_light.rs`, `bake/src/glb.rs` (`model_sphere`), `manifest/src/environment.rs` (`ManifestPointLight`), `manifest/src/lib.rs` (`ManifestClassLight`), `mungefs/src/light.rs`, `game/src/viewer/scene.rs` (`DrawCmd::lit`), `game/src/assets.rs` (`CpuMesh::sphere`), `render/src/draw.rs` (`DrawCmd::lit`), `render/src/frame.rs` |
| BF1 vehicle shadow volumes (BF2 draws none) | `mungefs/src/shadow.rs`, `bake/src/shadow.rs`, `manifest/src/shadow.rs` | `game/src/viewer/vehicles.rs`, `render/src/shadow.rs`, `render/src/shadow.wgsl`, `render/src/device.rs` (`Depth24PlusStencil8`), `render/src/frame.rs`; authored sidecars, posed nodes, capped z-fail and one display-space ×0.625 pass |
| Hard directional battle shadows | Existing world draws, material masks, skinned meshes and sun direction | `render/src/character_shadow.rs`, `render/src/sun_shadow.rs`, `render/src/frame/submit.rs`. Screen-resolution character volumes and a scenery depth map share one shadow strength on the opaque world before characters and water draw. The profile's Hard Shadows option applies to live battles. `OPENBF_HARD_SHADOWS=0` selects the previous mode in headless walk replays. |
| the command post's hologram (the beam, the icon, the relation colours, the fade across a capture, the flicker) | `game/src/holo.rs`, `render/src/light_beam.rs` | `render/src/particles.rs` (`ParticleShape::Beam`), `game/src/point_light.rs` (`submit`: the light × I), `game/src/viewer/scene.rs` (`SceneGpu::holo`), `core/src/cp.rs` (the meters) |
| the terrain's texture layers (which, their alphas, UVs, draw order) | `mungefs/src/terrain.rs` (`patch_alpha`), `bake/src/terrain_glb.rs` (`terrain_layers_to_glb`, `layer_uv`) | `game/src/viewer/scene.rs` (`upload_terrain_layer_chunks`), `render/src/draw.rs` (`DrawLayer::TerrainLayer`), `render/src/pipelines.rs`, `render/src/shader.wgsl` (`fs_terrain_layer`), `render/src/frame.rs` (`draw_key`) |
| how the terrain is lit (unlit, COLR × the per-game GS scale) | `bake/src/terrain_glb.rs` (`gs_vertex_byte`), `bake/src/map/content.rs` (`source_game`) | `render/src/draw.rs` (`LightPath::Terrain`), `render/src/shader.wgsl`, `game/src/viewer/scene.rs` |
| the terrain foliage (FOLG layers, `prp_`, path props, fade, grass patches) | `bake/src/foliage.rs`, `mungefs/src/foliage.rs` | `manifest/src/environment.rs` (`ManifestFoliage`, `foliage_bin`, `ManifestGrassClass`), `game/src/viewer/foliage.rs`, `game/src/viewer/grass.rs`, `render/src/grass.rs`, `game/src/viewer/scene.rs`, the leaf patches `bake/src/leafpatch.rs`, `game/src/viewer/leaf.rs`, `render/src/leaf.rs`, `render/src/draw.rs` (`Fade`), `render/src/shader.wgsl` (`fade_alpha`, `far_cull`), `core/src/heightfield.rs` (`normal_at`) |
| a particle effect's data (the `fx__` emitters, per layer) | `mungefs/src/particle.rs`, `bake/src/effects.rs` | `manifest/src/lib.rs` (`FxSet`), `bake/src/map/content.rs` (the effect sheets keep alpha), `scripts/rebake.sh` (side: `bake effects`), `mungefs/tests/suite/fx_lvl.rs` (census + PS2 RAM vector) |
| how a particle effect runs and draws (bursts, the Transformer, the shapes, blends, the sort) | `game/src/fx/emitter.rs`, `game/src/fx/draw.rs` | `game/src/fx.rs` (`Library`, `Fx::submit`), `render/src/particles.rs`, `render/src/bolt.wgsl` (the shared fragment shaders) |
| which effect a hit or a blast spawns (the struck surface, the ordnance's and explosion's names) | `core/src/impact.rs` (`ImpactLook`, `ExplosionLook`), `game/src/fx/ingest.rs` (`Fx::ingest_sim`), `game/src/fx.rs` (`Fx::explode`), `game/src/fx/trail.rs` (the trails) | `core/src/sim/combat.rs` (`push_impact`), `core/src/sim/state/events.rs` (`Event::Impact`), `game/src/roster/looks.rs` (`impact_look`, `explosion_look`), `game/src/vehicle_pads.rs` (`blast_setup`) |
| the water's look | `bake/src/water_glb.rs`, `mungefs/src/fx.rs` | `game/src/viewer/look.rs` (`water_look`, `speckle_look`), `game/src/viewer/scene.rs` (the draws, `SpeckleAnim`), `render/src/draw.rs` (`DrawLayer::Speckle`), `render/src/shader.wgsl` |
| the water's motion | `game/src/water_anim.rs` | `game/tests/suite/water_anim.rs` |
| weather: rain, snow, ash, embers, pollen (the particles, the cells drawn, rain shadows, wind, splashes) | `game/src/weather.rs` | `mungefs/src/fx.rs` (`PrecipitationConfig`, `WindConfig`), `bake/src/map/content.rs`, `manifest/src/environment.rs` (`ManifestPrecipitation`, `ManifestWind`; the `rainshadow…` regions), `render/src/particles.rs` (`ParticleShape::Streaks`), `game/src/main/windowed.rs` (`rain_splashes`, `tracked_velocity`), `game/src/gallery.rs` and `game/examples/pose_render.rs` (a still's weather), `game/tests/suite/weather_ps2.rs` (PS2 RAM vectors) |
| a side vehicle's model, LODs, chunks, collision | `bake/src/vehicle.rs` | `manifest/src/lib.rs` (`VehicleManifest`), `scripts/rebake.sh` (side), `game/src/viewer/vehicles.rs` (drawn in a battle) |
| a vehicle in the sim, its seats and riders | `core/src/vehicle.rs` | `core/src/sim/vehicles.rs`, `core/src/sim/seats.rs` (enter / drive / exit), `game/src/walk.rs` (`vehicle_camera`) |
| how a walker moves (clips, turn, legs) | `core/src/vehicle/walker.rs` | `game/src/vehicle_class/walker.rs`, `bake/src/walker.rs`, `core/src/sim/vehicles.rs` (`tick_walkers`), `game/examples/walker_drive.rs` |
| a building turret drawn turned to its aim (which node turns, the barrels' recoil) | `game/src/viewer/turret_pose.rs` | `bake/src/turret_rig.rs` (the per-node parts, the rig), `manifest/src/lib.rs` (`ManifestTurretRig`), `game/src/vehicle_class.rs` (`SeatSpec`: the node names, `PitchTurnFactor`, `BarrelRecoil`), `game/src/viewer/scene.rs` (the parts' draws), `game/tests/suite/turret_pose.rs` (the PS2's own rows, `game/tests/data/turret_pose_ps2.txt`; the drawn pose against the seat's gun), `game/examples/pose_render.rs` (`POSE_TURRET`) |
| a building turret's gunner drawn or hidden, where he hangs, his seat pose (card VTURG) | `game/src/soldier_vis.rs` (`seat_now`) | `game/src/vehicle_class.rs` (`SeatSpec::gunner_draw`, `PilotPose`), `game/src/viewer/turret_pose.rs` (`GunnerHang`, `nine_pose`), `game/src/animator.rs` (`Animator::seat`), `bake/src/soldier.rs` (`SEAT_CLIPS`), `game/tests/suite/turret_gunner.rs` (the census, the PS2's gunner rows `game/tests/data/turret_gunner_ps2.txt`, the draw end to end), `game/examples/pose_render.rs` (`POSE_GUNNER`) |
| a building turret's two views: third person on the seat's look, R3's zoom (the toggle, BF2's stick zoom, the eye on the aim frame, the class's `FirstPersonFOV`, his building left out of his own view; card VTURZ) | `core/src/sim/guns.rs` (`tick_seat_zoom`, `seat_zoom`, `SeatLook::scope_eye`) | `core/src/vehicle/gun.rs` (`GunState::zoom`, `GunSetup::scope_eye`, `ray_eye`), `core/src/sim/seats.rs` (`ride`: the press), `core/src/sim/vehicles.rs` (`unseat_unit`: the pilot change), `game/src/walk/camera.rs` (`seat_camera`, `zoom_fovs`), `game/src/walk.rs` (`turret_scope_camera`), `game/src/vehicle_class.rs` (`SeatSpec::first_person_fov`), `game/src/viewer/turret_pose.rs` (`hidden_for`, `view_draws`), `game/tests/suite/turret_views.rs` (the camera on the look, the own-view hide against a second view, the PS2's zoomed camera on 8 RAM rows), `game/examples/pose_render.rs` (`POSE_ZOOM`), `analysis/re-turret-draw.md` 4.1 |
| a vehicle's rider drawn or hidden, where he hangs, his seat pose (card VRIDE) | `game/src/soldier_vis.rs` (`rider_now`), `game/src/soldier_vis/runtime.rs` (`step_hover_nines`) | `game/src/vehicle_class.rs` (`RiderHang`, `SeatSpec::animated_pilot_position`), `game/src/vehicle_pads.rs` (`PadBuild::riders`), `game/src/viewer/turret_pose.rs` (`HoverNine`), `game/src/viewer/walker_pose.rs` (`WalkerRig::node_now`), `game/src/viewer/vehicles.rs` (`walker_rigs`), `bake/src/hardpoints.rs` (the bind axes), `bake/src/soldier.rs` (`SEAT_CLIPS`), `game/tests/suite/vehicle_rider.rs` (the census `game/tests/data/vehicle_rider_census.txt`, the PS2's placements, the bike rides `game/tests/data/vehicle_rider_bike_<game>.txt`, the draw end to end) |
| walker close-camera visibility and smooth between-tick animation | `game/src/camera_collide.rs`, `game/src/render_blend/walker.rs` | `game/src/viewer/vehicles.rs` (`visibility_opacity`), `game/src/soldier_vis/runtime.rs` (rider attachment at draw time), `game/tests/walker_close.rs`, `game/tests/walker_nodes.rs` |
| walker riding controls and AI-held armed seats (issue #67 follow-up) | `core/src/sim/look.rs`, `core/src/sim/guns/seat_switch.rs` | `core/src/vehicle/gun.rs` (positive-domain rear yaw and aimer bind frame), `core/src/ai/gunner.rs`, `game/src/vehicle_pads.rs`, `game/src/walk.rs` (main gun camera mount), `game/tests/walker_controls.rs`, `analysis/walker-aim-67.md` |
| walker head/guns aim over the walk pose (issue #67) | `game/src/viewer/walker_aim.rs` | `game/src/vehicle_class/aim.rs`, `game/src/viewer/walker_pose.rs` (`aimed_palette`, `node_now`), `game/src/viewer/vehicles.rs`, `game/src/soldier_vis/runtime.rs` (`walker_fire_frame`), `bake/src/walker.rs` (`restore_atte_cannon_offset`), `game/tests/walker_nodes.rs`, `game/examples/walker_aim.rs`, `analysis/walker-aim-67.md` |
| how a walker is drawn (skin, pose, leg layers) | `game/src/viewer/walker_pose.rs` | `bake/src/walker.rs` (`skin_glb`), `bake/src/vehicle.rs`, `bake/src/glb.rs` (`model_to_glb_joints`), `game/src/viewer/vehicles.rs`, `game/src/assets.rs` (`load_glb_joints`) |
| a seat's gun (weapons, aimer, fire point, the seat switch) | `core/src/vehicle/gun.rs` | `core/src/sim/guns.rs`, `game/src/vehicle_pads.rs` (`seat_gun`), `bake/src/hardpoints.rs` (the fire points) |
| how a bot boards, drives and leaves a vehicle, and fires a seat gun | `core/src/ai/ride.rs`, `core/src/ai/walker_drive.rs` (a walker's sticks), `core/src/ai/gunner.rs`; a building turret: `core/src/ai/man.rs` (card TURR) | `core/src/ai/brain.rs` (the dispatch), `core/src/sim/seats.rs` (`ai_use_pass`, `ride`), `core/src/ai/route.rs` (`mover`) |
| where a team spawns (posts' nodes, a command walker's points, the opening wave) | `core/src/sim/spawn/runtime.rs` (`spawn_points`, `walker_spawn_points`, `pad_walker_spawn_points`, `player_spawn_posts` / `pick_spawn_post`: the human's spawn-map pick) | `game/src/vehicle_class/walker.rs` (`SpawnPointLocation`), `game/src/walk.rs` (`add_posts`, `opening_wave`), `game/src/main/battle.rs` (`spawn_model`), `game/examples/round_to_outcome.rs` (`SPAWN_CENSUS`) |
| vehicle spawn pads (which class, when, the decay) | `core/src/vehicle_pad.rs` | `core/src/sim/vehicles.rs` (`tick_vehicle_pads`), `game/src/vehicle_pads.rs` |
| where a pad's vehicle stands (the pad's ray; a parked flyer's LandedHeight) | `core/src/sim/vehicles.rs` (`tick_vehicle_pads`, `PAD_RAY`) | `game/src/vehicle_class.rs` (`landed_height`), `game/src/vehicle_pads.rs` (`vis_floors`, `install`), `bake/src/vehicle.rs` + `manifest/src/lib.rs` (`ManifestVehicle::vis_min_y`), `game/tests/suite/vehicle_pads.rs` (the class table) |
| a vehicle's class numbers and seats | `game/src/vehicle_class.rs` | `game/src/classdb.rs` (`load_map`), `bake/src/map.rs` (the map's `classes.ron`) |
| texture alpha, cutouts | `bake/src/alpha.rs` | `render/src/shader.wgsl` (`MASK_CUTOFF`) |
| a soldier's alpha (opaque or blended, never tested) | `bake/src/soldier.rs` (`segment_blends`) | `render/src/draw.rs` (`SkinnedDrawCmd::layer`), `render/src/frame.rs` (the skinned opaque draws, `blend_order`) |
| the specular second pass (which segments, its colour, the table, the tex-gen) | `bake/src/spec.rs` | `game/src/viewer/scene.rs` (the world draws, the table, the BF2 near-scene cull), `game/src/soldier_vis.rs` (a side model's: `part_spec`, `with_spec`), `bake/src/skin_glb.rs` (a soldier's `extras.spec_pass`), `render/src/specular.rs`, `render/src/shader.wgsl` (`vs_spec`, `vs_spec_skinned`, `fs_spec`), `render/src/frame.rs` (`draw_key`, the skinned pass after the skinned opaque run, both before the water) |
| a pass's blend or depth state, a new pipeline | `render/src/pipelines.rs` (`finish_init`, `PipelineDesc`) | its field on `Renderer` in `render/src/lib.rs`, its selection in `render/src/frame.rs`, `render/src/shader.wgsl` |
| the order the frame draws in | `render/src/frame.rs` (`render_frame`, `draw_key`, `sort_runs`, `blend_order`, `sort_far_to_near`) | `render/src/draw.rs` (`DrawLayer`) |
| where a sky shell sits, how it composites | `render/src/sky.rs` (`Placement`, `SkyMode`) | `game/src/viewer/scene.rs` (the sky shells), `bake/src/lighting.rs` |
| a geometry drawn as its LOWD past the near scene (card LOD: the model to `NearSceneRange[2]`, the LOWD from `[1]`, one dithered threshold; `OPENBF_LOD=0` = off) | `game/src/viewer/scene.rs` (`upload_scene`), `game/src/viewer/look.rs` (`lod_bands`, `lod_mode`) | `game/src/assets.rs` (`Scene::resolve_lowd`), `render/src/draw.rs` (`LodSwitch`, `instance_cull`, `all_discarded`), `render/src/frame.rs` (the distance drop, `draw_key`'s LOWD rank: card LODP), `render/src/shader.wgsl` (`far_cull`), `render/tests/suite/lod_switch.rs` |
| what the PS2's far scene adds when the switch is off (a LOWD's extra geometry, BF2 UTA1's far wall) | `bake/src/far_lowd.rs` | `manifest/src/lib.rs` (`ManifestGeometry::far`), `game/src/assets.rs` (`Scene::resolve_far`), `game/src/viewer/scene.rs`, `render/src/draw.rs` (`cull_near`) |
| PC / HD textures | `bake/src/tier.rs` | `game/src/assets.rs` |
| soldier animation | `game/src/animator.rs` | `bake/src/soldier.rs`, `bake/src/anim_sets.rs` (the PS2's sets per weapon, baked), `manifest/src/anim_sets.rs` (the file), `game/src/roster.rs` (`class_anim`: a class's family and its weapons' banks), `game/src/animator/aim.rs` (alert, the aim pose), `game/src/soldier_vis.rs` (the weapon in hand picks the set; what makes a soldier alert), `game/src/gallery.rs` (a unit sheet through its set), `mungefs/src/sanm.rs` |
| sounds | `bake/src/sounds.rs` | `game/src/sounds.rs`, `game/src/event_sounds.rs` (which event starts which sound), `game/src/ambience.rs` (the world's ambience streams and loops), `audio/src/lib.rs`, `scripts/sound_bake_check.py` (every baked take against ffmpeg's decode of the disc) |
| a unit's hurt and death cries (card UCRY: a surviving hit over 2 % of the health left, the kill; the class's `HurtSound` / `DeathSound`; one voice per unit) | `game/src/event_sounds.rs` (`hurts`, `cries`) | `core/src/sim/state/events.rs` (`Event::Hit::health_left`), `game/src/sounds/playback.rs` (`cry`, `cries`, `play_cries`), `game/src/roster.rs` (`sound_key`), `game/src/walk.rs` (`Cries`), `audio/src/lib.rs` (`Shot`), `game/src/main/windowed.rs` (`play_event_sounds`), `game/tests/suite/unit_voice.rs` (the rule, the victim's class, every showcase class's voice and take), `analysis/re-unit-chatter.md` 2.7, 3.6 |
| BF1's combat calls (card UCALL: "there he is" at the tracker's take, "grenade!" from the first AI soldier within 7.5 m of a live grenade once a second, "heard something" when hearing turns a bot; the class's `AcquiredTargetSound` / `FleeSound` / `HeardEnemySound` on the voice queue; never hide / approach / predamage) | `core/src/sim/step.rs` (the write-back's `Event::Call`, `grenade_calls`), `game/src/announce.rs` (`Commander::calls`, `gate_calls`) | `core/src/perception.rs` (`choose_target` returns the take), `core/src/ai/brain/ground.rs` (`NavTick::acquired`, `heard_turn`), `core/src/sim/state/events.rs` (`Call`), `core/src/sim/state.rs` (`GRENADE_WARN_DELAY`), `game/src/sounds/playback.rs` (`ask_line`), `game/src/walk.rs` (`Cries::call`), `game/src/roster.rs`, the take locks (`mungefs/src/sound_props.rs` `take_lock`, `bake/src/sounds.rs` `take_locks`, `manifest` `SoundProp::take_locks`), `game/src/event_sounds.rs` (`SoundLog::voice`: SOUND_LOG's `call` / `voice` rows), `game/tests/suite/unit_calls.rs` (every fielded BF1 class's own voice, the Gungans'), `analysis/re-unit-chatter.md` 1, 2 |
| BF1's AI squad talk and the low-health voice (card UTALK: a trooper's "follow me" (0.3) as it sets out for its post and "move out" as it arrives; a ground pilot whose pickup wait starts or whose first route or subsequent reached-post command-walker route sets out calls for a gunner (0.3, independently of ground gun-seat capacity/armament; WGCAL/WGOUT/WGSEAT), while other vehicles retain entry timing and every friendly AI on foot within 30 m answers "yes"; GBOARD/WGORD give ground receivers the called vehicle at their next think with existing claim arbitration and retain prior Hold/Follow commands; `LowHealthSound` under `LowHealthThreshold`, the Gungans' 1.1) | `core/src/sim/step.rs` (the write-back's follow / move out), `core/src/sim/seats.rs` (`need_gunner_call`), `game/src/announce.rs` (`Commander::calls`, `gate_calls`) | `core/src/ai/brain/ground.rs` (`NavTick::trooper`), `core/src/sim/state/events.rs` (`Call`), `core/src/sim/state.rs` (`FOLLOW_CHANCE`, `NEED_GUNNER_CHANCE`), `core/src/announcer.rs` (`Line::speaker`, `VoiceQueue::holds` / `release`), `game/src/roster.rs` (`cries`), `game/src/walk.rs` (`Cries`, `LOW_HEALTH_THRESHOLD`), `game/src/sounds.rs` (`streamed`), `game/tests/suite/unit_calls.rs`, `analysis/re-squad-orders.md` 5, `analysis/re-unit-chatter.md` 2.8 |
| BF2's unit voice (card UVO2: the class's `VOSound` lines picked by event and context, said only by a unit within 50 m of the event's subject - the player when none is named; AcquiredTarget at the tracker's take, FriendlyFire, Grenade, KillingSpree4 / 8 for a human's kills, Nearby Friendly / Enemy Slaughter; BF2 steps past a locked take) | `game/src/vo.rs` | `game/src/announce.rs` (`Commander::calls`, `vo_body`, `gate_calls`), `core/src/sim/step.rs` (the tracker's take and the grenade warning on BF2 too), `core/src/sim/state/events.rs` (`Call::Vo`), `game/src/roster.rs` (`cries`: `vo`), `game/src/walk.rs` (`Cries::vo`), `game/src/sounds/playback.rs` (`ask_line_with`), `game/tests/suite/unit_vo.rs` (every fielded BF2 showcase class's lines and unit type against the disc census, the pick by unit type, a take for each; each army's line for an enemy hero it sees, playtest C2), `analysis/re-unit-chatter.md` 3, 5 |
| which sub-level's definition of a sound a battle plays (the era of a commander's line) | `game/src/sounds.rs` (`map_prop`, `find_named`), `game/src/foley.rs` (`sublevels`, `foreign_armies`) | `scripts/gen_missions.py` + `game/src/mission.rs` (`sound`), `bake/src/sounds.rs` (`level`), `game/tests/suite/sound_sublevels.rs` |
| vehicle engine loops (which record, on / off, what feeds the graphs) | `mungefs/src/sound_props.rs`, `bake/src/sounds.rs` (`engines`) | `game/src/engine_sound.rs`, `game/src/sounds.rs` (`loop_voices`), `game/src/main/windowed.rs` (`play_event_sounds`) |
| footsteps and stance sounds (which row, which surface, when a step starts, who steps) | `mungefs/src/foley.rs`, `bake/src/foley.rs` | `game/src/foley.rs`, `game/src/main/windowed.rs` (`play_event_sounds`) |
| the battle's music (which Music, when, fades and gaps, the streamed take) | `core/src/music.rs` | `game/src/music.rs`, `game/src/sounds.rs` (`music`), `audio/src/stream.rs`, `game/src/mission.rs` (`MusicCalls`), `scripts/gen_missions.py`, `mungefs/src/sound_props.rs` (`find_music`), `game/src/main/windowed.rs` |
| the commander's voice-overs (which line, when, the voice queue) | `core/src/announcer.rs` | `game/src/announce.rs`, `game/src/layout.rs` (`CommandPostDef::vo`), `game/src/mission.rs` (`VoiceDef`), `scripts/gen_missions.py`, `game/tests/suite/announcer_ps2.rs` |
| the BF2 HUD's data (layouts, fonts, the extra sheets) | `bake/src/hud.rs` | `mungefs/src/hud.rs` (record names), `mungefs/src/font.rs`, `manifest/src/hud.rs`, `analysis/re-hud.md` |
| a manifest field | `manifest/src/lib.rs` | its writer and reader; rebake every manifest group |
| a new disc chunk | a new `mungefs` module | a `bake` module |
| a new bake group | `bake/src/main.rs` | an `if want <group>` block in `scripts/rebake.sh` and its name in `REBAKE_GROUPS` there |
| a CLI or `OPENBF_*` flag | `game/src/main.rs` | — |
| the capture icon (the post he stands in, on the HUD) | `game/src/capture_feed.rs` (the rule) | `ui/src/hud_capture.rs` (the draw), `core/src/sim/round.rs` (`Sim::cp_inside`, `counts_in_cp`: one rule with the capture tick), `game/src/main/battle.rs` (`hud_model`), `game/tests/capture_display_ps2.rs` (the PS2's rows; the frame box on screen), `analysis/re-capture-display.md` |
| what a playtest snapshot holds, when it is written | `game/src/blackbox.rs` (the rings, the file, the sound rows' digest), `game/src/unit_probe.rs` (a unit's row), `game/src/sounds.rs` (`handed`: the sound rows) | `game/src/main/windowed.rs` (F9, quit, the alarm), `game/examples/blackbox_read.rs` (the digest), `game/examples/round_to_outcome.rs` (`HeadlessBox`), root `CLAUDE.md` |
| a golden's framing | `game/src/gallery.rs` | `game/src/viewer/camera.rs` (`GOLDEN_CAM`), `scripts/goldens.sh` |
| what the sim hash covers | `core/src/sim/state/hash.rs` (`Sim::hash`) | a declared [SWEEP] re-baseline |
| what the static gameplay digest covers (LAN load check) | `core/src/sim/state/digest.rs` (`Sim::static_digest_groups`) | `core/src/digest.rs`, `core/src/collision/world.rs` / `shape.rs` / `core/src/nav.rs` (`feed_digest`) |
| a human joining or leaving mid-round, per-slot cheats | `core/src/sim/spawn/humans.rs`, `core/src/sim/state.rs` (`cheats_for_slot`) | `core/src/sim/spawn/runtime.rs` (`vacate_player_slot`, `open_spawn_screens`), `core/src/sim/population.rs` |

- `game/src/fx/ripple.rs` 470 — flat-water ripples: the PS2's 100-record pool (kept while a camera is within 120 m and the ripple lives), spawned by velocity-shaped soldier wakes (2 s, 0.25 m), bolt water hits (1.5 s, 0.01 m) and water blasts (3 + s, s = min(0.4, R/2)), drawn as the 21-column three-strip `FXrippl1` ring lit from the manifest's water colour and sun; the splash bob lift · `Water`, `Look`, `ring`, `Fx::set_water`, `Fx::ripples`; `analysis/re-fx.md` §15; referees the module tests and `game/tests/suite/water_fx.rs` (KAS1 mask and GPU frame).
- `game/src/fx/trail.rs` 733 — per-projectile trail identities, survivor matching and independent retirement · Rounds, Fx::follow_rounds; repeated collinear shots stay distinct.
- `game/src/fx/jet.rs` 159 — A jet soldier's `JetEffect` (card JETP2, `analysis/re-jetpack.md` §8): spawned once when he is in a jet stance and has none running, riding him
- `game/src/fx/tests/jet.rs` 225 — Card JETP2: a soldier in a jet stance carries his class's `JetEffect`; it stops when the jet ends or he dies, and a new jet spawns a new one.
- `core/src/mine.rs` 195 — placed-explosive class data, detonation causes, flight/attachment state and replay serialization; the half-step fall and friction rebound thrown items share · MineClass, Detonation, Mine, fall, rebound.
- `core/src/sim/mines.rs` 482 — placed-explosive launch, limits, damage, flight, arming, proximity/contact/timer triggers and remote input; the throw origin, oldest-beyond-the-limit, item sweep, item damage and `damage_item` shared with droids and auto-turrets.
- `core/src/sim/mines/tests.rs` 390 — placed-explosive gameplay, damage, attachment and input regression tests.
- `game/src/roster/mines.rs` 18 — mine entity and trigger/expiry/destroyed explosion resolution through baked class chains.
- `core/src/remote.rs` 506 — the remote droid's class data, launcher, destruct (salvo / burst), flight step, drain and replay state · DroidClass, RemoteWeapon, Destruct, Salvo, Droid, StrikeRun; `analysis/re-remote-droid.md`.
- `core/src/remote/tests.rs` 183 — droid class parsing, hover, steering, drain and salvo geometry tests.
- `core/src/sim/remotes.rs` 682 — droid launch, control routing and hand-back (exit or a weapon switch forward), flight over the world, blaster, destruct, damage, salvo runs and the bot's droid pad; `free_shots`, the ownerless-gun bolts the auto-turret fires too, and `is_item_gun`, which keeps their draw off the owner's hand.
- `core/src/sim/remotes/tests.rs` 1377 — remote droid control, expiry, combat, destruct, bot, weapon-switch hand-back, bots shooting droids (and not friendly, hidden, lost or destroyed ones; seated gunners), yaw wrap, shared item weapons and replay regression tests.
- `game/src/roster/remotes.rs` 177 — the remote weapon's droid, blaster and destruct (salvo shell or burst) resolution through baked class chains.
- `core/src/autoturret.rs` 322 — the BF2 sniper's portable auto-turret: class data with the portableturret constructor defaults, fall / land / bounce, lifetime, the hover-stick aim turn and replay state · TurretBody, TurretClass, Turret, TurretEnd, Aim; `analysis/re-portable-turret.md`.
- `core/src/autoturret/tests.rs` 99 — turret class parsing, lifetime, landing / bounce and turn-law tests.
- `core/src/sim/tow.rs` 622 — Mounted harpoon flight, posed latch, world-space wrap tangents, post-wrap damage and fall pose · `TowCable`, `TowFall`.
- `core/src/sim/tow/tests.rs` 598 — Cable geometry, wrap tangents and order, release, and post-wrap damage fixtures.
- `core/src/sim/turrets.rs` 335 — turret throw and MaxItems replacement, fall over the world, the stationary controller's target choice, aim and fire, and its end and explosion.
- `core/src/sim/turrets/tests.rs` 582 — auto-turret deploy, range, kill credit, BuildingScale damage, expiry, replacement, the bot cluster rule, a long bot fight and replay regression tests.
- `game/src/roster/turrets.rs` 40 — the auto-turret dispenser's turret entity, gun and explosion resolution through baked class chains.
- `core/src/cloak.rs` 111 — Bothan cloak properties, concealment curve, byte visibility and deterministic state.
- `core/src/sim/cloaks.rs` 114 — cloak activation, shared energy, drain, fade, flicker and lifecycle cleanup; behavioral tests in `core/src/sim/cloaks/tests.rs` cover perception memory and portable-turret visibility integration.
- `core/src/sim/cloaks/tests.rs` 353 — cloak activation, drain, reveal, flicker, perception and turret-visibility tests.
- `game/tests/suite/cloaking.rs` 87 — inherited ordinary-class cloak census and activation against the local disc bake.
- `core/src/guided.rs` 257 — award rocket class, quaternion flight, energy/boost, distinct end reasons and replay state; separate from recon-droid hover movement.
- `core/src/sim/guided.rs` 506 — guided launch, player/bot control routing, swept collision, detonation and control return; behavioral tests in `core/src/sim/guided/tests.rs`.
- `core/src/sim/droid_death.rs` 104 — The droid's chunk death (card DROIDDEATH, `analysis/re-droid-death.md` [V]): a CIS soldier droid that dies bursts 6 times in 10 - its class's
- `core/src/sim/droid_death/tests.rs` 334 — Card DROIDDEATH's referees (`analysis/re-droid-death.md`): the death roll's 6 in 10 with no damage threshold, the push roll's mark, the burst
- `core/src/sim/guided/tests.rs` 525 — guided launch, control, collision, detonation and hand-back tests.
- `game/tests/suite/guided_rockets.rs` 448 — all 14 inherited guided launchers, award gating, camera/interpolation restoration, smooth mouse/controller turning at 60/75/144 Hz and all-side/map-local equipment census.
- `game/tests/suite/award_weapons.rs` 618 — award weapons on both games' baked classes: BF2's advantage per medal, BF1 award slots and looks, the cheat on a BF1 kit in the sim (150 a round x 1.5), the beam, and the Heavy Blast Cannon's numbers and medal gate.

- `game/src/fx/chunks.rs` 1366 — cosmetic droid, vehicle and frigate chunk launch, bounded pool, floor contacts and the space-round life.
- `bake/src/attached_effects.rs` 149 — ordered AttachEffect replay and baked hardpoint frames/repeat bounds.
- `game/src/fx/props.rs` 415 — static prop effect frames and optional repeat timers, presentation only.
- `render/src/bloom.rs` 319 — selective BF2 pre-clamp emissive gather and authored blur · `Bloom`
- `render/src/bloom.wgsl` 65 — threshold, five-tap blur and display-space composite · bloom fragment entry points
- `render/src/falling.rs` 484 — airborne leaf pool, flutter/tumble, visibility retirement and world quads · `LeafEmitter`


## PR #77 effect modules and referees

- `mungefs/src/lightbeam.rs` 267 — LightBeam config parsing and defensive numeric defaults · `LightBeamConfig`.
- `mungefs/src/shadow.rs` 292 — `shdw` closed half-edge meshes, PS2 and Xbox/PC layouts · `ShadowPiece`, `is_skinned`; `analysis/re-vehicle-shadow.md` §9.
- `game/src/forest.rs` 105 — scene bird configuration and read-only simulation actor snapshots · `configure`, `submit_actors`.
- `game/src/fx/chunks/tests.rs` 958 — chunk launch, inertia, contacts, lifetime, pool and real-data regressions.
- `render/src/falling/birds.rs` 313 — bounded anchor bird pool, motion, atlas wings and lifecycle · `ForestBirdType`.
- `render/src/falling/ground.rs` 294 — terrain gusts and actor contact impulses · `LeafActor`.
- `render/tests/suite/particle_blend.rs` 443 — GPU referees for display-byte blending, masked scene blur and leaf/bird cutouts.

- `bake/src/droid_chunks.rs` 621 — disc-derived SBD sections, five Magnaguard mesh cuts and collision spheres; every droid chunk model (the battle droid's too) with its sheets renamed `openbf_droid_*` so no living soldier sheet is replaced · `bake`, `manifest::DroidChunkManifest`; guard: `bake/tests/suite/side_steps.rs` 197 (no `rebake.sh side` step rewrites or shadows another's file).
- `game/examples/droid_chunks.rs` 104 — offscreen paired droid deaths through the normal class, event, soldier and effect render paths.
## BF2 hero modules

- `bake/src/combo.rs` 582 — strict raw PS2 combo config decoding, documented gameplay output corrections and all-disc keyword/clip closure.
- `bake/src/combo/compatibility.rs` 91 — one-field Vader terminal target correction; raw-reader evidence, valid recovery states and other programs remain unchanged.
- `bake/src/heroes.rs` 233 — complete BF2 hero dependency and model bake entry point.
- `core/src/ai/fix/tests.rs` 331 — repair-target selection referees and focused hero regression fixtures.
- `core/src/ai/melee.rs` 207 — native melee close-mode inputs and fair navigation probes.
- `core/src/combo/conditions.rs` 331 — packed combo conditions and transition selection.
- `core/src/combo/output.rs` 351 — authored animation, damage-window, block and movement outputs.
- `core/src/combo/tests.rs` 506 — focused hero regression fixtures.
- `core/src/combo.rs` 407 — deterministic authored combo states, transitions, input events and timing.
- `core/src/hero_weapon.rs` 757 — BF2 Force, blade, combo and throw configuration and future state hashes.
- `core/src/sim/force/choke_review/tests.rs` 60 — focused hero regression fixtures.
- `core/src/sim/force/tests.rs` 492 — focused hero regression fixtures.
- `core/src/sim/force.rs` 490 — Force contacts, held choke, ordinary damage effects and input locks.
- `core/src/sim/heroes/tests.rs` 489 — focused hero regression fixtures.
- `core/src/sim/heroes.rs` 698 — BF2 hero eligibility, offers, replacement, cooldown and kill healing.
- `core/src/sim/saber/deflect.rs` 221 — native block payment, incoming arc and projectile redirection.
- `core/src/sim/saber/hits.rs` 254 — posed blade contacts and per-attack damage delivery.
- `core/src/sim/saber/tests.rs` 525 — focused hero regression fixtures.
- `core/src/sim/saber.rs` 278 — authored saber input and movement consumer.
- `core/src/sim/saber_throw/tests.rs` 418 — focused hero regression fixtures.
- `core/src/sim/saber_throw.rs` 429 — primary-attachment saber flight, rotating contacts and return.
- `core/src/unit/melee.rs` 146 — expanded native hurt-primitive blade query.
- `game/src/animator/combo_pose.rs` 202 — authored saber and offhand poses over real hero rigs.
- `game/src/cloth/tests.rs` 231 — focused hero regression fixtures.
- `game/src/cloth.rs` 348 — hero cloth pins, constraints and collision simulation.
- `game/src/fx/force/lightning.rs` 142 — authored LightningBolt strip construction.
- `game/src/fx/force/tests.rs` 186 — focused hero regression fixtures.
- `game/src/fx/force.rs` 428 — Force visual lifecycle and authored ordnance-effect lookup.
- `game/src/hero_blades/tests.rs` 279 — focused hero regression fixtures.
- `game/src/hero_blades.rs` 564 — real posed blade tracks and deterministic integer-frame input bake.
- `game/src/heroes.rs` 324 — mission hero roster installation with BF1 identities and BF2 playable kits; authoritative tick score feed.
- `game/src/soldier_vis/cast.rs` 314 — actual offhand cast animation selection.
- `game/src/soldier_vis/cloth.rs` 186 — live hero cape meshes and scene lighting.
- `game/src/soldier_vis/saber.rs` 322 — authored saber hilts, edges, trails and thrown attachment rendering.
- `game/src/sounds/hero.rs` 199 — saber visibility and flight-loop audio properties.
- `manifest/src/cloth.rs` 41 — optional raw cloth simulation companion schema.
- `manifest/src/combo.rs` 159 — typed combo keywords and recursive authored config schema.
- `manifest/src/shadow.rs` 9 — the render-only shadow sidecar's row · `ShadowPiece`.

## BF2 hero follow-up modules

- `bake/src/combo/hostile.rs` 94 — Focused regression fixtures.
- `bake/src/combo/validate.rs` 188 — Hero data and runtime helpers.
- `core/src/combo/input/tests.rs` 57 — Hero data and runtime helpers.
- `core/src/combo/input.rs` 145 — Native eight-event input history, B2 0033f908/0033fb80/0033fe38.
- `core/src/combo/tests/packed.rs` 148 — Focused regression fixtures.
- `core/src/combo/tests/reference.rs` 159 — Focused regression fixtures.
- `core/src/combo/thrust.rs` 168 — Retained-input rotation in FUN_0033f600, with its literal 45-degree caps.
- `core/src/combo/timing.rs` 38 — EE single-precision arithmetic rounds finite timing operations toward zero.
- `core/src/hero_weapon/cache/tests.rs` 95 — Hero data and runtime helpers.
- `core/src/hero_weapon/checked.rs` 13 — Hero data and runtime helpers.
- `core/src/hero_weapon/deflect.rs` 140 — Native block pose lifecycle and the cached 0.1-second attachment pose.
- `core/src/hero_weapon/tests/hostile.rs` 220 — Focused regression fixtures.
- `core/src/sim/force/choke.rs` 253 — The PS2 Ray area is a bounded angular slab, with retained Hold targets.
- `core/src/sim/force/choke_tests.rs` 238 — Native angular slab and no late acquisition controls.
- `core/src/sim/force/rate.rs` 156 — The area weapon overrides the soldier's ordinary energy recovery rate.
- `core/src/sim/hero_bodies.rs` 176 — Physical hero queries include the native exposed-rider collision type.
- `core/src/sim/heroes/tests/spawn.rs` 356 — Focused regression fixtures.
- `core/src/sim/saber/deflect/selection.rs` 96 — Direction buckets and fallback masks in FUN_003074a8.
- `core/src/sim/saber/movement.rs` 218 — Native gravity/target latch before the soldier's ordinary integration.
- `core/src/sim/saber/tests/alignment.rs` 105 — Focused regression fixtures.
- `core/src/sim/saber/tests/deflect.rs` 256 — Focused regression fixtures.
- `core/src/sim/saber/tests/interruption.rs` 175 — Focused regression fixtures.
- `core/src/sim/saber/tests/riders.rs` 37 — Physical contacts distinguish exposed riders from enclosed crews.
- `core/src/sim/saber/tests/targets.rs` 298 — Physical contacts use the same blade queries for either controller.
- `core/src/sim/saber_throw/tests/reference.rs` 96 — Optional original-content referee. The private fixture is not distributed.
- `core/src/sim/saber_throw/tests/targets.rs` 121 — Static station bodies and dynamic vehicle hulls share the flight query.
- `game/tests/suite/coruscant_turret_contact.rs` — Optional retained-scene witness: stock Maul at the reported pose damages the bound Coruscant minigun through its authored map bodies; requires CORUSCANT_TURRET_ASSETS.
- `core/src/soldier/tests/motion.rs` 101 — The weapon callback supplies desired movement before ordinary integration.
- `game/src/animator/offhand_pose.rs` 48 — A melee set's named offhand action over the ordinary movement pose.
- `game/src/hero_blades/throw_bind.rs` 99 — Melee-throw construction samples ThrowAnimation at InitialSalvoDelay.
- `game/src/hero_riders.rs` 317 — Deterministic collision frames for exposed seats and authored walker tow primitives from the baked rig.
- `game/src/sim_pose.rs` 54 — Portable pose sampling for collision/setup inputs; drawing keeps its own sampler.
- `game/src/soldier_vis/saber/tests.rs` 78 — Hero data and runtime helpers.
- `game/src/soldier_vis/saber_trail/history/tests.rs` 96 — Hero data and runtime helpers.
- `game/src/soldier_vis/saber_trail/history.rs` 190 — Native eight-sample origin/direction history (B2 45c6f0/45c940),.
- `game/src/soldier_vis/saber_trail.rs` 104 — Saber trails keep actual posed world frames rather than resampling a.
- `render/src/particles/trail.rs` 127 — The native saber trail has a colored sweep between origin and tip,.

### Additional BF2 hero modules

- `bake/src/combo/loads.rs` 98 — Native ReadDataFile requests identify hashed children of lvl_, not classes.
- `bake/src/combo/scope.rs` 97 — Retain SCOP presence after the shared value decoder. This is combo-local;
- `game/src/animator/custom/tests.rs` 242 — Focused BF2 hero regression coverage.
- `game/src/animator/custom.rs` 284 — BF2's shared custom-animation descriptors. The first actual SCOP locks a
- `game/src/hero_blades/physical.rs` 99 — Validation at the boundary where baked figure data becomes gameplay input.
- `game/src/hero_blades/root_speed.rs` 62 — BF2 282700 measures the first half, then caches signed15-bit cm/s.
- `game/src/hero_blades/tests/boundary.rs` 483 — Focused BF2 hero regression coverage.
- `game/src/soldier_vis/saber/tests/flight.rs` 293 — Focused BF2 hero regression coverage.
- `game/src/soldier_vis/saber/tests/visibility.rs` 142 — CPU trail/audio visibility counts at the eighth blade and malformed ninth-edge guard.
- `game/src/soldier_vis/tests/combo_aim.rs` 142 — Focused BF2 hero regression coverage.
- `game/src/soldier_vis/tests/hero_behavior.rs` 436 — hero contact and pose regressions on real maps.
- `game/src/spawn_page/tests/heroes.rs` 126 — Focused BF2 hero regression coverage.

### Additional BF2 hero modules

- `bake/src/sounds/repairs.rs` 70 — Explicit PS2 data repair: TAN omits three female-voice aliases that TAT
- `core/src/sim/heroes/tests/drain.rs` 325 — Focused BF2 hero regression coverage.

- `game/src/viewer/droidekas/preview.rs` 63 Deployed droideka idle skin for the spawn carousel.
- `game/src/viewer/droidekas/aim.rs` 213 Authored gun-subtree pitch, muzzle palette and native-mesh controls.
- `game/src/bolt_vis/shots.rs` 251 Native shot provenance and bounded legacy shot association.
- `core/src/unit/tests/audit.rs` 117 Aim-history hashing and human/proxy continuation regressions.
- `bake/tests/suite/sound_repairs.rs` 114 — Original PS2 Tantive alias and byte/PCM controls.
- `core/src/sim/guns/seat_switch.rs` 106 — seat cycling in either direction, friendly AI takeover and reseating without a new bail/RNG draw.
- `game/tests/walker_controls.rs` 260 — actual Geonosis pilot yaw/body following, both AI-held gun seats, their weapons, rear bind direction/arc and main gunner camera origin.
- `game/examples/support/walker_battle.rs` 131 — shared local Geonosis battle fixture for walker evidence examples and integration tests.

### Non-hero ordnance modules (missiles, emitters, beams, fat rays, tracers)

- `core/src/emitter.rs` 481 — the emitter ordnance query law: one instant cone-and-chain hit per shot.
- `core/src/missile.rs` 603 — missile class data, flight law and lock target.
- `core/src/sim/beam.rs` 322 — beam ordnance: a held ray cast as a per-tick round, retaining each pilot barrel's convergence; `fly_bolts` (a lagged shooter's beam sweeps the volumes he saw, `sim::lag_comp`); a PassThrough beam's chain through what it strikes on a ground round (`Sim::pierce_beam`, `Sim::beam_pierces`).
- `core/src/sim/beam/tests.rs` 251 — beam scene tests, a lagged beam, PassThrough through soldiers and a hull, a wall, space.
- `core/src/sim/lag_comp.rs` 186 — issue #168 lag compensation (`LAN_MULTIPLAYER.md` §6): the hit-volume history of the last 8 step ends (cloned, not hashed), each unit's view lag this tick (players only), a lagged straight bolt's first ticks swept through the volumes its shooter saw, a lagged beam's volumes · `HitHistory`, `VIEW_LAG_CAP`, `Sim::view_lag_of`
- `core/src/sim/lag_comp/tests.rs` 240 — a view_lag 3 shot hits a strafing human where he was and view_lag 0 misses; a lagged shot hits a target just behind cover (the trade-off); a moving hull met where it stood; bots never have a lag; the cap; no lag keeps the hash.
- `core/src/sim/burn.rs` 47 — an emitter's ignite and burn effects, over the one `hero_weapon::Burn`.
- `core/src/sim/burn/tests.rs` 229 — emitter burn scene tests.
- `core/src/sim/emitter.rs` 754 — emitter shots: gather, query, damage, push and arc events.
- `core/src/sim/fatray.rs` 83 — fat ray ordnance damage along a wide sweep.
- `core/src/sim/fatray/tests.rs` 168 — fat ray scene tests.
- `core/src/sim/missiles.rs` 197 — missile steering step (to the target's point, or the weak part a round was sent at) and the launcher dwell lock.
- `core/src/sim/missiles/tests.rs` 677 — missile homing, expiry and dwell lock scene tests.
- `core/src/sim/ordnance/tracers.rs` 311 — BF2 secondary ordnance: the periodic round beside the primary.
- `core/src/sim/saber/tests/contact.rs` 107 — hand blade contact effects and sounds.
- `core/src/sim/saber/tests/turning.rs` 183 — a human hero turns during an attack; bots keep the lock.
- `core/src/sim/saber_throw/tests/collision.rs` 412 — thrown saber stops and returns on collision.
- `core/src/weapon/beam.rs` 71 — beam ordnance class data.
- `core/src/weapon/emitter.rs` 254 — emitter ordnance class data.
- `core/src/weapon/fatray.rs` 72 — fat ray ordnance class data.
- `core/src/weapon/test_props.rs` 17 — property list fixture for the weapon class tests.
- `game/src/event_sounds/ordnance.rs` 295 — the flight hum of ordnance in the air, doppler pitched.
- `game/src/fx/arc.rs` 528 — emitter lightning arcs between a shot's links.
- `game/src/fx/flame.rs` 110 — burn effects on a burning unit's bones and flame shots.
- `game/src/fx/flame/tests.rs` 127 — burn effect and flame shot tests.
- `game/src/fx/tests.rs` 946 — particle effect behaviour tests.
- `game/src/roster/secondary_tests.rs` 118 — secondary ordnance roster tests against the BF2 class bake.

- `game/src/fx/turret.rs` 53 — portable turret damage-band effects and lifecycle · `Fx::follow_turrets`.
- `game/src/fx/tests/turret.rs` 106 — PS2 portable turret bands and headless GPU emitter lifecycle regression.
- `game/src/fx/vehicle_damage.rs` 198 — capital ship and flyer damage-band visual effects, threshold emitters and transform tracking · `Fx::follow_vehicle_damage`.

- `game/src/holo/build.rs` 176 — build-pad hologram state, cutter-carrier visibility and regression tests.

### Bot jet control and BF2 fuel HUD

- `core/src/ai/jet.rs` 381 — rechargeable foot-bot jet scheduler, sky and optional deck clearance, committed flight and hash.
- `core/src/ai/jet/tests.rs` 701 — launch order, fuel/range gates, height steering and deterministic hops.
- `game/tests/suite/jet_bots.rs` 274 — original class route eligibility, BF2 fuel-bar lifecycle, isolated Mustafar links with mission hazards and PS2-measured damage-region controls.
- `game/tests/suite/jet_round.rs` 286 — seeded headless Mustafar traversal round: four jet troopers plan both links out and back, land alive without hazard contact or stalled progress, and replay every tick.

- `game/examples/attachment_load_report.rs` 525 — CPU-only actual vehicle load routes, geometry/alpha hashes and whole-input catalog stability; explicitly excludes GPU and collision acceptance.
- `mungefs/src/sun_flare.rs` 70 — BF2 root SunFlare config parser, including angle, halo rings and optical settings · `SunFlare::parse`
- `bake/src/map/atmosphere.rs` 47 — authored SunFlare schema reduction and DustEffect alpha consumers · `sun_flare`, `dust_textures`
- `game/src/viewer/dust.rs` 167 — active BF1/BF2 placed dust/mist classes to renderer pools; BF1 Geonosis and BF2 Hoth conquest placement regressions · `load`
- `game/tests/suite/atmosphere.rs` — BF1 Geonosis headless sky motion, paused flight, dust and FogCloud attribution; run through `scripts/gpu_tests.sh --game atmosphere`.
- `render/src/dust.rs` 222 — shared BF2 DustEffect particle pools, placed volumes and life/radius alpha · `Dust`, `DustConfig`
- `render/src/sun_flare.rs` 228 — authored sun direction, native display pass and source depth visibility · `SunFlare`, `Renderer::set_sun_flare`
- `render/src/sun_flare.wgsl` 55 — depth-filtered additive sun triangles and HDR gather; native source-mask filtering remains provisional
- `render/src/sun_flare/geometry.rs` 316 — original sun/halo polygons, expanded source masks, two spike fans, thirteen reflections and alignment glare · `build`

- `game/src/bolt_vis/expiry_tests.rs` 86 — air-expiry remnant duration, fade and premature-removal controls.

- `game/src/render_blend/projectile_tests.rs` 82 — modelled bullet/missile interpolation, slot compaction, newborn isolation and bit-exact restoration.

- `game/tests/suite/rocket_expiry.rs` 347 — real-disc ExplosionExpire loading and wrist-rocket natural air expiry through authored effects.

- `game/tests/suite/rocket_weakspot.rs` 1368 — live hull and weak-part rocket shots, body versus weak-part damage, and locked-pull versus aimed-hit counts.
- `game/tests/suite/rocket_visible.rs` 394 — all-side rocket/torpedo/recoilless/guided mesh census, faithful trail-only pins, headless side/head pixels and display-loop captures across source bakes.

- `bake/src/map/render_textures.rs` 492 — missing donor sheets, fingerprinted PC snow and PC/Xbox console replacements, turret alias and same-art full-size coarse atlases · `recover`, `recover_xbox_mustafar`, `larger_own`.

- `game/tests/suite/donor_materials.rs` 287 — owned map material census, unchanged gameplay manifests and serial headless normal-water captures.

- `game/tests/suite/collision_immunity.rs` 82 — partial/inherited CollisionScale immunity and explicitly enabled owned-input class checks for issue #113.

- `core/src/sim/deathmatch.rs` 158 — deathmatch kill scoring, score limits, team points, team size maintenance and Hero Assault class distribution · `Deathmatch`, `Sim::deathmatch_kill`, `Sim::step_deathmatch`, `Sim::assault_class`, `Sim::team_points`.

- `core/src/sim/deathmatch/tests.rs` 192 — deathmatch kills, suicides/team kills, score limit win condition, class pickers and hash invariance tests.
- `core/src/sim/space_assault.rs` 554 — Space Assault team points, capital ship critical systems, linked shields, shieldgen collapse and interior links, the auto-defense mainframe and the round's end · `SpaceAssault`, `space_team_points`, `DEFAULT_SCORE_LIMIT`; `analysis/re-space-assault.md`.
- `core/src/sim/space_assault/tests.rs` 451 — point awards, link order, shield collapse, mainframe repair and turret team restoration, defeat and hash inclusion checks.
- `game/tests/space_assault_scenarios.rs` 624 — synthetic Assault feedback, the silent HUD-only incoming warning and its cleanup, shield routing, system repair and scoring scenarios.
- `core/src/sim/space_balance.rs` 372 — Space Assault background balance director, unseen fighter and system attrition, score nudges and difficulty throttling · `SpaceBalance`, `Sim::tick_space_balance`, `balance_nudges`, `balance_time_factor`.
- `core/src/sim/space_balance/tests.rs` 279 — unseen fighter/system attrition, quiet windows, score margin nudges, ordnance valuation and hash inclusion checks.
- `core/src/sim/ctf.rs` 788 — Instant Action One-Flag and Two-Flag CTF simulation state, space flyer and foot pickup spheres, drop cooldown/timeout, touch return, hangar capture scoring and hash inclusion · `CtfState`, `CtfMode`, `Flag`, `FlagStatus`, `Sim::install_ctf`; `analysis/re-ctf.md`.

- `game/src/main/timed_battle.rs` 115 — fixed-duration headless battle evaluation, logging points, alive counts and hero class concurrency; a `session-stats` build writes the round's session stats · `run`.
- `game/src/main/hero_census.rs` 331 — `HERO_CENSUS=1` on a timed battle (with `TIMED_AI_HEROES=<s>` for conquest bot heroes, `TIMED_BOTS_ONLY=1`): per hero class lives, kills, deaths, target distance bands, swings, Force and throw uses, block share and blocks accepted, stuck share and world deaths; read-only · `HeroCensus`, `wanted`.

- `game/src/main/windowed/tests/assault.rs` 294 — owned-asset headless shell launch rejection, authored seats/options, partial hero rosters and spawn/death/respawn regressions.
- `core/src/sim/ordnance/tests/charged_sticky.rs` 199 — charged sticky launch, unchanged unknotted instance bits and blended fuse/warning controls at rest, in water and on an attached actor.

- `game/tests/suite/charged_sticky.rs` 140 — explicit retained-profile class loads and stepped FIRE observations for charged spear, rock, thermal controls and mortar stages.

- `game/examples/space_sweep.rs` 368 — headless multi-map Space Assault sweep across `bf2_spa1..9` reporting outcome, points, destroyed stations, shot-down flyers and crashes.
- `game/tests/space_playtest_fixes.rs` 1311 — regression checks for capital hull `ShieldLarge` impacts and sounds, flyer collision/death ODF sounds and mounted listener, `SetParticleLODBias` far fade, interpolated missile trails, and hangar shield ordnance collision.

- `game/tests/suite/hailfire_feedback.rs` 359 -- Hailfire player-seat gatling loop, baked audio and camera gain regression.

- `game/tests/suite/spider_feedback.rs` 214 -- Spider barrel convergence and BF2 destruction regressions.

- `game/src/vehicle_class/tread.rs` 221 — BF2 wheel properties and BF1 fixed ground-hover wheel scroll; deterministic UV step helpers.

- `game/src/viewer/treads.rs` 133 — per-vehicle tread texture instances, UV clocks and render interpolation.

- `game/tests/suite/flyer_controls.rs` 357 — Classic movement through 45 owned flyer classes, including gunship translation and fighter steering, Geonosis natural spawn provenance and serial headless hangar visibility.

- `game/tests/visual_packs.rs` 88 — explicit owned-payload native GLB/KTX2 imports and stock/install/remove archive checks; CPU only, requires local fixtures.

## launcher — standalone native `openbf-launcher` GUI
- `launcher/src/lib.rs` 13 — crate root and module exports.
- `launcher/src/config.rs` 217 — persistent launcher config (BF1/BF2 sources, optional DLC folder, graphics API override) · `LauncherConfig`, `Platform`, `SourceConfig`, `GraphicsApi`.
- `launcher/src/paths.rs` 250 — release vs checkout path discovery, tool lookup (`bake`, base `game`), the built game's readiness and BF1 presence read through `pak::find_archive`, and OS file-manager folder opening · `LauncherPaths`, `BuiltStatus`, `open_folder`.
- `launcher/src/runner.rs` 259 — background setup pipeline runner with ring-buffered console lines, 20 Hz throttled progress updates, error-line selection, and detached `openbf` launch · `BuildHandle`, `BuildProgress`, `BuildOutcome`, `launch_game`, `is_error_line`.
- `launcher/src/ui.rs` 1347 — native `740×450` frameless egui launcher UI starting on an empty main pane with status indicators, system regular/bold fonts, optional BF1 setup, and seamless top-fading build console with scroll-to-bottom control · `LauncherApp`, `Page`, `DotState`, `HostActions`.
- `launcher/src/mods_worker.rs` 562 — background filesystem mod discovery, SHA-256 cache validation, and sequential `bake mod-convert` progress worker · `ModsWorker`, `ModsSnapshot`, `DiscoveredModState`.
- `launcher/src/ui_mods.rs` 995 — launcher Mods tab UI separating bundled engine extensions from filesystem-discovered content mods with Up/Down priority controls and conflict/progress diagnostics (no Import button).
- `launcher/src/main.rs` 407 — `winit` + `wgpu` + `egui` desktop host binary (`openbf-launcher`) with wait-only idle scheduling, window-close-before-spawn launch, `--audio-restore-worker`, and `--headless-setup` CLI modes.
- `launcher/src/pipeline/mod.rs` 499 — Stage 2 native 6-step setup orchestrator: tool checks (Python, ffmpeg), child-process running with streamed output and cancellation, RAII staging temp cleanup and always-split `openbf.exe` + `openbf.pak` packing · `run_setup`, `ExecCtx`, `ProgressSink`, `STEP_COUNT`, `args!`, `hide_console`.
- `launcher/src/pipeline/scan.rs` 660 — native PS2/Xbox/PC source recognition, case-insensitive path resolution, and DLC hero/sound LVL content detection · `BuildPlan`, `GameId`, `GameSource`, `DlcSource`, `ci_path`, `detect_dlc`, `detect_hero_sounds`.
- `launcher/src/pipeline/missions.rs` 229 — embedded mission-generation scripts and correction tables materialized into the setup temp directory for Lua extraction, mission generation, and shell credits · `MaterializedMissions`.
- `launcher/src/pipeline/rebake.rs` 1043 — native Rust replacement for `scripts/rebake.sh`, `scripts/bake_dlc.py`, and `scripts/global_sound_cache.py` invoking `bake` subcommands directly without Git Bash · `BakeTrees`, `run_all_bake_groups`.
- `launcher/src/pipeline/audio_restore.rs` 459 — native Rust PCM restoration worker matching `scripts/restore_audio.py` for dialogue, effects, and music · `process_pcm`, `run_worker`.

## extensions — bundled engine extension registry, profiles and runtime contracts
- `extensions/src/lib.rs` 163 — stable identifiers (`OPENBF_VR_ID`), declarative manifests, capability enums and bundled catalog metadata · `ExtensionManifest`, `ExtensionKind`, `ExtensionOrigin`, `Capability`, `ExclusiveCapability`, `bundled_vr_manifest`, `bundled_extensions_catalog`
- `extensions/src/profile.rs` 327 — portable data-directory discovery (`OPENBF_DATA_DIR`), atomic RON extension preferences (extensions.ron in openbf_data, disabled by default), CLI overrides and startup error reports (`last_startup_error.ron`) · `ExtensionProfile`, `StartupOverrides`, `StartupErrorReport`, `resolve_data_dir`, `discover_data_dir`
- `extensions/src/registry.rs` 441 — capability/conflict validation, exclusive display backend selection, and deterministic topological extension ordering · `ExtensionRegistry`, `DisplayBackendSelection`, `ActivationPlan`, `ResolutionError`
- `extensions/src/runtime.rs` 201 — opt-in `runtime` feature traits and shared value types bridging `game` and bundled engine extensions · `EngineExtension`, `EarlyDisplayContext`, `ActiveDisplayExtension`, `SimView`, `FrameContext`, `FrameDirectives`, `StereoView`, `TrackedGun`, `EyeClipQuery`, `ListenerPose`
- `extensions/src/mods.rs` 542 — shared content-mod manifest, namespace slugification, folder discovery (mods dir in `openbf_data`), optional mod metadata merging, and versioned cache status (`ModCacheMeta`) · `DiscoveredMod`, `ModCacheStatus`, `ModFolderEntry`, `list_mod_folders`
- `extensions/src/mods/fingerprint.rs` 149 — deterministic recursive source-folder SHA-256 fingerprinting with symlink guardrails · `compute_mod_fingerprint`, `content_mod_multiplayer_digest`
- `extensions/src/mods/resolve.rs` 434 — dependency validation, ordering conflict diagnostics, and load-order override precedence resolution (`resolve_content_mods`, covering declared overrides and active stock replacements) · `ContentResolutionPlan`, `ResourceOverrideConflict`, `ContentResolutionError`
- `extensions/src/mods/catalog.rs` 482 — stock resource catalog schema, loader/digester (`assets_baked/catalog/`), target identifiers and persisted launcher stock sources (`stock_sources.ron`) · `StockCatalog`, `StockCatalogs`, `StockBakeInfo`, `LvlFacts`, `TargetRef`, `StockSourceList`
- `extensions/src/mods/replace.rs` 1047 — evidence-based replacement target resolution, resource/gameplay diffing, capability derivation, persistent target selections (`mod_targets.ron`) and cache replacement keys · `resolve_replacements`, `ResourceOp`, `Capability`, `OpStatus`, `ReplacementMode`, `TargetSelections`, `replacement_key`

## openbf_vr — bundled OpenBF VR OpenXR extension (`openbf.vr`)
- `openbf_vr/src/lib.rs` 79 — extension entrypoint (`VrExtension`) and platform-gated OpenXR integration (`windows` / `linux` active, clean unsupported stub elsewhere) · `VrExtension`
- `openbf_vr/src/actions.rs` 357 — OpenXR action sets, multi-controller profiles (Oculus Touch, Valve Index, WMR, Vive, KHR Simple), pose sampling and haptic pulses · `Actions`, `Input`, `Pose`, `Hand`, `ControllerMotion`
- `openbf_vr/src/gesture.rs` 261 — motion-controller cursor interaction (`MenuCursor`), velocity-based left-hand grenade throwing (`GrenadeGesture`) and lightsaber waypoint sampling (`SaberSamples`)
- `openbf_vr/src/graphics.rs` 333 — OpenXR Vulkan instance/device negotiation (`XR_KHR_vulkan_enable2`), `openbf_vr::graphics::Surface` swapchains and `wgpu::Device` creation for `Renderer::new_windowed_with_device`
- `openbf_vr/src/panel.rs` 235 — curved 3D shell/menu quad placement and ray-quad UV hit-testing for flat menus rendered in VR space · `Placement`
- `openbf_vr/src/rig.rs` 801 — standing/local-space tracking origin, eye collision clipping (`EyeClipQuery`), snap-turn, stereo hand mounts, two-handed foregrip alignment, sprint latch and spatial pad construction · `Rig`
- `openbf_vr/src/session.rs` 919 — OpenXR session lifecycle, stereo per-eye `Renderer::begin_frame()` / `ViewProjection::Asymmetric` rendering, visor HUD composition, desktop eye mirror and orderly `shutdown()` · `Runtime`, `Vr`
