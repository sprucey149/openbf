# OpenBF

OpenBF is an open-source remake that combines Star Wars: Battlefront (2004)
and Star Wars: Battlefront II (2005) into one game for Windows, Linux and
macOS. It is new code, written in Rust with help from AI agents and community
contributors. You build it from your own copies of the games, on your own
machine. No game files are included.

**Unofficial fan project.** Not affiliated with or endorsed by Lucasfilm,
Disney, Electronic Arts, LucasArts or Pandemic Studios.

## Get it

1. Download the launcher for your system from
   [Releases](https://github.com/sprucey149/openbf/releases/latest).
2. Unpack it into a folder you own and run **OpenBF**. On macOS, move
   `OpenBF.app` to Applications first.
3. Open **Game files** and add the folders or files that hold your copies of
   the games. The launcher shows what it found in each.
4. On **Play**, press **Build game**, wait for "Setup complete", then press
   **Play**.

The launcher checks for updates when it starts and shows a banner on the
**Play** page when one is ready. Step-by-step help for each system, including the macOS
security prompt, is in [docs/install.md](docs/install.md).

## Supported copies

- **Battlefront II is required.** Battlefront I is optional and adds its maps.
- **PC copies** of the classic 2004 and 2005 releases from Steam, GOG, EA or
  a retail install. The launcher finds these by itself.
- **Other copies** can be added by hand on the **Game files** page
  ([which copies work](docs/install.md#which-copies-work)).
- **Not supported:** the 64-bit Classic Collection.

## What works

- **Instant Action** on every ground map of the games you built from.
- **Galactic Conquest.**
- **Splitscreen** for 2 to 4 players.
- **LAN play** for up to 16 players, also over a VPN. Bots fill the rest.

See [docs/playing.md](docs/playing.md) for controls, mods and texture packs,
and [docs/lan.md](docs/lan.md) for LAN games.

## Graphics settings

The game has four graphics settings: Low, Medium, High and Ultra.

- **Medium** is mostly the original game's look.
- **Low** is lighter, for old or slow computers.
- **High** and **Ultra** are not finished. They add modern lighting and
  effects, and they have known visible bugs, such as lights and glows that
  look wrong on some maps. Later versions will fix these.

**These settings will change.** High and Ultra will be reworked in later
versions of the game, so they will not look the way they do today.

## Known limits

- This is a work in progress. Open problems are listed in the
  [issues](https://github.com/sprucey149/openbf/issues).
- LAN play between a Mac and a Windows or Linux PC does not work yet. It is
  untested whether the cause is the processor (Apple Silicon vs x86-64) or
  the operating system. See
  [#217](https://github.com/sprucey149/openbf/issues/217).
- macOS needs Apple Silicon (M1 or later). The app is not notarized, so macOS
  blocks it the first time ([how to open it](docs/install.md#macos)).

## Links

- [Install, update and troubleshooting](docs/install.md)
- [Playing, controls and bug reports](docs/playing.md)
- [LAN and VPN games](docs/lan.md)
- [Privacy](docs/privacy.md): gameplay records stay on your machine; nothing
  is uploaded.
- [Issues](https://github.com/sprucey149/openbf/issues): to report a bug,
  press **F9** in the game right after it happens and attach the snapshot
  ([how](docs/playing.md#report-a-bug)).
- [Contributing](CONTRIBUTING.md) and the project [plan](PLAN.md)
- [Building from source](docs/building.md)

## Legal

OpenBF is MIT licensed ([LICENSE](LICENSE)). It contains no code or assets
from the original games. Star Wars and Battlefront are trademarks of their
owners. OpenBF is not affiliated with or endorsed by Lucasfilm, Disney,
Electronic Arts, LucasArts or Pandemic Studios.
