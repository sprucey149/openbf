# Galactic Conquest P1 result: galaxy definition, openbf layer, bake

Date: 2026-11-29. Packet P1 of [GALACTIC_CONQUEST.md](GALACTIC_CONQUEST.md) §7, base `ba7a6d893`
(main). Branch `claude/gc-setup`. Tags: [V] read or run, [D] derived, [H] hypothesis.

Nothing a player can reach changed: the bake writes one new file, `galactic/galaxy.ron`, that
nothing reads yet; the Galactic Conquest row stays grey. The file is part of the `common`
group's output, so `common` is bumped (8 to 9) and the card declares `rebake=common`; no other
group's output changes.

## What was built

- `engine/crates/manifest/src/galactic.rs`: the schema. `GalaxyDef` (bodies with kind `Planet`,
  `Station` or `Star`; sites with role `Ground`, `Orbital` or `Space`; era-tagged lanes
  `LaneEras::All | Only([...])`; eras with sides, bases, starts and fleet looks; scenarios;
  economy; bonus parameters; AI tuning) and `GalaxyLayer`, the format openbf's layer uses and a
  mod overlay will use. Every keyed collection is a `BTreeMap` or a sorted `Vec`; `GalaxyDef` has
  no `serde(default)`. A body's `sky_world` defaults to `spa` (`DEFAULT_SKY_WORLD`) unless it is
  a stock planet.
- `engine/crates/mungefs/src/lua50/eval.rs`: `EvalEnv::new_table` and `EvalEnv::call`, so the
  bounded static evaluator can call a script's init function with a stub `this` (the plan's
  "function-call entry"). No existing path changed.
- `engine/crates/bake/src/galactic.rs`: reads the eleven Galactic Conquest data scripts out of
  the BF2 shell LVL (`init_common/cw/gcw`, `start_all/cis/imp/rep`, `purchase_tech`,
  `purchase_unit`, `fleet`, `ai`), validates the stock tables, merges
  `bake/src/galactic/openbf_layer.rs`, validates the merged galaxy, writes
  `galactic/galaxy.ron`. `bake galactic <SHELL.LVL> <out-dir> [--pc-lvl-dir]` never fails: on
  any problem it prints the reason, removes a stale `galaxy.ron` and writes nothing.
- `engine/crates/manifest/src/galactic/rules.rs`: the merge and graph rules as pure functions
  the bake, the runtime `Galaxy` (P2) and mod overlays (P8) share: `apply_layer_bodies`,
  `apply_overlay`, `site_tags`, `site_links`, `union_lanes`, `era_lanes`, `hops`, `validate`,
  `validate_era`, `check_loaded`.
