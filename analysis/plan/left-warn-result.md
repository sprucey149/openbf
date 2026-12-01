# LEFT-WARN result (2026-11-29)

Branch `claude/left-warn`, off main 1973f5055.

## What changed

- **Clippy clean.** `cargo clippy --workspace --all-targets` (clippy 1.100) reported 273
  distinct warning sites on main: 136 `chunks_exact` with a constant size, 38 disallowed
  `f32`/`f64::max`/`min` (core/game `clippy.toml`), 20 range loops, 14 explicit derefs, 9 manual
  `is_multiple_of`, and a long tail of other lints. `cargo clippy --workspace --all-targets -- -D
  warnings` now passes.
  - Machine-applicable fixes went in through `cargo clippy --fix`. Where that broke the build
    (`try_into` on `&[u8; 4]` in mungefs `lua50.rs`, bake `combo.rs`/`hud/art/filter.rs`, game
    `tests/golden_shell.rs`), the sites were rewritten by hand to `as_chunks::<N>()`.
  - The disallowed `max`/`min` calls became `fmax`/`fmin` (`core::fmath::FloatExt`). On x86
    those give the same bits as the std calls, so nothing on this workstation moves. Three are in
    core sim code (`perception.rs`, `weapon.rs`, `weapon/ordnance.rs`).
  - Range loops became iterators, `let ... else { return None }` became `?`, and the
    field-assign-after-default sites became struct literals. A doc list item was reflowed.
    `extensions/registry.rs` had two identical conflict branches, now merged into one condition
    that evaluates the same way.
  - Item-level `#[allow(..., reason = "...")]` was used for 10 sites where the lint is wrong
    for the code: 3 `too_many_arguments`, 3 `large_enum_variant` and 4 `type_complexity`.
  - The repo still isn't fmt-clean. Only lint sites changed, and `cargo fmt` was not run.
- **Hunt score help (ui `every_shell_help_line_fits_the_help_box`).** The box holds 3 lines and
  the text took 5. It now reads: "Set the Hunt score limit for your session. Per map plays each
  map's own points to win; a number keeps each map's split." The test is unchanged.
- **Human-surplus test (core `a_human_surplus_lowers_its_own_teams_bots_at_their_next_spawn`).**
  The test's expectation was stale. 168e6e40a ("One head-count rule sets each team's bots in
  single player and on LAN", 2026-11-19) deliberately changed the rule to `first + more*(s-1) -
  back*o`, with Hard at 2/2/1 and floor 11. Under that rule Hard 2v1 is 19, not 1v0's 18, and 2v0
  is 16 instead of being floored at 18. That commit updated the netplay test but not this one. The
  test now asserts the step-3 values: 2v1 `[19, 20]` with a different hash from 1v0, 2v0 `[16,
  20]`, the cap unchanged, and the team-change bot at 16. The sim code is unchanged.

## Checks

- `cargo clippy --workspace --all-targets -- -D warnings`: passes.
- Filtered tests, all passing:
  - mungefs lib 222, extensions registry 6
  - bake `hud::` 12, `combo` 19, `shell` 8, `mods::` 13, `soldier::` 26
  - core `commander::tests` 42, `ai::draw` 5, `ai::team` 8, `sim::spawn::tests` 73, `squad` 13,
    `music` 9, `sim::state::tests` 37 (includes the fixed test)
  - ui `shell_ps2` 36, `shell_ia` 9 (includes the fixed test), `stats_draw` 8
  - game lib `soldier_vis::cast` 4, `viewer::droidekas` 10, `campaign_runtime::tests` 57,
    `hud_feed` 9, `split_layout` 13, `split_ui` 2, `walk::locals` 15, `name_tags` 8,
    `local_seats` 35, `round_end` 7, `campaign_script` 5
  - game bin `credits` 2, `split` 31; launcher lib 30; render `falling` 14
- `cargo build --release -p game`: ok.
- `scripts/one_player_gate.py`: every row matches, so there was no re-pin. The LAN soak static
  digest is still 524ccf69f1e4a6ca.
- `scripts/bake_versions.py check --base main`: passes after recording beep, catalog, classes,
  common, dlc, extract-iso, global-sound, load, maps, side, sounds, tat1 and tat2 as neutral. The
  only bake code changes are lint rewrites. The bake gate itself was not run here, so "output
  unchanged" for these 13 groups is read from the code, not shown by a bake. The rewrites
  (`as_chunks::<4>` in `combo.rs`, `hud/art.rs` and `hud/art/filter.rs`, the `as_deref` removals
  in `map/content.rs`, the derived `ModEnv` `Default`) should not change any output. land.py
  does not run the bake gate, so it has to run before this branch's neutral marks are trusted.

## Deviations and what is left

- `core fmath::tests::clippy_refuses_std_max_and_min` and
  `fmath::tests::no_std_transcendentals_in_game_sim_inputs` fail on main and are not in the known
  list. Both come from files this branch does not touch:
  - `game/src/main/desync_spawns.rs` has a file-level `#![allow(clippy::disallowed_methods)]`,
    which the referee refuses.
  - `game/src/main/windowed/front.rs` and `game/src/main.rs` end with a `#[cfg(test)]` that is
    not the trailing `mod tests` (front.rs: `pub(super) use tests::test_take`; both were added by
    PR #197 or the campaign work).

  Neither was fixed here because both are out of this packet's scope. They are small follow-ups.
- **Bake gate owed (leftover item 4).** Add beep, catalog, classes, common, dlc, extract-iso,
  global-sound, load, maps, side, sounds, tat1 and tat2 to the item 4 bake-gate run, or run it on
  this branch before landing. With no `--bake-groups` the gate bakes every group:
  `scripts/gates.py --out <dir> --tree <this worktree> --target <its target> --groups bake`
  (DIFF and ONLY_IN_A must be 0). It was not run here because the item
  4 packet is running its own bake gate now and both would contend for ci.lock.
- The other known failures (spawn_page heroes, typography, Geonosis bake) were not touched.
