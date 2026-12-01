# FAMB-1 result: the fambaa baked from NAB1_H (2026-11-29)

Card FAMB-1 of `analysis/plan/FAMBAA.md` (issue #174). Bake only: nothing reads the new output yet.
Branch `claude/famb-1`, base private main `2d8c81dc7`, main `7bb679779` merged in before the checks below. Main `ba031b59b` (a comment-only scrub) was
merged after them, and `fambaa_bake` (2 passed) and `bake_versions.py check --base main` were run again.

## What changed

- `bake/src/vehicle.rs`: `is_fambaa_base` (`commandarmedanimatedbuilding`, only `NAB/NAB1_H.LVL` holds it on
  either disc) used only by the vehicle bake; the shared `is_vehicle_base` is unchanged, so `bind_pose.rs` and
  `hardpoints.rs` are untouched. `bake_vehicles_only` takes a class filter. A fambaa gets its skin
  (`walkers/nab1_walk_fambaa.glb`, skeleton plus its `IdleAnimation` / `DeathAnimation` clips from the
  `nab_walk_fambaa` bank) and its skel nodes as positions (the armed buildings' rule), `hp_fire` among them.
- `manifest`: `ManifestVehicle::animated` (`ManifestAnimated { bank, skin, idle, death }`), not written when
  `None`, so every other `vehicles.ron` keeps its bytes.
- `bake/src/classes.rs`: `bake_classes_only` and `class_closure`: the named classes plus what they reach through
  `ClassParent`, a BASE that names a class of the file, and `WeaponName`, to a fixed point. A missing root is
  refused. The damage load order is filtered the same way.
- `bake/src/effects.rs`: `bake_side_shielded` writes the layer's `Shield` records and the sheets they name.
- `bake` CLI: `classes ... --only a,b`, `vehicle ... [pc.lvl] --only a,b`, `effects ... bf1 --shields`.
- `scripts/rebake.sh` (`FAMBAAS=nab_bldg_fambaa_shield,nab_bldg_fambaa_generator`), each line behind its own
  `NAB1_H.LVL` existence check, skipped quietly without it:
  - classes group: `classes/bf1_nab1_h.ron` (cleared first, so a copy without NAB1_H keeps no stale file);
  - side group: `side_bf1/vehicles/nab1_h` and `side_bf1/effects/nab1_h` (with `--shields`).
  - The map icon `hud_dest_icon` is already in `common_bf1/textures`, which the HUD searches, so no icon line.
- `launcher/src/pipeline/rebake.rs` (the launcher's native bake) runs the same three bakes behind the same
  check, with its own `FAMBAAS` const; its `fambaa_list_matches_rebake_sh` test keeps the two lists equal.
- Cache keys: `side` 6 -> 7 and `classes` 3 -> 4 (their output gains files). Every other group is recorded
  neutral, and the bake gate below shows they are unchanged. `bake_versions.py check --base main` passes.
- `turret_gunner` census: the comment now says the fambaas are in the db once `bf1_nab1_h.ron` is baked
  (verdict NONE, matching the census). The assert needed no change.

## Recorded readings

- ExplosionName: neither building class has `ExplosionDestruct`, `ExplosionName` or `Explosion`
  (`vehicle_class::explosion_name` = None for both). FAMB-2 tests the no-blast branch.
- `hp_fire` bind-pose origin: (0, 11.067, 0.677) m in model space, on both classes (one shared model). The plan's
  "10.5 m up" is not this number: FAMB-2 should use the baked node.
- Collision: 15 cylinder prims on `nab1_walk_fambaa`, `p_collision12` among them; no coll mesh. The classes
  author no collision-layer lists.
- Geometry LOD0 + LOWD, textures `nab1_fambaa`, `nab1_fambaa_lowrez` (plus `.dtl`), effects sheet
  `fambaa_shield2`. No PC NAB1_H donor is passed, so there are no `.tier2` textures for these.
- The NAB1_H effects layer also holds copies of `FlyerSpray`, `WalkerStomp` and `Hailfire_Wake`. No map loads the
  layer yet. FAMB-2 adds it for `bf1_nab1` only, after the side layers.
- The sounds group's `sound-names` step reads every `classes/*.ron`. Its key already carries the classes key,
  so it rebakes when classes does. Its output was not compared here.

## Tests (all filtered by name)

- `cargo test -p game --test suite fambaa_bake`: 2 passed (data-gated, through `ClassDb` and the manifest:
  the building, TURRET1 and weapon values, exactly the 2 classes in `vehicles.ron`, both clips in the skin GLB,
  `hp_fire`, `p_collision12`, and no shared texture name: 4 new textures against 351 in other side_bf1 dirs).
- `cargo test -p mungefs --lib fambaa`: 1 passed (the real `fambaa_shield` record: Type fambaa, 60/30,
  colour 255x4, specular 240 160 255, texture fambaa_shield2, scroll 0.1, 0xb28af6f4 0.8, on 10 s, off 2 s).
- `cargo test -p bake --lib class_closure`: 1 passed (also confirms the two key hashes).
- `cargo test -p manifest vehicle`: 2 passed (round trip and field order with `animated` last).
- `cargo test -p game --test suite turret_gunner`: census passes on the shipped tree (fambaas listed as not in
  any baked db) and on a tree with `bf1_nab1_h.ron` (BF1 NONE 2/2). `gunner_snipe::a_scoped_shot_at_a_turret_gunners_drawn_head_hits_it`
  fails here, and three gunner_snipe tests fail on main `7bb679779` too: these failures were already on main.
- `cargo clippy -p bake -p manifest -p mungefs --all-targets -- -D warnings`: clean.

## Measurements (this workstation)

- Bake gate: `scratch_bake.sh side classes maps` with the branch bake vs main's bake, both after the merge, then
  `cmp_bake.sh`: SAME=12273 DIFF=0 ONLY_IN_A=11 ONLY_IN_B=0. The 11 new files are `classes/bf1_nab1_h.ron`,
  its `load_order` copy, `side_bf1/effects/nab1_h/{effects.ron,textures/fambaa_shield2.ktx2}`, and
  `side_bf1/vehicles/nab1_h/{vehicles.ron, 2 models, 3 textures, walkers/nab1_walk_fambaa.glb}`. Before the merge
  the same comparison against base `2d8c81dc7` gave the same counts.
- `game --static-digest --map all` (64 lines, the same 2 Hunt rounds fail to build in all three: bf1_kas1/kas2,
  `cis_inf_officer_hunt` absent from the local bake): main binary on the shipped tree, the branch binary on the
  shipped tree, and the branch binary on the shipped tree plus the 11 new files are byte-identical.
- `one_player_gate.py`, no `--update`: every row matches, both on the shipped tree and on a copy with the 11 new
  files (bf1_hot1 702742aaa5212161, bf2_uta1 bfeaeb0d24de8db7, bf2_spa1 064e247849c498f3, LAN soak static
  digest 524ccf69f1e4a6ca). The gate reads missions from `<assets>/../missions`, so a copy of the assets
  needs a `missions` folder beside it, or the soak digest moves.

## Deviations

- The plan had one collision prim. The model carries 15, all baked.
- The plan's 10.5 m for `hp_fire` is 11.07 m at the bind pose.
- The plan's "map icon if missing" needed no line: `hud_dest_icon` is already `common_bf1`'s.
- "Cache key" here means the bake group versions (`side`, `classes` bumped). The pack's input key already covers
  the whole gameplay tree, NAB1_H.LVL included.

## Left

- FAMB-2: read these files (the `bf1_nab1` fx layer, `mission_side_files` adding `bf1_nab1_h.ron`, the
  buildings in the sim behind `--dev-fambaas`).
- The shipped `engine/assets_baked` does not hold the new files until the maintainer's next `rebake.sh side classes`.
