# scripts/tools

Small standalone helpers. The commands below run from the repository root. Nothing here
ships game data.

| tool | what it does | usage |
|---|---|---|
| `mix.py` | renders the event sounds of a playtest black-box snapshot (or a SOUND_LOG csv) to a WAV and reports overloads; needs numpy, and ffmpeg for Ogg takes | `python3 scripts/tools/mix.py <snapshot.json> engine/assets_baked --wav out.wav` |
| `charge_survey.py` | every weapon / ordnance class with charge keys or `NextCharge` stages, from the baked classes | `python3 -I scripts/tools/charge_survey.py table` |
| `pure_move_check.py` | checks that every meaningful old line survives a split, reporting visibility changes and new-only lines | `python3 scripts/tools/pure_move_check.py <parent-sha>:<old.rs> <new files...>` |
| `win_run.sh` / `xkey.py` | the windowed game on a private Xvfb display with a scratch profile and no sound device, driven by a key script | header of `win_run.sh` |

`scripts/README.md` lists everything else.

For a split, run `pure_move_check.py` from the candidate checkout's root, naming the exact parent revision and
every resulting file, including the facade. File arguments resolve from the current directory, and revision
arguments use that directory's Git repository. Run it after formatting: whitespace is trimmed per line, but
rewrapping a statement across lines changes the comparison.

Exit 0 proves old-line containment under the helper's documented exclusions. Added executable lines can still
produce exit 0: inspect every new-only line, visibility change and the complete diff, and run the unchanged
behavior gates. Follow `engine/artifacts/briefs/SPLIT_RECIPE.md` for the full split proof and acceptance.
