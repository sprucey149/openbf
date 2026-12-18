# Kashyyyk MEGA — OpenBF merge pack (recipe only, no assets)

**Status: STAGES A–F DONE — the map builds end to end and is registered (2026-12-18).**
Map hand-editing was DONE first (all changes recorded in `spec.json` → `additions`: 39 added
instances + 8 transform nudges, original assets only). The merge tooling
(`tools/kas_me_tools/`, one Rust pass) does terrain + water (A), entities/manifest (B) and
nav (C); `--build --only A,B,C,D,E,F` runs green and verifies. Stage D locks in the
user-accepted BF1 sky/lighting/water look, E writes the Conquest mission, and F verifies the
engine registration (catalog entry + test exemption) that makes the map selectable. The
merged map passes OpenBF's `all_maps_load` suite (loads, conquest CPs, mission parses, nav
self-consistent).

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

Registration is **not** a local output — it is engine code committed on `mega`: a gated
"Kashyyyk MEGA" `MapEntry` in `ui/shell/catalog.rs` (listed only when the bake exists) plus
a `kas_me` naming exemption in the `all_maps_load` test. Stage F verifies both are present.

## Pipeline (stages + status)

| # | Stage | What it does | Status |
|---|-------|--------------|--------|
| A | Terrain merge | Resample BF1 + BF2 heightfields into ONE 384² grid in BF2's frame (BF1 rotated −45°/translated per spec, trimmed east of the scene cut; BF2 exact where it wins the max-envelope; BF1 flat east filler replaced by seabed), rebuild the water mesh + wet mask | **DONE** — `tools/kas_me_tools/src/terrain.rs`; merged `terrain_kas2.glb` (293,378 tris) + faithful `water.glb` (engine `diffuse_lattice` replica, 941 wet cells, level −5.0); base surface only in v1 (layer painting + lowres LOD deferred) |
| B | Manifest merge | Combine both `manifest.ron`s: instances, paths, regions transformed + namespaced; BF2 roster/colors as the identity layer; additions from spec applied | **DONE** — `tools/kas_me_tools/` (Rust, reuses `crates/manifest`); verified against the accepted Blender scene (354/354 props within 0.5u) |
| C | Nav merge | Merge `plnp`/`routes` so bots cross the seam; rename arc blocks | **DONE** — runs inside `kas_me_tools` with stage B: 208 hubs / 273 arcs (3 seam arcs), route tables rebuilt, plnp records rebuilt; verified (tiles exactly, rows exist, graph connected) |
| D | Water / sky / lighting | BF1 water texture + BF1 sky/lighting (user-accepted look); merged water meshes at the common level (z=−5, seabed −6.35) | **DONE** — verifies the merged manifest carries BF1's `lighting` (sun dir/color + ambient, field-by-field), BF1 `sky` (kas2 dome + mountains) and the BF1 water texture (`kas2_water_b1`, level −5.0). BF1 is the merge base, so the look is inherited; this locks it in against drift. |
| E | Mission generation | Base = BF2 `kas2` Conquest (GCW) values read from the builder's local `bf2_kas2_con.ron`; spec overrides (name, rosters, heroes, CP policy); written locally | **DONE** — writes `engine/missions/kas_me_con.ron` from the local `bf2_kas2_con.ron` (BF2 identity: red-vs-imp CPs CP1CON/CP3CON/CP4CON/CP5CON, Chewbacca + Boba Fett, Wookiee locals), re-pointed at `kas_me`; `source_game: bf2` matches the merged manifest so `baked_map_missions_parse` passes. |
| F | Registration | Catalog entry + conquest_defaults + test-exemption notes printed as patch text | **DONE** — verifies the engine registration: a gated `MapEntry` ("Kashyyyk MEGA") in `ui/shell/catalog.rs` (listed only when the bake exists, so stock builds/CI never show a dead row) + a `kas_me` naming exemption in the `all_maps_load` test. `conquest_defaults` is not required (battle.rs falls back to the mission's own tickets). |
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