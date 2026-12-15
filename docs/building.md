# Building from source

Players do not need this: they use the launcher from the
[releases](https://github.com/sprucey149/openbf/releases/latest). This page is
for contributors. Read [CONTRIBUTING.md](../CONTRIBUTING.md) before you start
on a change.

## Tools

| | All systems | Plus |
|---|---|---|
| Rust | [rustup](https://rustup.rs). `engine/rust-toolchain.toml` pins the version. | |
| Python | 3.10 or newer on `PATH`, for `scripts/pack.py` and the developer scripts. The launcher's setup does not use it. | |
| ffmpeg | With the Vorbis encoder, on `PATH` (or `OPENBF_FFMPEG`). Release downloads carry their own; `scripts/build_ffmpeg.py` builds the same one (its header has the commands). | |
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
cd engine && ./ci.sh                                  # fmt, clippy -D warnings, build, tests, doctests
python3 -m unittest discover -s scripts/tests         # script tests, from the repository root
scripts/gpu_tests.sh                                  # GPU tests, one at a time
python3 -I -m unittest discover -s scripts/tests -p 'test_release_*.py'   # release scripts
```

Many tests need baked assets and skip without them. Some script tests (the gate
tests among them) also read maintainer-only files and fail in a public checkout.
Report which checks ran.
`scripts/README.md` lists every script.

## The pack.py route

`scripts/pack.py` is the older build route. It reads your own copies from an
`iso/` folder at the repository root and writes `dist/openbf`. It needs bash
(Git Bash on Windows). Use it for:

- `python3 scripts/pack.py --bake-only`: keep the checkout's own
  `engine/assets_baked` and `engine/missions` current for tests and sweeps;
- [visual packs](visual-packs.md) in a `dist/openbf` build (the launcher applies them from its **Textures** page);
- the app icon ([branding.md](branding.md)).

`python3 scripts/pack.py --help` lists its options.

## Releases

Releases are built by GitHub Actions (`.github/workflows/release.yml`) when the
maintainer pushes a `vX.Y.Z` tag. Each needs curated notes in
`docs/release-notes/`. [release-signing.md](release-signing.md) has the
signing and update contract.
