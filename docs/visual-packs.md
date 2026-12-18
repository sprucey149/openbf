# Optional visual packs

Visual packs are optional texture and mesh swaps that you supply yourself.
They are never part of the base game, and OpenBF ships none. A pack can also
carry [look data](#look-data): a colour grade and per-map brightness for the
High and Ultra graphics tiers. The launcher calls them texture packs. Pack
authors: the manifest and the file rules are below, from [Pack manifest v1](#pack-manifest-v1) on.

## In the launcher

1. Build the game once on the **Play** page.
2. Put each pack folder (the folder holding its `pack.json`) in
   `openbf_data/visual_packs/` in your OpenBF folder, beside `mods/`. On the
   **Textures** page, **Open folder** opens it. Grouping folders work as below.
3. Open **Textures** in the launcher and press **Rescan** if you just added a
   pack. It lists every pack it found, with how many files each would install
   and how many are missing or do not match your game. Problems are shown under
   the pack, and a pack with a problem can still be switched off.
4. Switch packs on or off (new packs start on), then press **Apply packs**. The
   launcher rewrites only the game archive; nothing is baked again. A setup
   build or a rebuild after an update applies the packs that are switched on.

The launcher uses the same rules as the build described below. A pack with an
error, or two packs replacing the same file, stops Apply packs before the game
changes; switch one off or fix it. If a pack has a problem during a setup build,
the game is built without packs and the problem is shown.

A game built with packs keeps the original of every file a pack replaced, so
switching every pack off and applying gives back the original game exactly. A
game built with no packs is the same as one built without this feature. The last
match report is saved as `openbf_data/logs/visual_packs.json`.

Applying unpacks the built game into `openbf_data` and writes the new archive
beside the old one before swapping them, so it needs free space of about one and
a half times the size of the unpacked game.

### HD textures are compressed

When a pack's texture is larger than the original (an HD pack), the launcher
stores it in the game as BC7, a compressed format graphics cards read directly.
It takes a quarter of the video memory of the uncompressed file and loses
little detail. Original textures, and pack textures the same size as
the original, are stored unchanged, and so is an HD texture whose width or
height is not a multiple of 4. Only the copy inside the game is compressed:
your pack folder is not touched.

Compressing takes time the first time a texture goes in: about half a second to
one second for each 2048 by 2048 texture on a 32-thread processor, and roughly 5
to 15 seconds on one core. The log shows how far it has got. The compressed
copies are kept in `openbf_data/visual_hd_cache`, so applying packs again, or
running setup again, reuses them and only compresses new or changed pack files.
Each copy takes about 5 MB for a 2048 by 2048 texture. Copies unused for 30
days are removed the next time packs are applied or setup runs, and the folder
can be deleted at any time. A game that got HD packs from an older
launcher, before they were compressed, is rebuilt once the next time you use
Apply packs. Switching every pack off still gives back the original game
exactly.

On graphics cards without BC7 support (the OpenGL path), the game unpacks these
textures when it loads them, about 0.05 seconds of one core for each 2048 by
2048 texture, and they then take the same video memory as before.

## From a source checkout

Unzip a prepared pack under `visual_packs/` in the repository root, then run the
normal build:

```sh
cd engine && cargo xtask pack
```

Each prepared pack has a `pack.json`, with its payload files below that manifest's
own folder. Packs can be direct children of `visual_packs/` or grouped recursively
inside a named mod folder. For example:

```text
visual_packs/
  upscaled_textures/
    endor/
      pack.json
      textures/bark.ktx2
    shared/
      foliage/
        pack.json
        textures/leaves.ktx2
  another_mod/
    pack.json
    textures/wall.ktx2
```

The grouping folders need no manifest. Each component is authored independently;
its payload paths stay relative to its own manifest, even after moving the whole
mod folder. Existing `visual_packs/<pack-name>/pack.json` layouts still work.
Remove a component or the whole named mod folder and run the same
command to revert. The cached stock bake stays intact; adding, editing or removing
a pack does not require `--rebake`. An absent or empty `visual_packs/` keeps stock
packaging. This changes the packaged game; development runs reading the stock
bake continue to use that bake.

Use `--visual-packs <dir>` for a different folder containing packs or bundles,
or select a prepared pack folder itself, such as
`--visual-packs visual_packs/upscaled_textures/endor`.
Relative option paths are relative to your current directory; the default is
always relative to the repository. An explicitly named folder must exist.
Discovery stops at every folder containing `pack.json`: that manifest owns its
whole subtree. Payload or preview descendants are never searched for additional
packs, even if they contain a `pack.json`. Put separately authored components
beside a pack root or below a manifest-free grouping folder.

Archives, preview images, authoring tools, symlink directories and directory trees
containing no packs are ignored and reported. Grouping folders containing a
discovered pack are not reported as ignored. Directory symlinks are never followed
during discovery below the selected lookup folder, including links back into that
tree. A discovered pack manifest is required to be valid, even if it would match
no assets. Ordinary builds need no network service, AI tool, Blender,
Pillow or additional executable to install prepared packs.

The build matches exact baked asset paths and accepted stock SHA256 hashes.
Missing targets and unfamiliar source variants are skipped, with counts and a
warning when a pack matches nothing. A replacement may cover several compatible
source profiles or map occurrences. It does not automatically apply to similarly
named files, alternative texture tiers or distant meshes. Two matching mappings
for the same target are an error; folder ordering never chooses a winner.
Errors stop before replacing the existing packaged game.

`openbf_data/logs/visual_packs.json` records each installed or skipped target, stock path,
accepted and actual stock hash, replacement digest, pack name, manifest digest,
ignored material and counts. Console output gives a short summary. Pack names
use stable forward-slash paths relative to the lookup folder, such as
`upscaled_textures/endor`; a directly selected pack uses its own folder name,
such as `endor`. Malformed manifests identify the exact component's `pack.json`.
Matching and validation run again on every build, including a cached bake. Only named,
present originals are hashed, once per path. Do not edit inputs during a build.

## Pack manifest v1

```json
{
  "version": 1,
  "replacements": [
    {
      "file": "textures/one.ktx2",
      "targets": [
        {
          "path": "bf1_rhn2/textures/name.ktx2",
          "sha256": ["<64 hexadecimal characters: SHA256 of accepted baked original>"]
        }
      ]
    }
  ]
}
```

`file` is relative to the pack root. Each target `path` is relative to
`assets_baked`, without an `assets_baked/` prefix. Use forward slashes on all
platforms. List additional accepted hashes in `sha256`, or additional paths in
`targets`, only after checking those variants' layout and interpretation.
Unknown fields, empty replacement/target/hash lists and malformed JSON fail.
Absolute paths, traversal, Windows drives or stream names, reserved device names,
directories and links outside the pack root fail. Pack directory symlinks are
ignored. Only files explicitly named in the manifest are installed.

## Look data

A pack may also carry a `look` object, with or without `replacements`. It
changes how the High and Ultra graphics tiers colour and light the picture,
and nothing else:

```json
{
  "version": 1,
  "look": {
    "grade": "grades/warm.cube",
    "exposure": { "bf2_kas2": -0.25, "bf1_hot1": 0.5 },
    "bloom_scale": { "bf2_mus1": 0.75 }
  }
}
```

- `grade` is a colour grade: a `.cube` file in the pack, the 3D LUT format
  image editors and grading tools export. It works on ordinary sRGB display
  colours, after tone mapping, so a grade made on a screenshot applies the
  same way in the game. The file must be UTF-8 text with `LUT_3D_SIZE` from 2
  to 64 and exactly that size cubed data rows of three numbers, red changing
  fastest. `TITLE`, comment lines starting with `#`, and a `DOMAIN_MIN` of
  `0 0 0` and `DOMAIN_MAX` of `1 1 1` are accepted. 1D LUTs, other domains
  and other keywords are refused. The game resamples it to 32 by 32 by 32.
- `exposure` makes a map brighter or darker, in stops (+1 is twice as
  bright), from -4 to 4.
- `bloom_scale` multiplies the strength of the glow around bright light on a
  map, from 0 to 4.

Maps are named by their baked folder name, such as `bf2_kas2`. At least one of
the three must be given, and unknown fields fail like the rest of the
manifest. Two enabled packs that both give a grade, or both give a value for
the same map, conflict: switch one off.

Look data only adjusts effects the chosen graphics tier already draws. Low and
Medium ignore it, and so does High when the automatic quality setting has
turned its HDR off. A pack cannot turn on an effect. It is never part of the
multiplayer check: players with different look packs, or none, can play
together. The launcher stores it in the game archive beside the game data,
and switching the pack off and applying removes it.

## Texture author requirements

Use the native KTX2 container, under an existing `textures/` path or a map's
`load/` path. Pack validation accepts uncompressed, straight-alpha, 2D RGBA8
sRGB (vkFormat 43, BT709), one face, no array layers, the bake's basic RGBA
descriptor, no extra orientation/swizzle metadata and a complete correctly sized
mip chain down to 1 by 1. It also accepts BC7 sRGB (vkFormat 146) in the layout
the launcher itself writes for HD textures: the basic BC7 descriptor, a top level
that is a whole number of 4 by 4 blocks, the same complete mip chain, and each
level starting on a 16-byte boundary. Ship RGBA8 unless you have a reason not
to; the launcher compresses larger textures itself. Dimensions must preserve the
original aspect ratio and be at most 8192 on either axis. Other compressed GPU
formats, Basis, linear/normal-map reinterpretations and renamed PNG/JPEG files
are refused. Alpha-bearing textures must preserve the
original dimensions and **every alpha sample at every mip**; opaque textures may
change resolution while remaining fully opaque at every mip.

Preserve UV and atlas layout, orientation, palette, intended material use and
alpha meaning. Validation cannot determine whether new RGB artwork respects
those requirements. Prepare and review mip filtering offline. A higher-resolution
sheet cannot repair incompatible UV layouts between source variants. Cover
`.tier2.ktx2` and `.dtl.ktx2` separately where appropriate. PNG is currently
excluded: no baked PNG presentation targets have been demonstrated in this scope.
RON, scripts, audio, missions, class data and collision cannot be replaced.

## Static mesh author requirements

The existing `bf1_rhn2/models/rhn_bldg_catacombs_wall.glb` substitution remains
supported with its existing checks. New static geometry uses separate draw
companions. The currently audited companion targets are:

- `bf1_end1/presentation/models/end_prop_rocks.glb`
- `bf2_end1/presentation/models/end_prop_rocks.glb`
- `bf1_rhn2/presentation/models/rhn_bldg_damagedwall_01.glb`

These are explicit entries in the shared `presentation_models.json` registry,
not permission to replace arbitrary `models/*.glb`. Additional entries require
their own consumer and placement audit. Soldiers, heroes, vehicles, weapons,
attachments, skins, animation, terrain, contact surfaces and collision meshes
remain excluded.

A companion target adds `placement_sha256`, a nonempty list of accepted SHA256
hashes for that map's stock `manifest.ron`. Its ordinary `sha256` list identifies
the original **`models/<name>.glb`**, which remains the camera's model. For example:

```json
{
  "file": "models/rock.glb",
  "targets": [{
    "path": "bf1_end1/presentation/models/end_prop_rocks.glb",
    "sha256": ["<SHA256 of bf1_end1/models/end_prop_rocks.glb>"],
    "placement_sha256": ["<SHA256 of bf1_end1/manifest.ron>"]
  }]
}
```

Both gates must match. An unfamiliar or missing placement manifest is reported
as a hash mismatch. The receipt includes `stock_path` and the placement path,
accepted hashes and actual hash. The native writer also requires a stock map
placement through a rigid `prop` or `building` class, without a door, turret rig,
hardpoints, attachments or build-zone substitution. It imports the stock and
companion GLBs and checks their rigid format, metadata, bindings and bounds
before opening the output.

The archive retains every stock model and adds only the matched companions.
Only the world submesh uploader reads these companions. `Scene.meshes`, camera
triangles and fallback, collision, bounds, gameplay spheres, joints, other model
readers and LOD selection continue to use stock files. Adding or removing a
companion therefore does not substitute its detailed surface into the camera.
Removing the pack removes the extra archive entries on the next build. A
successful install does not prove that a particular LOD or placement draws it.

The file must be a self-contained GLB 2.0 with one internal binary buffer, one
rigid mesh and indexed opaque triangle primitives. External buffers/images,
embedded images, glTF extensions, skins, animations and morph targets fail.
Preserve the baked nodes and scenes, mesh name, all mesh extras (especially
`sphere` and `vis_top`), ordered primitive material bindings and **complete baked
material metadata** exactly. Preserve original bounds within 0.000001 metres.
Positions, normals and UVs must be finite and well formed; indices must stay in
range and any vertex alpha must remain opaque. Mesh density can change.

The game binds textures using baked material **names**, including map/common
registry resolution and texture tiers; an embedded glTF image is not a substitute
for a matching KTX2 replacement. Exporters often strip the bake's material/light
extras and gameplay/culling metadata. Restore those fields during preparation,
remove unused image/PBR references, and validate the final GLB with the native
loader. Do not simply rename an exporter result.

Check the actual baked draw binding on each profile. Some mixed-source bakes draw
a separately named model; a matching path/hash records a file substitution, not
proof that it is selected in every scene or LOD. Other LODs remain stock. The
collision archive entries and manifests remain stock, so relief must stay within
the established surface bounds. Bounds and metadata checks do not prove visual
alignment, silhouette fidelity, coverage, LOD transitions or gameplay acceptance;
review them headlessly against each source and then in play before accepting a
pack.

Keep prepared packs and all game-derived art local. This repository ships only
the loader, validation, synthetic checks and authoring instructions.
