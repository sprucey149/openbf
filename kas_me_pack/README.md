# Kashyyyk MEGA — OpenBF merge pack (recipe only, no assets)

**Status: READY FOR TOOLING.** Map hand-editing is DONE (2026-12-18): all changes are
recorded in `spec.json` → `additions` (39 added instances + 8 transform nudges, original
assets only, exact matrices captured from the scene diff). Remaining work is implementing
stages A–C tooling; then `--build` runs end to end. Stages below marked `[STUB]` are
planned, not implemented.

## What this is

A **deterministic build recipe** for "Kashyyyk MEGA" — one merged playable map built
from the two original Kashyyyk maps (BF1 `kas2` + BF2 `kas2`) that ship with OpenBF.

This pack contains **no game assets and no game-derived data files** — only code and a
spec of instructions (transforms, merges, mission design decisions). Every number that
comes from the games is recomputed at build time from the builder's own copies, exactly
like OpenBF itself does for all 34 original maps (see the repo `.gitignore`: baked data,
extracted data and generated mission RONs never leave a machine).

## What you need (recipient machine)

1. An OpenBF checkout that builds (`python scripts/pack.py` works on it — Rust + Python 3.10+).
2. Your own copies of **both** games in `iso/` (BF1 and BF2 — OpenBF requires both anyway).
3. A completed bake: `engine/assets_baked/bf1_kas2/` and `engine/assets_baked/bf2_kas2/`
   must exist (produced by `pack.py`).

## Quick start (once implemented)

```bash
cd openbf
python <pack>/merge_kas_me.py --plan     # show what would happen, change nothing
python <pack>/merge_kas_me.py --build    # build assets_baked/kas_me + missions/kas_me_con.ron
python <pack>/merge_kas_me.py --check    # re-verify build against recorded checksums
```

Output (all local, all gitignored by OpenBF's rules):
- `engine/assets_baked/kas_me/` — the merged map (terrain, entities, paths, nav, water, sky)
- `engine/missions/kas_me_con.ron` — the merged Conquest (GCW) mission
- registration snippets for `ui/shell/catalog.rs` ("Kashyyyk MEGA") + `conquest_defaults`

## Pipeline (stages + status)

| # | Stage | What it does | Status |
|---|-------|--------------|--------|
| A | Terrain merge | Resample BF1 + BF2 heightfields into ONE grid in BF2's frame (BF1 rotated/translated per spec), blend texture layers, union cutters, rebuild lowres LOD, bridge the seam band | `[STUB]` — needs the heightfield tooling (see plan file §3) |
| B | Manifest merge | Combine both `manifest.ron`s: instances, paths, regions transformed + namespaced; BF2 roster/colors as the identity layer; additions from spec applied | **DONE** — `tools/kas_me_tools/` (Rust, reuses `crates/manifest`); verified against the accepted Blender scene (354/354 props within 0.5u) |
| C | Nav merge | Merge `plnp`/`routes` so bots cross the seam; rename arc blocks | **DONE** — runs inside `kas_me_tools` with stage B: 208 hubs / 273 arcs (3 seam arcs), route tables rebuilt, plnp records rebuilt; verified (tiles exactly, rows exist, graph connected) |
| D | Water / sky / lighting | BF1 water texture + BF1 sky/lighting (user-accepted look); merged water meshes at the common level (z=−5, seabed −6.35) | partially spec'd |
| E | Mission generation | Base = BF2 `kas2` Conquest (GCW) values read from the builder's local `bf2_kas2_con.ron`; spec overrides (name, rosters, heroes, CP policy); written locally | scaffolded |
| F | Registration | Catalog entry + conquest_defaults + test-exemption notes printed as patch text | scaffolded |
| V | Verify | SHA-256 of every output file → `kas_me_checksums.txt`; `--check` re-runs and compares | **DONE** — built into `--build` |

## The spec (`spec.json`)

Everything decided so far lives in `spec.json`: map key/label, the exact merge transform
(recomputed from each builder's bakes, same algorithm as the accepted Blender merge),
BF2 identity layer (roster, heroes, Wookiees, red/blue CP colors), CP policy, boundary
policy (union of the 3 original shapes + seam patch), sky/light/water choices, and an
empty `additions` list — **the hand edits go there** (original-asset placements, path
edits, boundary patches). When the map editing is done, the additions list is populated
and the stub stages implemented against it.

## Hand-edit workflow (while the map is being finished)

1. Edits are made in the Blender reference scene / by the map author, **original assets only**.
2. Each edit is translated into a recipe instruction (an `additions` entry or a spec
   change) — never a published data file.
3. Anyone (including the author) builds from the recipe → identical map, checksums match.
4. Terrain-geometry edits go in as merge-tool parameters; placement/entity edits go in
   as `additions.instances`.

## Legal note

Publishing this pack publishes **instructions**, not content. It is the same posture as
OpenBF itself: the engine and tools are open; the games' content is rebuilt privately by
each player from their own copies. Do **not** upload `dist/openbf*`, `assets_baked/`,
generated mission RONs, or anything from `extracted/`.