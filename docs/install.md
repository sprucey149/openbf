# Install and update OpenBF

This page covers the OpenBF launcher: what you need, how to install it, how
to set up the game, and how to update. The [README](../README.md) has the
short version.

## What you need

| | |
|---|---|
| Windows | 64-bit Windows, a GPU with DirectX 12 or Vulkan |
| Linux | x64 with glibc 2.35 or newer (Ubuntu 22.04 or later, or similar), a GPU with Vulkan |
| macOS | A Mac with Apple Silicon (M1 or later) |
| The game | Your own copy of Star Wars: Battlefront II (2005). Star Wars: Battlefront (2004) is optional. |
| Input | A game controller, or a keyboard and mouse |
| Disk | The built game is about 4 GB with Battlefront II alone, more with Battlefront I. Setup needs extra room while it works. |

You do not need Python, Rust, Git or ffmpeg. The launcher carries what it
needs, including a small ffmpeg that setup uses to convert the game's sounds
(see [ffmpeg](#ffmpeg)).

### Which copies work

- **PC copies** of the classic 2004 and 2005 releases, from Steam, GOG, EA or
  a retail install. The launcher finds these on its own.
- **The 64-bit Classic Collection is not supported.** The launcher refuses it
  and says so.
- **Other copies** can be added by hand on the **Game files** page. Press
  **Add folder** for a folder that holds them, or **Add disc image** for a
  single file. The launcher looks inside and lists what it found.
  Compressed files (zip, 7z, rar, gzip, CSO, ZSO, CHD) are refused: unpack
  them first.
- **More than one copy of a game** is fine. One supplies the game; the others
  lend larger textures where the artwork matches. Every copy plays the same
  game.

Without Battlefront I, the game builds with Battlefront II only.

### ffmpeg

Every download includes ffmpeg in its `bin` folder (inside `OpenBF.app` on
macOS). It is an unmodified LGPL build of FFmpeg with only what setup needs.
Its licence and a link to its source are in `licenses/FFMPEG_LICENSE.LGPL`,
`licenses/FFMPEG_NOTICE.txt` and `THIRD_PARTY_LICENSES.txt` (inside `OpenBF.app`
on macOS). You do not need to
install ffmpeg yourself. To use a different one, set `OPENBF_FFMPEG` to its
full path before you start the launcher.

## Install

Download your archive from the
[latest release](https://github.com/sprucey149/openbf/releases/latest).
To check the download first, see [Verify a download](release-signing.md#verify-a-download).

### Windows

1. Unzip `openbf-windows-x64.zip` into a folder you own, such as
   `C:\Games` or your Documents. Avoid `C:\Program Files`: the launcher
   writes beside itself.
2. Open the `OpenBF` folder and run `OpenBF.exe`.
3. If Windows says it protected your PC, choose **More info**, then
   **Run anyway**.
4. For LAN games: the first time you host or join, Windows Firewall asks
   about the game, `openbf.exe`. Allow it on **Private** networks (add
   **Public** only if your VPN counts as a public network).

### Linux

1. Unpack the archive into a folder you own:
   `mkdir -p ~/Games && tar -xzf openbf-linux-x64.tar.gz -C ~/Games`
2. Run `~/Games/OpenBF/OpenBF`.

### macOS

1. Unpack `openbf-macos-arm64.tar.gz` (double-click it in Finder).
2. Drag `OpenBF.app` into **Applications** (or any folder you can write to).
   The launcher will not build or update while it runs from Downloads or a
   read-only place, and says so.
3. The app is not notarized, so macOS blocks it the first time.
   - macOS 15 (Sequoia) and later: open it once and close the warning. Then
     open **System Settings > Privacy & Security**, scroll down and press
     **Open Anyway**.
   - Older macOS: Control-click `OpenBF.app` and choose **Open**.
4. Allow incoming network connections if you want LAN games.

Your data goes in an `openbf_data` folder beside `OpenBF.app`
(`/Applications/openbf_data` when the app is in Applications).
The macOS and Windows builds have no VR in this release.

## Set up the game

1. Start OpenBF. On first start it looks for PC installs of both games and
   adds them to **Game files**.
2. Open **Game files**. Each path in the list shows what the launcher found
   in it and which copy the build uses. Give a path any name you like.
   - Press **Find PC installs** to look again.
   - Or add a folder or file by hand (see [Which copies work](#which-copies-work)).
3. On **Play**, press **Build game**. Setup runs six steps, from checking its
   tools to packing the game, and shows each one. Leave it running.
   **Cancel build** stops it.
4. When it says "Setup complete", press **Play**.

Nothing from your copy is uploaded. Setup only reads your copy and writes the
built game into `openbf_data`. Never share the built game: it holds the
games' own content.

### DLC heroes (optional)

Kit Fisto and Asajj Ventress were Xbox downloadable content for Battlefront II.
The practical way to get them is the community pack
[Xbox DLC and Title Update Content for PC](https://www.moddb.com/mods/xbox-dlc-content-for-pc/downloads/xbox-dlc-and-title-update-content-for-pc)
on ModDB. Download it and unpack it. Only its two heroes are used, none of its
maps or other content.

1. On **Game files**, add the pack's `DLC_XBOX` folder. It is listed as the
   Xbox DLC heroes.
2. On **Play**, press **Build game** (**Rebuild** if the game is already
   built).
3. In the game, **DLC Heroes** in Instant Action's Hero Options is on by
   default once they are installed.

These are the community's adapted versions of the heroes rather than the Xbox
originals, and they have no voice lines of their own. Thanks to the pack's
authors: its heroes are by Gogie and Ryan Hank, assembled by iamashaymin, with
Xbox map conversions by SleepKiller.

### Texture packs (optional)

Texture packs replace some of the game's textures with ones you supply. OpenBF
ships none. After the game is built, put each pack folder in
`openbf_data/visual_packs/`, open **Textures** in the launcher (press
**Rescan** if you just added one), switch packs on or off and press **Apply
packs**. Nothing is built again, and switching every pack off gives back the
original look. See [visual-packs.md](visual-packs.md).

## Update

The launcher checks GitHub for a new release each time it starts.

1. When a new version is out, the **Play** page shows "openbf vX.Y.Z is
   available". **What's new** lists the changes. To look again by hand, use
   **Check for updates** in **Options**.
2. Press **Install**. It downloads only the files that changed, compressed,
   and keeps the rest from the version you have. When most files changed,
   it downloads the whole release instead, as that is then smaller. The
   update from v0.2.0 always downloads the whole release (about 37 MB on
   Linux). The game data you built is not touched in this step.
3. When it says "Restart to finish", close the launcher and start it again.
   It shows what is new.
4. Press **Play**.
   - When an update changes only the game program, Play brings your built
     game up to date by itself, with no rebuild.
   - An update that changes the game's data shows **Update needs a rebuild**
     with a **Rebuild game** button. Play waits until you rebuild. Rebuilding
     reads your game files again and keeps your profiles, saves, mods and
     texture packs. It bakes again only the parts of the game data that the
     update changed and reuses the rest. A game built by v0.2.0 or older has
     no record of its parts, so its first update to a newer version rebuilds
     all of it once.

Every update is signed and checked before it is installed. If a new version
fails to start, the launcher goes back to the previous one on its own and
does not offer the failed version again.

Your settings, saves and mods are kept. Updates go into a `versions` folder
next to the launcher; leave it there.

## Where your files are

`<install>` is the `OpenBF` folder you unpacked. On macOS it is the folder that
holds `OpenBF.app`.

Everything you make or change is in one data folder, `<install>/openbf_data/`.

| What | Where |
|---|---|
| Launcher settings, profiles, saves, [local stats](privacy.md) | `<install>/openbf_data/` |
| Logs (**Options > Open logs folder**) | `<install>/openbf_data/logs/` |
| F9 snapshots | `<install>/openbf_data/playtest/` |
| Mods | `<install>/openbf_data/mods/` (**Mods > Open Mods Folder**) |
| Texture packs | `<install>/openbf_data/visual_packs/` (**Textures > Open folder**) |
| The built game | `<install>/openbf_data/game/` |
| Installed versions | `<install>/versions/` and `<install>/current.json` |

`OPENBF_DATA_DIR` moves the data folder somewhere else; the game follows it.

Earlier test builds kept profiles, saves and logs one level deeper, in
`openbf_data/game/openbf_data/`. The launcher and the game move them up into
`openbf_data/` by themselves. If a file existed in both places with different
contents, the older one is kept beside the newer with `from-game-folder` in
its name, and `openbf_data/logs/migration.log` lists it.

## Move or uninstall

Windows and Linux:

- **Move:** close OpenBF and move the whole `OpenBF` folder.
- **Uninstall:** close OpenBF and delete the `OpenBF` folder.

macOS: the app shares its folder (such as Applications) with its data. Move or
delete these four items together, and nothing else in that folder:
`OpenBF.app`, `openbf_data`, `versions` and `current.json`.

Before you uninstall, copy the `openbf_data` folder if you want to keep your
profiles, saves, mods and texture packs. Its `game` and `mod_cache` folders can
be rebuilt and need not be kept.

## Troubleshooting

| Problem | What to do |
|---|---|
| "ffmpeg not found" or "did not respond" | The `bin` folder from the download is missing or blocked. Unpack the download again into the same folder, or see [ffmpeg](#ffmpeg). |
| "Update needs a rebuild" | Press **Rebuild game**. See [Update](#update). |
| "Battlefront II is required to build" | Add a folder or file that holds Battlefront II on **Game files**. |
| "64-bit Classic Collection is not supported" | Use the classic 2005 PC release. |
| A chosen file is refused as compressed | Unpack it first, then choose the unpacked file. |
| macOS: "Move OpenBF.app to Applications" | Move it with Finder, then open it again. |
| VR fails to start | Press **Play in Desktop Mode**, or turn off OpenBF VR in **Mods**. See [vr.md](vr.md). |
| A texture pack shows a problem | Switch it off on the **Textures** page, or see [visual-packs.md](visual-packs.md). |
| The game crashes or hangs | Open an [issue](https://github.com/sprucey149/openbf/issues) with the newest log from `openbf_data/logs/` (**Options > Open logs folder** on Windows, Linux, and macOS). |

To report a gameplay bug, press **F9** in the game right after it happens.
That saves `openbf_data/playtest/last.json`. Attach it to the issue.
