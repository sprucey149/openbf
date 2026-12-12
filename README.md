# OpenBF

OpenBF is an open-source Rust remake of Star Wars: Battlefront (2004) and
Star Wars: Battlefront II (2005), combined into one game for Windows, Linux
and macOS.

You supply your own copy of the games. The OpenBF launcher builds the game
from it on your own machine. This repository holds no game assets.

**Unofficial fan project.** Not affiliated with or endorsed by Lucasfilm,
Disney, Electronic Arts, LucasArts or Pandemic Studios.

**Status:** playable work in progress. All 34 ground maps, Instant Action,
Galactic Conquest, splitscreen for up to 4 players, and LAN play for up to 16.
Some artwork still has gaps ([#98](https://github.com/sprucey149/openbf/issues/98),
[#99](https://github.com/sprucey149/openbf/issues/99)).

## Get started

1. Download the archive for your system from the
   [latest release](https://github.com/sprucey149/openbf/releases/latest).

   | System | File |
   |---|---|
   | Windows, 64-bit | `openbf-windows-x64.zip` |
   | Linux x64 (glibc 2.35 or newer) | `openbf-linux-x64.tar.gz` |
   | macOS, Apple Silicon | `openbf-macos-arm64.tar.gz` |

2. Unpack it into a folder you own and run **OpenBF**. On macOS, move
   `OpenBF.app` to Applications first. The app is not notarized: if macOS
   blocks it, open **System Settings > Privacy & Security** and press
   **Open Anyway** ([details](docs/install.md#macos)).
3. Open **Setup**. The launcher finds Steam, GOG, EA and retail PC installs
   by itself; press **Auto-detect** to look again, or choose a copy by hand.
   Battlefront II is required. Battlefront I is optional and adds its maps.
4. Press **Build game**, wait for "Setup complete", then press **Play**.

You do not need Python, Rust, Git or ffmpeg: the launcher carries what it
needs. [docs/install.md](docs/install.md) has the details for each system. To build from source instead, see
[docs/building.md](docs/building.md).

## Updates

The launcher checks for a new release when it starts.

1. In **Options > Updates**, press **Install vX.Y.Z**.
2. Restart OpenBF and press **Play**. Play brings your built game up to date by
   itself. If an update changes the game's data, the launcher says
   **Update needs a rebuild**: press **Rebuild game** first. Profiles, saves,
   mods and texture packs are kept.

Updates are signed and checked. If a new version fails to start, the launcher
goes back to the previous one by itself.

## Help

- **Something went wrong in a battle?** Press **F9** right after it happens,
  then open an [issue](https://github.com/sprucey149/openbf/issues) and attach
  the snapshot. It is saved as `openbf_data/playtest/last.json` in your
  OpenBF folder
  ([more](docs/playing.md#report-a-bug)).
- **Setup failed?** The Setup page shows the error. See
  [troubleshooting](docs/install.md#troubleshooting).
- **Privacy:** until V1, the game keeps gameplay records on your machine for
  bug reports and balance. Nothing is uploaded. See [docs/privacy.md](docs/privacy.md).

## Documentation

| For | Read |
|---|---|
| Installing, updating, where files are | [docs/install.md](docs/install.md) |
| Modes, controls, splitscreen, mods, texture packs, bug reports | [docs/playing.md](docs/playing.md) |
| LAN and VPN games | [docs/lan.md](docs/lan.md) |
| Local gameplay records | [docs/privacy.md](docs/privacy.md) |
| Mods and OpenBF VR | [docs/playing.md](docs/playing.md#mods-and-vr) |
| Optional texture packs | [docs/visual-packs.md](docs/visual-packs.md) |
| Checking a download | [docs/release-signing.md](docs/release-signing.md#verify-a-download) |
| Building from source | [docs/building.md](docs/building.md) |
| Contributing | [CONTRIBUTING.md](CONTRIBUTING.md) |

## How it is made

The engine is new code, written in Rust with help from AI agents and community
contributors. No code or assets from the original games are included.
Gameplay is checked against the original game, and deliberate differences are
written down. The project's plan is in [PLAN.md](PLAN.md).

## Join in

Bug reports, ideas, playtesting and code are all welcome. Start with the
[open issues](https://github.com/sprucey149/openbf/issues). Before you write
code, comment on an unassigned issue and wait for it to be assigned to you.
[CONTRIBUTING.md](CONTRIBUTING.md) explains the workflow.

OpenBF is MIT licensed. You are free to fork it. If you do, we would love to
see your improvements come back here.
