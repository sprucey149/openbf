# Branding: the application icons

There are two icons.

- **The launcher's logo**, our own drawing: a light armor plate shaped like a shield,
  with a helmet-blue crest band across the top (base #7895BF, the blue of the
  game's helmet), OPEN cut into the band in white with a thin dark keyline, a blue
  chevron, and a dark BF in the middle. The letters are drawn in the style of the
  game's menu font (light, wide, rounded-square) but are original shapes, never
  traced from the font. `branding/launcher-logo.svg` is the source of truth, for
  docs and GitHub as well. The launcher draws the same paths in code
  (`engine/crates/launcher/src/icon_art.rs` with the small rasterizer in
  `logo_raster.rs`: exact coverage on 15 sub-rows, the same bytes on every OS), so
  no raster image of it is committed. A test keeps the code's path data and colours
  equal to the SVG, and another compares the drawing with `rsvg-convert` renders of the SVG at 16 and
  32 px. It ships with the launcher from GitHub.
- **The game's icon**, the classic Battlefront II clone trooper's helmet, drawn from
  your own copy of the games. No helmet artwork is kept in the repository: like every
  other picture the game shows, it exists only after your copy has been built, by the
  launcher or by `scripts/pack.py`. The Linux application entry's text template,
  `branding/linux/openbf.desktop.template`, is the other committed branding file
  besides the logo SVG.

## The launcher's logo on each platform

- **Windows.** `engine/crates/launcher/build.rs` writes the logo as an `.ico`
  (16 to 256 px, PNG entries) to `OUT_DIR` and links it into `openbf-launcher.exe`
  (released as `OpenBF.exe`) through `build_icon.rs`, on every Windows build. The
  launcher ignores `OPENBF_ICON`, which only the game takes.
- **macOS.** The release workflow runs `openbf-launcher --write-app-icon app_icon`,
  and `scripts/release_stage.py stage --icns app_icon/OpenBF.icns` puts it in
  `OpenBF.app/Contents/Resources/` and names it `CFBundleIconFile` in `Info.plist`,
  before the ad-hoc signature. `smoke-check --require-icon` checks both.
- **Every OS.** The launcher window sets the logo as its window icon. X11 and Windows
  show it; a Wayland session uses the desktop entry below, and macOS the bundle.

## The game's icon after a launcher build

When setup succeeds, the launcher runs the built game's `--render-icon` (it reads the
trooper from `openbf.pak`, about 2 s cold and well under 1 s warm on a desktop GPU)
and keeps `openbf_data/icons/openbf.png` (256 px) and `openbf.ico`. A failed render
only logs a line and keeps an earlier icon. The game window loads that PNG as its
icon and, on Linux, uses the app id `openbf`.

With **Options > Desktop shortcut** on (the default), a release install also gets:

- **Linux:** `$XDG_DATA_HOME/applications/openbf.desktop` (Name openbf, Exec the
  launcher, Icon openbf, StartupWMClass openbf, so the game window matches it) and a
  hidden `openbf-launcher.desktop` for the launcher window, with
  `icons/hicolor/<size>/apps/openbf.png` and `openbf-launcher.png` (16 to 256 px). An
  entry the launcher did not write (one from `scripts/install_linux.sh`) is kept.
- **Windows:** a Start Menu shortcut `openbf.lnk` to the launcher with the helmet
  `.ico`, written by one PowerShell call (WScript.Shell) when it is missing or the
  icon changed.
- **macOS:** no shortcut; the app bundle shows the launcher logo, and the game window
  and Dock keep the default icon (winit sets no window icon on macOS).

Turning the option off removes the launcher's own entries. A development checkout
skips the shortcuts unless `OPENBF_DESKTOP_ENTRY=1`.

## How `scripts/pack.py` makes it

`scripts/pack.py`, after the bake and before it packs the game:

1. runs `game --render-icon engine/branding_baked/openbf.png --assets engine/assets_baked`.
   `engine/crates/game/src/icon.rs` loads the first trooper body the bake wrote:
   BF2's `side_bf2/soldiers/rep_inf_ep3trooper.glb` (the Republic rifleman), then
   BF1's `side_bf1/soldiers/rep_inf_trooper.glb`, then BF2's `rep_inf_trooper.glb`.
   It draws the helmet alone (every bone but the head folds away) in its bind pose,
   from three-quarters in front, with a narrow lens, a key light, a cool rim light and
   soft ambient light. It draws it headless at 2048 px, twice, over black and over
   white, and takes the transparency from the difference (no render pass writes alpha).
   It then filters the result down to 1024 px and centres the helmet in the square.
