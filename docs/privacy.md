# Local gameplay records

Until the first stable (V1) release, every OpenBF build records how rounds go,
to help balance and fix the game. **These files stay on your machine. OpenBF
uploads nothing.** If you want to help, attach them to an
[issue](https://github.com/sprucey149/openbf/issues).

The only network use is the launcher's update check on GitHub and LAN games
you join or host.

## What is recorded

They all live in the data folder, `openbf_data/` in your OpenBF folder
(see [install.md](install.md#where-your-files-are)).

| Record | Folder | What it holds | Kept for | Turn off |
|---|---|---|---|---|
| Session stats | `session_stats/` | One file per round you play (single player, splitscreen or LAN): map, mode, result, a score timeline, and per soldier (you and every bot) classes, weapons, vehicles, kills, deaths and what caused them, damage, accuracy, hero turns, medals and awards | 7 days, then deleted | `OPENBF_SESSION_STATS=0` |
| Black box | `playtest/` | The last moments of a battle: every unit's state. Written when you press F9, quit, or the game crashes or gets stuck. It also lists your `OPENBF_*` settings and the build version; check them before you attach it publicly. | The last 6 snapshots (`last.json`, `prev1.json` to `prev5.json`) | `OPENBF_BLACKBOX=0` |
| Match log | `playtest/matches/` | One file per battle with your own play: spawns, shots and aim | 7 days, then deleted | `OPENBF_MATCHLOG=0` |
| Logs | `logs/` | What the game prints while it runs, which can include folder paths. Linux and macOS only. | The newest 5 | `OPENBF_LOG=0` |

`OPENBF_DEV=0` turns off the session stats, black box and match log at once.
It also hides the squad markers in the battle (`OPENBF_SQUAD_MARKER=1` keeps them).

Session stats name the players in the round, including the profile names of
other players in a LAN game. Delete the folders at any time; the game makes
them again when needed.

## Turning them off

Set the variable before you start the launcher. The game inherits it.

| System | Example |
|---|---|
| Windows (PowerShell) | `$env:OPENBF_SESSION_STATS = "0"; .\OpenBF.exe` |
| Linux | `OPENBF_SESSION_STATS=0 ./OpenBF` |
| macOS | `OPENBF_SESSION_STATS=0 /Applications/OpenBF.app/Contents/MacOS/OpenBF` |

Set more than one the same way, for example `OPENBF_SESSION_STATS=0
OPENBF_MATCHLOG=0 ./OpenBF` on Linux.

At the V1 release the session stats, black box and match log stop by default.
