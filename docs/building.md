# Building from source

Players do not need this: they use the launcher from the
[releases](https://github.com/sprucey149/openbf/releases/latest). This page is
for contributors. Read [CONTRIBUTING.md](../CONTRIBUTING.md) before you start
on a change.

## Tools

| | All systems | Plus |
|---|---|---|
| Rust | [rustup](https://rustup.rs). `engine/rust-toolchain.toml` pins the version. | |
| Python | 3.10 or newer on `PATH`, only for some developer scripts (`scripts/rebake.sh` by hand, the gate tools). Building, packing and setup do not use it. | |
| ffmpeg | With the Vorbis encoder, on `PATH` (or `OPENBF_FFMPEG`). Release downloads carry their own; `cargo xtask release ffmpeg` builds the same one (`engine/xtask/src/release/ffmpeg.rs` has the commands). | |
| Linux | | ALSA and udev headers: `alsa-lib-devel systemd-devel` (Fedora), `libasound2-dev libudev-dev` (Debian, Ubuntu) |
| Windows | | Visual Studio C++ Build Tools (rustup offers them), and CMake for VR (`winget install Kitware.CMake`) |
| macOS | | `xcode-select --install`. The game builds without VR (below). |

## Build and run

Linux, and Windows with CMake:

```sh
cd engine
cargo build --release -p launcher -p bake -p game
./target/release/openbf-launcher
```

macOS, and Windows without CMake, build the game without VR (as the release
build does on macOS):

```sh
cd engine
cargo build --release -p launcher -p bake
cargo build --release -p game --no-default-features
./target/release/openbf-launcher
```

- The launcher sees it runs from a checkout. It finds `bake` and `game` in
  `engine/target/release` (or `debug`), builds the game into `dist/openbf`
  and keeps its data in `dist/openbf_data/`.
- Setup and Play work as in a release (see [install.md](install.md)).
  A checkout never updates itself.
- Never upload or share anything under `dist/`: it holds the games' own
  content.

## Checks

```sh
(cd engine && ./ci.sh)                                # fmt, clippy -D warnings, build, tests, doctests
python3 -m unittest discover -s scripts/tests         # script tests, from the repository root
scripts/gpu_tests.sh                                  # GPU tests, one at a time
(cd engine && cargo test --locked -p xtask)           # release and other xtask tools
```

Many tests need baked assets and skip without them. Some script tests (the gate
tests among them) also read maintainer-only files and fail in a public checkout.
Report which checks ran.
`scripts/README.md` lists every script.

## cargo xtask pack

`cargo xtask pack` (run in `engine/`) builds `game`, `bake` and the launcher,
then runs the launcher's own setup on your copies, so it takes the same path
as a player's build. It reads an `iso/` folder at the repository root (and
`PC_swbf1_exe/`, `PC_swbf2_exe/` when present), or the paths you name with
`--game-files <path>` or `--bf2-ps2 <disc>`-style flags, and writes
`dist/openbf` and `dist/openbf.pak`. Use it for:

- `cargo xtask pack --bake-only`: keep the checkout's own
  `engine/assets_baked` and `engine/missions` current for tests and sweeps
  (`--baked <dir>` and `--missions <dir>` put them elsewhere);
- [visual packs](visual-packs.md) in a `dist/openbf` build (the launcher applies them from its **Textures** page);
- the app icon ([branding.md](branding.md)).

A second run bakes only the groups whose inputs or versions changed and says
why; `--rebake` bakes everything. A full pack reuses groups from the game it
built last; `--bake-only` reuses them from the kept `engine/assets_baked`,
whose record is in `engine/assets_baked.groups/`. `cargo xtask --help` lists
its options.

## Releases

Releases are built by GitHub Actions (`.github/workflows/release.yml`) when the
maintainer pushes a `vX.Y.Z` tag. Each needs curated notes in
`docs/release-notes/`. [release-signing.md](release-signing.md) has the
signing and update contract.
