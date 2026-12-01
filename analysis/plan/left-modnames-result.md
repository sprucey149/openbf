# LEFT-MODNAMES result (2026-11-29)

## What changed
- New `engine/crates/bake/src/safe_names.rs`: one choke point where LVL bytes
  enter the bake. `read_lvl(path)` (a drop-in for `std::fs::read`) and
  `scrub(bytes)` drop every content chunk whose name a baker could turn into
  a file name and that fails `extensions::mods::is_safe_rel_token`, with one
  log line per skipped item. Content is found wherever any baker looks:
  top level, `lvl_` children, hashed sub-levels, and (to match
  `map::content::bake_content` and `side_classes::pull_side_classes`, which
  bake the children of every non-`wrld` `lvl_` child as content) a
  content-tagged `lvl_` child is kept only when its own and its children's
  names are all plain; a `lvl_` nested inside a sub-level is walked as a
  wrapper again. Names checked: `NAME` of every content chunk (models,
  textures, collision, cloth, fonts and their page sheets, shadows incl.
  `BNAM`, worlds, anim banks, scripts, ...), `skel` INFO name, `gmod` name +
  LOD models + cloths, and `entc`/`wpnc`/`ordc`/`expc` class name +
  GeometryName (the ODF value that becomes `soldiers/{geometry}.*`).
  Empty names are left as they were (they name nothing outside the folder).
  When nothing is dropped the original buffer comes back unchanged.
- Wired in at `gameplay::read_level` (so `gameplay::read` /
  `read_with_original` and every baker using them), the direct LVL reads
  reachable from the mod conversion (sounds, hud, hud fonts/menu, map common,
  map sky side, fpm, effects, shadow, loadscreen, tier PC donors, world anims,
  render recovery, dlc, xbox icons, mods/replace, mods/addon_sides,
  mods/convert) and `mods/world.rs::read_world` (scrubs each archive before
  it is joined, and the joined world again, since a non-primary load hoists
  a sub-level's children to the top). The ~30 `{m.name}.glb` / `{t.name}.ktx2` writers now never
  see an unsafe name, so they were left untouched. Loadscreen scrubs after
  its short-file padding so a truncated mod LVL is covered too.
- `map::pull_side_models` is `pub(crate)` for the test.
- bake_versions: all 13 groups recorded neutral (lib.rs is in every closure).

## Tests
- `cargo test -p bake --lib safe_names`: 4 passed, 1 ignored.
  - `a_mod_texture_named_out_of_the_folder_is_not_written`: a mod load LVL
    (stock TAT2 textures renamed `../x`, `a/b`, `plain_load_1`) through
    `loadscreen::bake_loadscreen`: only `load.ron` + `plain_load_1.ktx2`
    under the output, nothing beside it.
  - `a_mod_model_named_out_of_the_folder_is_not_written`: a mod SIDE LVL with
    a stock REP model renamed `../x`, `a/b`, `plain_x` through
    `map::pull_side_models` wanting all three: only `plain_x.glb` written.
  - Control: with the scrub disabled both tests fail (escape / write error).
  - Data-gated on `extracted/` (worktree needs the symlink, as other bake tests).
- `cargo test -p bake mods`: 13 passed (lib); 0 elsewhere.
- `cargo test -p extensions mods`: 22 passed.
- `cargo test -p bake --test asset_code`: 1 passed (convert.rs calls only asset code).
- `cargo clippy -p bake --all-targets`: 0 warnings.

- Review fixes: `unsafe_names_nested_where_the_map_bake_reads_them_are_dropped`
  (`lvl_ > tex_ > modl "../x"`, `lvl_ > modl "a" > modl "a/b"`,
  `lvl_ > H > lvl_ > H2 > modl "../y"`: only the plain names survive) and
  `mods::world::tests::a_hoisted_sublevel_cannot_carry_an_unsafe_name_into_the_world`
  (non-primary load whose selected sub-level holds a `lvl_` with `../x`).

## Measurements
- Stock neutrality: ignored test `every_stock_lvl_comes_back_untouched`
  (release) scanned 1347 stock LVLs (extracted PS2 + Xbox discs, both PC
  installs, Xbox DLC folder): none changed, 16.7 s. So every stock read
  returns the exact bytes it did before and stock bake output is unchanged.
  After the review fixes the scan was rerun over `extracted/` (PS2 + Xbox
  discs, 977 LVLs): none changed. The PC installs were not on hand for the
  rerun.
- `python3 scripts/bake_versions.py check --base main`: passes.

## Deviations / left
- The bake gate (scratch bake + cmp) was not run here; the neutral record
  rests on the stock scan above. It belongs to the separate bake-gate leftover.
- one_player_gate not run: bake-only change, no sim/input/net path touched.
- Mod-side names outside LVL chunks (file stems, manifest keys) were already
  checked by #197 and were not changed.
