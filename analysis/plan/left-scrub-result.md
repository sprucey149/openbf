# LEFT-SCRUB result (2026-11-29)

## What changed
Comment-only rewording of the remaining personal names and the earlier wgpu
project's name, using the wording of the SCRUB/CAP table in
`scripts/export_public.py`:

- `engine/crates/game/src/blackbox.rs` (2), `game/src/soldier_vis/tests.rs` (3),
  `game/src/viewer/scene.rs` (2): "the maintainer" -> "the maintainer".
- `engine/crates/render/src/lib.rs:178` ("an earlier wgpu project") and
  `render/src/pipelines.rs:32`, `:924` (was :915, "Hangar"): -> "an earlier wgpu project's".
- Later or uncovered comment hits from the wider grep: `scripts/oracle_guard.py:132`,
  `scripts/rebake.sh:157`, `:773`, `engine/Cargo.toml:26` (review follow-up).
- `engine/crates/input/pads.txt:7` and `render/src/shader.wgsl:26` already read
  "the maintainer" / "an earlier wgpu project" on main; nothing to change.
- `bake_versions.lock`: rebake.sh and engine/Cargo.toml are shared code behind all
  13 bake groups, so they were recorded neutral (comment-only, no output change),
  once for rebake.sh and again after the Cargo.toml comment.

## Grep
Patterns from the export table (case-insensitive, word: maintainer, maintainer's,
maintainer before `_`/digit, `_playtest`, user, ~, an earlier wgpu project, friends; plus
capitalised `Hangar`) over engine/crates, scripts/ and the tracked files under engine/ outside
engine/artifacts (there is no top-level tools/; scripts/tools is covered). The first
pass missed `engine/Cargo.toml:26`; it is now fixed. engine/artifacts (the loop's
notes, briefs and gates.toml) was not scrubbed: it is out of scope, the export copies
only its loop docs and rewrites names through the scrubber, and gates.toml is
hook-protected (builders cannot edit it). Clean apart from these non-comment hits,
left unchanged:

- `engine/crates/game/src/campaign_runtime/tests/spa.rs:886`: "Enemy Hangar" is the
  game's objective text (in-game hangar, not the project).
- `scripts/oracle_guard.py:241`: `needs: maintainer` is a gate tag value in a message string.
- `scripts/oracle_guard.py:242`: "the planner or the maintainer adds it" inside an f-string message.
- `scripts/tests/test_export_public.py:56,57,61,63,179,779`: scrubber test fixtures.
- Lower-case "hangar" (about 130 hits) is the in-game space hangar, not a name.

## Checks
- `cargo build --release -p game`: ok.
- `python3 scripts/bake_versions.py check --base main`: ok after `neutral`.
- `bash -n scripts/rebake.sh`, `py_compile scripts/oracle_guard.py`: ok.
- `python3 scripts/export_public.py --check --ref HEAD`: 2731 files clean.
- No tests run: comment-only change, no sim/input path touched, so the
  one-player gate is not required.

## Left
- The two string hits in oracle_guard.py:241-242 could be reworded if the gate tag
  `needs: maintainer` is ever renamed; that is a behaviour change, out of scope.
