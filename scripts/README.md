# scripts

Every command runs from the repository root unless its header says otherwise. Each script's header has its usage.
Scripts stay in this flat folder because notes and code comments cite them by path.

## Build a game from your own copy

Players use the launcher, whose setup is all Rust. A source checkout builds
the same way with `cargo xtask pack` (in `engine/`, see
[building](../docs/building.md#cargo-xtask-pack)): it builds the game, the bake
and the launcher, then runs the launcher's setup on your copies.
`extract_lua.py`, `gen_missions.py`, `gameplay_missions.py`,
`campaign_ir.py`, `campaign_programs.py`, `version_census.py`,
`version_geometry.py` and `version_sky.py` are the Python originals of those
steps, kept for the parity checks.

| script | what it does |
|---|---|
| `install_linux.sh` | installing the Linux application entry and the icon `cargo xtask pack` renders from your bake (`engine/branding_baked/`) into `~/.local/share` |
| `rebake.sh` | bake assets, and the two optional DLC heroes (`DLC.md`). Its steps between the bakes (the input scan, the DLC heroes, the global sound recipe) are `cargo xtask rebake`, in `engine/xtask/src/rebake/` |
| `bake_versions.py` | the landing guard that makes a bake-code change bump its groups or prove them unchanged (the launcher rebakes a group when its version moves) |
| `extract_lua.py`, `gen_missions.py`, `gameplay_missions.py` | mission files from the mod tools' Lua |
| `scratch_bake.sh`, `cmp_bake.sh` | bake into a scratch tree, and compare it byte for byte |
| `world_fingerprint.py` | hash baked gameplay inputs, independently of texture and asset resolution |
| `pack_profiles.sh` | packing several source profiles from one release binary |

The release tools are Rust, in `engine/xtask` (run from `engine/`):
`cargo xtask release ffmpeg` builds and checks the small LGPL FFmpeg that
releases bundle as `bin/ffmpeg`, `cargo xtask release stage` and
`smoke-check` stage, pack and check the archives, and `cargo xtask release
manifest` and `keys` write the update manifest and check the signing keys.

Visual packs are optional. Players add them on the launcher's Textures page
([visual packs in the launcher](../docs/visual-packs.md#in-the-launcher)). In a
source checkout, unzip a pack to
`visual_packs/<pack-name>/pack.json` at the repository root and run the normal
`cargo xtask pack`. Remove that pack folder and run the same command to
restore stock content. `--visual-packs <dir>` selects a
different pack lookup folder. See [formats and author requirements](../docs/visual-packs.md).

## Same game on every source

| script | what it does |
|---|---|
| `gameplay_table.py` (also `cargo xtask gameplay table`); `cargo xtask gameplay foliage` and `gameplay corrections` | export input values measured in the original game and generate the shared gameplay corrections applied to a player's own files |
| `version_census.py`, `version_geometry.py`, `version_sky.py`, `version_terrain_play.py` (all also in `cargo xtask version`); `cargo xtask version heights` and `version collision` | measure how editions differ: names and numbers, never assets |
| `cargo xtask version report` | the measurement receipt |
| `render_collision_check.py`, `render_scene_surface.py`, `render_model_dependencies.py`, `render_gpu_bounds.py` | require continuous surface certificates for every placed model, LOWD and far extension against the original artwork, charging world draw rounding for every placement; unresolved coverage, opacity, motion or LOD correspondence fails; `gates.py --groups alignment` |
| `render_contact_check.py`, `render_contact_proxy.py`, `render_contact_groups.py`, `render_query_frame.py` | alternative complete contact-surface proof within 1 cm, with identical active soldier/ordnance domains, complete primitive proxies, outward query-frame bounds and every matching placement; asymmetric or unsupported domains fail unresolved |
| `render_terrain_check.py`, `render_attachment_check.py` | the alignment gate's required terrain and moving-object receipts; absent or unmeasured inputs fail |
| `render_alignment_probe.py`, `alignment_known.py` | sampled ordinary-float comparisons against the original game's residual and located open offenders; known entries remain measurable, and in-boundary samples do not establish whole-map reachability or acceptance |
| `render_alignment_sweep.py` | every placed object, terrain and side vehicle of every map, composed with neighbours and terrain against the original game's own residual and ranked; `--gate` measures five maps, including Citadel and Felucia, with tighter repaired-near-model limits; unlisted in-boundary excess above 0.25 m and unlisted unmeasured placements fail, and bounded outstanding rows allow 5 mm growth on the two added maps (5 cm on the original three); a sampled regression check, not acceptance |
| `render_input_stability.py` | record every GLB, RON, KTX2 and JSON input, optional sidecar presence and measuring source before and after; changes, missing files or a stale receipt fail |
| `data/` | the measurement receipt and the UI dependency list |

| `render_class_inputs.py`, `render_identity_baseline.py` | track placement inputs and identity baselines |
| `render_terrain_dependencies.py` | verify terrain proof dependencies |

## Checks

The default build checks include `alignment`. Automatic checks require it when
bake, simulation, manifest or rendering code changes, and landing retains that
requirement. Give `gates.py` independent bakes using `--alignment-reference` and
repeat `--alignment-case NAME=ASSETS` for every source being accepted. Standalone
gate commands can use `OPENBF_ALIGNMENT_REFERENCE` and shell-quoted
`OPENBF_ALIGNMENT_CASES` with the same `NAME=ASSETS` entries. Missing roots fail.
Keep the report outside those input folders. The gate checks their content and
file metadata before and after measurement, and checks the current folders and
measuring code when validating a receipt. This verifies the supplied artifacts;
their extraction and bake provenance remain separate checks. Explicit `--map`
selections are diagnostic and cannot return alignment acceptance.
A scoped diagnostic, a source-only CI run, or a successful pack scene report is
not a complete alignment acceptance result.

| script | what it does |
|---|---|
| `gates.py`, `gates_selftest.py` | run the gates and compare them with the stored values; test the shortcuts |
| `sim_gates.sh`, `gpu_tests.sh`, `goldens.sh` | sim referees, GPU referees, golden pictures |
| `xdet.sh` | the cross-platform determinism check: core's hash battery and pins on Linux, Windows (Wine) and aarch64 (qemu), compared line for line |
| `round_goldens.py` | pinned whole-round sim hashes for Space Assault, space one-flag CTF and the ground proxy maps at every tier. Run with `gates.py --groups rounds` using the maintainer checkout’s gate config, pins and local bakes. Missing inputs fail and name how to rebuild them (`--make-space-inputs DIR` rebuilds the space inputs); `--bless` prints new pins. |
| `cargo xtask fidelity bot-census` (engine/xtask) | the bot rework's tables from round_to_outcome stderr: `census A [B]` (recycles, relocations, stand20, Recover, B12, kills, flips, D1, levers, think cost, with seed noise), `compare BASE CAND` (a candidate block against a base block, inside or outside the two-block noise band), `dc ERR` (proxy-gate wins per tier, side and map with Wilson intervals), `timing FILE` (the think-cost budget check on alternating pinned runs), `selftest` |
| `cargo xtask sim round-goldens` (from engine/) | pinned whole-round sim hashes for Space Assault, space one-flag CTF and the ground proxy maps at every tier. Run with `gates.py --groups rounds` using the maintainer checkout’s gate config, pins and local bakes. Missing inputs fail and name how to rebuild them (`cargo xtask sim round-goldens --make-space-inputs DIR` rebuilds the space inputs); `--bless` prints new pins. |
| `bot_census.py` | the bot rework's tables from round_to_outcome stderr: `census A [B]` (recycles, relocations, stand20, Recover, B12, kills, flips, D1, levers, think cost, with seed noise), `compare BASE CAND` (a candidate block against a base block, inside or outside the two-block noise band), `dc ERR` (proxy-gate wins per tier, side and map with Wilson intervals), `timing FILE` (the think-cost budget check on alternating pinned runs), `selftest` |
| `gpu_tests.sh --render`, `--game FILTER`, `--game-lib [CARGO_ARGS]`, `--ui-sharp`, `--hud-item-layer` | headless serial GPU checks. Add `--include-ignored` before the filter to run both ordinary and ignored suite or library cases. All GPU checks use `--test-threads=1`. |
| `fdiff.py`, `cargo xtask sim fdiff` | first divergence between two sim traces |
| `parity.py` | score the port against stored frames of the original game |
| `audition.sh`, `flythrough.sh` | listen to a bank; one orbit video per map |
| `size_report.sh`, `size_waivers.txt` | file sizes and the crate map. Provisional values must name their measurement: `cargo xtask check-provisional` (engine/xtask) |
| `cargo xtask re pure-move-check` (engine/xtask) | check a source split against a Git revision; retain the extraction proof and check rustfmt-only wrapping separately |
| `tests/` | `python3 -m unittest discover -s scripts/tests` |

## Measuring play

| script | what it does |
|---|---|
| `sweep_seeds.py`, `bot_quality.py`, `bot_quality_ps2.json`, `loop_spells.py` | the round sweep over seeds, and bot movement checked against the original game (gates.py runs the ports: `cargo xtask fidelity sweep-seeds`, `bot-quality`, `loop-spells`) |
| `cargo xtask fidelity human-profile` (engine/xtask) | a player's profile from a match log, and the fit of the sweep's proxy to it |
| `cargo xtask fidelity session-stats` (engine/xtask) | summarise a folder of session stats (one JSON per round, every build until V1) per map, mode, era and tier: human and bot averages, win rates, ticket or point margins, hero and normal class kills and deaths, a hero table, and tuning tables per weapon, class, faction, vehicle, death cause and award (hero turns separable) |
| `cargo xtask fidelity calibrate-match-length` (engine/xtask) | measure match length and regenerate the menu's model |
| `cargo xtask fidelity perf-matrix` (engine/xtask) | the detailed bench over every map |
| `one_player_gate.py` | pins the one-human path before the splitscreen refactor (#194): the sim hash every 30 ticks of a scripted human (`OPENBF_BENCH_PLAYER=script`) on `bf1_hot1`, `bf2_uta1` and `bf2_spa1`, plus the LAN lockstep soak's counts and static digest, in `engine/crates/game/tests/data/one_player_gate.json`. Needs the game binary and local bakes; `--update` rewrites the rows when a sim change is meant to move them |
| `sweep_seeds.py`, `bot_quality.py`, `bot_quality_ps2.json`, `loop_spells.py` | the round sweep over seeds, and bot movement checked against the original game |
| `human_profile.py` | a player's profile from a match log, and the fit of the sweep's proxy to it |
| `session_stats.py` | summarise a folder of session stats (one JSON per round, every build until V1) per map, mode, era and tier: human and bot averages, win rates, ticket or point margins, hero and normal class kills and deaths, a hero table, and tuning tables per weapon, class, faction, vehicle, death cause and award (hero turns separable) |
| `calibrate_match_length.py` | measure match length and regenerate the menu's model |
| `perf_matrix.py` | the detailed bench over every map |
| `cargo xtask sim one-player-gate` (from engine/) | pins the one-human path before the splitscreen refactor (#194): the sim hash every 30 ticks of a scripted human (`OPENBF_BENCH_PLAYER=script`) on `bf1_hot1`, `bf2_uta1` and `bf2_spa1`, plus the LAN lockstep soak's counts and static digest, in `engine/crates/game/tests/data/one_player_gate.json`. Needs the game binary and local bakes; `--update` rewrites the rows when a sim change is meant to move them |

Session stats are on in every build, with no flag, until V1 (the maintainer,
2026-12-11): every round played, single player, splitscreen or LAN, host or
guest, writes one JSON file to `openbf_data/session_stats/` beside the game
(`OPENBF_SESSION_STATS_DIR` overrides it); files older than 7 days are deleted
at launch and at each write. They follow dev mode (`game::dev::DEFAULT_ON`, the
one switch to flip at V1, which also stops the black box and match log; a
packed build's match logs are deleted after 7 days too);
`OPENBF_SESSION_STATS=0` turns only them off. Automated rounds
(`game --headless --seconds N`, `--net-host` / `--net-join`) write one only
with `OPENBF_SESSION_STATS=1`. The fields are listed in
`engine/crates/game/src/session_stats.rs`. Since schema 2 a round also lists
every unit life (class, spawn and end, how it ended, its kills and damage),
per-class totals, and each hero's unlock, offer and lives. Schema 3 adds, per
slot, weapons (shots, throws, hits, damage, kills; hero weapons apart), vehicle
time and kills per vehicle class, vehicles destroyed, deaths by cause and by
killer weapon, kills and deaths between bots and humans, medals and awards, and
whether a human is this machine's (and which splitscreen seat) or a LAN peer's.
The events carry no weapon, so a hit's weapon is exact for a bolt's direct hit
and most blasts and a guess otherwise (`estimated_hits` / `estimated_kills`
count the guesses); a weapon that lands several hits a shot (`multi_hit`) has
no accuracy in the tables.
Recording keeps the LAN build id and lockstep stream, so a recording peer plays
with one that is not. Summarise with
`cargo xtask fidelity session-stats openbf_data/session_stats` from engine/ (`--hero-lives`
also lists every hero life, `--no-heroes` drops the hero turns from the tuning
tables, `--include-headless` counts automated rounds, `--top N` shortens the
tables).

## Checking against the original game

These read files extracted from your own copy; nothing here ships game data.

| script | what it does |
|---|---|
| `cargo xtask re check`, `cargo xtask re calc`, `re_calc_selftest.sh` | the main RE checks and arithmetic (engine/xtask; `re_check.py` stays only for the workflow tests) |
| `cargo xtask re annotate-hashes`, `analysis_index.py` | annotate name hashes in the listings; generate the research notes' index (also `cargo xtask re analysis-index`) |
| `campaign_ir.py`, `gen_missions.py` | translate the original campaign scripts into the action tree the interpreter reads and generate the mission RON (local game data, gitignored) |
| `cargo xtask re ucfb-tree` | print an LVL's chunk tree |
| `tools/` | small helpers; see `tools/README.md` |

## Project workflow

Reusable agent briefs and standing lane rules are in [docs/agents](../docs/agents/README.md).

| script | what it does |
|---|---|
| `gate_policy.py` | shared gate declaration and landing-group policy |
| `cargo xtask re cards` | check, list, show and create issue-linked technical cards |
| `heavy.sh` | run a heavy job under the machine's job locks |
| `claude_guard.sh`, `oracle_guard.py` | agent hooks that refuse risky commands and writes to what the gates judge against |