2. runs `python3 scripts/make_icons.py --out engine/branding_baked`, which writes each
   platform's container beside the master:

| path under `engine/branding_baked/` | what it is |
|---|---|
| `openbf.png` | the 1024 px master, RGBA |
| `windows/openbf.ico` | 16, 24, 32, 48, 64, 128, 256 px, PNG-compressed entries |
| `macos/openbf.iconset/` | `icon_16x16.png` … `icon_512x512@2x.png`, `iconutil`'s names |
| `macos/openbf.icns` | the same container, written as bytes (`icp4`…`ic14`) |
| `linux/hicolor/<size>/apps/openbf.png` | the icon-theme sizes, 16 to 512 px |

`engine/branding_baked/` is git-ignored, like `engine/assets_baked/`, because it is a
picture of the games' own content.

If the render fails (no trooper in the bake, no GPU adapter, an old `--game-bin`),
pack.py prints one `note:` line and packs the game without a new icon. It never fails
the pack over the icon. A previous render's containers are kept.

## How the icon reaches each platform

- **Windows.** Windows shows the icon stored in the `.exe`. pack.py runs cargo with
  `OPENBF_ICON` set to `engine/branding_baked/windows/openbf.ico`.
  `engine/crates/game/build.rs` runs `build_icon.rs`, which finds `rc.exe` (through
  `WindowsSdkDir`, then `C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64`,
  then `PATH`; `windres` on a MinGW target), compiles the `.ico` into `openbf.res` in
  `OUT_DIR`, and passes it to `link.exe` with `cargo:rustc-link-arg-bin=game=…`.
  On the first pack the `.ico` does not exist yet when the game is first built, so
  pack.py builds it again after rendering it. The build script watches the file, so
  that second build relinks `game.exe` with the icon, and later packs do nothing extra
  unless the icon changes. `dist/openbf.exe` is a copy of that binary. The launcher
  uses the same `build_icon.rs` for its own logo, never the helmet.
- **Linux.** An executable carries no icon, so the icon comes from the icon theme and
  the application entry. pack.py writes `dist/openbf.desktop` beside the game from the
  template. `scripts/install_linux.sh` installs it to
  `~/.local/share/applications/openbf.desktop` and copies the rendered PNGs to
  `~/.local/share/icons/hicolor/*/apps/openbf.png`, then refreshes the desktop and icon
  caches when those tools exist. With no render it installs the entry alone. The entry
  file is named `openbf.desktop` and `StartupWMClass=openbf`, which is what a Wayland
  session matches an app id against.
- **macOS.** `scripts/pack.py --app-bundle` (the default on macOS) writes
  `dist/openbf.app`. Its `Info.plist` names `CFBundleExecutable=openbf`,
  `CFBundleIconFile=openbf.icns` and `CFBundlePackageType=APPL`. The game,
  `openbf.pak` and `openbf_data/` go in `Contents/MacOS/`, because that is where
  `pak::find_archive` and `game::profile::data_dir` look: beside the running
  executable. The rendered `openbf.icns` goes in `Contents/Resources/`. Packing again
  keeps the bundle's `openbf_data/` (profiles, saves, logs). A flat `dist/openbf_data/`
  from a pack before the bundle is merged in: files the bundle lacks are moved in, and
  a file both have keeps the bundle's copy, with the other left in place and named in
  the summary. A bundle `openbf.pak` left from an earlier split build is removed when
  the new build is one file. Nobody has run a macOS bundle yet. The layout is pinned by
  `scripts/tests/test_pack_limits.py` (`MacOsBundle`), and the `.icns` is written as
  bytes here because macOS 10.7+ reads PNG in every entry type.

## A development build

A plain `cargo build` or `cargo test` with no `OPENBF_ICON` embeds nothing and prints
nothing, on every OS. `build_icon.rs` only acts for a Windows target, and only when
`OPENBF_ICON` names a file that exists. To render the icon by hand from a checkout's own
bake:

```bash
cargo run -p game --release -- --render-icon engine/branding_baked/openbf.png --assets engine/assets_baked
python3 scripts/make_icons.py          # the containers, beside the master
python3 scripts/make_icons.py --check  # fail when a container does not draw what the master draws
```

## Notes

- `--check` compares what each container draws (pixels, and the set of entries in
  each container), not bytes, so a different Pillow version is not reported as stale.
  `scripts/tests/test_make_icons.py` tests every container from a synthetic image drawn
  by the test itself. It runs in `python3 -m unittest discover -s scripts/tests`.
- The game window takes `openbf_data/icons/openbf.png` as its icon when the launcher
  rendered one (`game::icon::identify`); without it the OS shows the bundle,
  `.desktop` and `.exe` icons.