- Both rebake pipelines (`scripts/rebake.sh` and the launcher's `pipeline/rebake.rs`) run the
  step in the common group after `bf2_gal1` (its scene names are checked against that bake); a
  failure is logged, never returned. `scripts/gates.py` files `galactic/` under `common`.

## Design choices made in the packet [D]

- **Sites store `(game, code)`, not the catalog key.** The catalog key depends on the bake's
  directory names (legacy `tat1`, `tat2`), so the definition keeps the pair the catalog builds its
  key from and the runtime resolves it. Site ids stay `bf1.<code>`, `bf2.<code>`,
  `mod.<mod>.<code>`.
- **No source digests in `galaxy.ron`.** Embedding the shell digest would make every copy's file
  differ. The digest is logged instead, and the layer's `known_sources` names the copies read so
  far (the console and Xbox copies); another digest only warns.
- **Card order comes from the layer.** The Xbox copy lists the shop's cards in a different order
  from the console copy [V], so `card_order` joins `card_costs` (decision D6) as a value the
  openbf layer sets for every copy.
- **Card costs are not read from the scripts.** The stock table keys each cost by a boolean
  (research vs play), and the static evaluator keeps only string and number keys. The costs come
  from the layer for every copy anyway (D6), so extraction would be evidence only; card names,
  bonus ids, meshes and AI hints are read.
- **AI hints become site tags.** Each stock hint pattern maps to a tag: `^abc` to `code:abc`,
  `con$`/`ctf$` to the mode, `.*` to `any`. The bake tags every site `con` or `ass`, `space` for
  space sites and `code:<first three letters>`, so the stock hints keep their meaning.
- **Star nodes are in an era when they have a lane in it.** `star10` has no Clone Wars lane, so it
  is not a Clone Wars node; the connectivity and two-lane rules apply to the nodes of each era.
- **Site economy defaults live in `Economy`** (`site_values`, `base_values`, `space_values`,
  `hold_bonus`, `base_hold_bonus`), and a site or body may override them. Base sites are named
  per era in `EraDef::bases` (Endor's BF2 site is a base in GCW only).
- **The openbf layer is RON inside a Rust constant** (`bake/src/galactic/openbf_layer.rs`): the
  public export refuses `.ron` files as possible game data. Mod overlays stay `.ron` files on disk.
- **Layer merge is the mod hook.** A layer body whose id exists gains the layer's sites (a test
  applies an overlay adding `mod.dune.tat4` to the built Tatooine through `apply_overlay`, and
  the new site joins the default ring); a new id adds a body; declaring a site twice is refused;
  a frontier body with one lane is refused. Lanes from a layer widen a pair's eras (union).
- **Derived data is not stored.** Site tags beyond the layer's own and default links
  (`links: None`) are computed by the shared rules when read; `Scenario` has no fleet field,
  since every stock start script picks each side's fleet from the era's `planetStart`.
- **The openbf layer decides the galaxy.** The bake refuses any copy whose merged result is not
  the pinned galaxy (`PINNED_LANES`, `PINNED_HOPS`, `PINNED_GALAXY`), after cross-checks that
  name the reason: identifier-shaped strings, side codes and text keys, unit classes, card hint
  tags, scene names against `bf2_gal1`, and an evaluator run that no bound cut short
  (`EvalEnv::stopped`). An unknown digest that passes warns.

## Acceptance

| Check | Result |
|---|---|
| Stock tables equal §2.2 for the console copy (13 planets per era, 34/38 lane pairs, the one-way star17 lane, values, bases, starts, missions, space pools, fleet classes, scenario holdings, cards, unit and fleet costs, start credits, AI tuning) | pass [V] |
| 18 bodies + 12 star nodes; 40 sites: 33 ground, 1 orbital (Tantive IV, marker `tantive`), 6 space | pass [V] |
| 49 lanes: 42 every era, CW-only cor-myg, pol-star02, star02-star20, star15-star17; GCW-only star07-star10, star10-star12, star10-tat; CW plays 46, GCW 45 | pass [V] |
| Base hops: GCW Hoth-Endor 9, CW Geonosis-Kamino 2 | pass [V] |
| Coverage: every map of the catalog's own tables (16 BF1 + 24 BF2, read from `ui/src/shell/catalog.rs`) is exactly one site, in a galaxy both eras share; every space map is a bound site | pass [V] |
| Each era connected, every node at least two lanes, without Bespin, Rhen Var or both (and GCW Hoth-Endor stays 9 in each case); dropping one Bespin lane is refused | pass [V] |
| Every site has a default mission file (`<key>_con.ron` or `<key>_ass.ron`) in the generated missions | pass [V]; the GC pick itself (own mission or cross-era fallback) is P3/P4 |
| Another copy gives an identical galaxy | Xbox copy: byte-identical `galaxy.ron` (sha-256 `0f1b9612...`, 39 641 bytes; 14 572 with whitespace stripped) [V]. PC: refuses with "unsupported source", deferred to packet P1b (plan §7; open item (a)) |
| Corrupt copy: no output, logged reason, stale file removed before reading (corrupted script bytecode, a garbled byte in a kept string, a wrong scene name, a cut-short evaluator, truncated LVL, missing file, no baked scene, PC LVL dir) | pass [V] |
| Seeded corruption, 1-4 bytes inside the GC scripts of the console SHELL.LVL, debug-built bake, seeds 7 and 11, 300 runs each | 421 no output, 179 the reference bytes, 0 another galaxy, 0 panics [V] (before the fixes the review saw a garbled `fleet_stroke` bake, and this run first caught a garbled `common.sides.all.naue` key, now refused by the side-key check) |
| Byte-deterministic rerun; re-encoding the parsed file gives the same bytes | pass [V] |
| `bake_versions.py check --base main` | pass: `common` bumped to 9, every other group recorded neutral |
| `scripts/cmp_bake.sh` shows only `galactic/` | `common` group [V]: a scratch bake with this branch's bake against one with the base commit's (`ba7a6d893`), same machine and inputs: SAME=2314 DIFF=0 ONLY_IN_A=1, the one file `galactic/galaxy.ron` (byte-identical to the test bake). Against the shipped `engine/assets_baked` both scratch trees show the same 1 275 OGG differences (`bf2_gal1/sounds/streams`, `common_bf2/shell/sounds`), so those come from the shipped tree's older bake, not this branch. The other groups were not scratch-baked: their code is unchanged apart from new items in `mungefs`/`manifest` (open item (d) until the landing gate's full bake runs) |

## Not done here, for later packets

The open P1 items are listed in the plan, §7 P1 "Open after P1", so P6 cannot make the row
live while they are open: (a) the PC shell (packet P1b), (b) the GC-pick mission test (with
P3), (c) card-cost extraction (evidence only), (d) the full-tree bake gate (below).

- `galaxy.ron` rides the `common` group; a `GALAXY_FORMAT` change bumps `common` again. A
  separate `galactic` group can replace this before P6 if that proves too costly.
- Save size: the stripped definition is 14 572 bytes, near P2's 16 KB budget; P2 measures it
  with the binary encoder (plan §4.4).
- Globes for Bespin and Rhen Var (D3) and the anchors' positions are the renderer's (P5).
