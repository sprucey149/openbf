# scripts/tools

Small standalone helpers. The cargo xtask commands run from engine/, so file paths are relative to engine/. Nothing here
ships game data.

| tool | what it does | usage |
|---|---|---|
| `cargo xtask re mix` | renders the event sounds of a playtest black-box snapshot (or a SOUND_LOG csv) to a WAV and reports overloads; needs ffmpeg for Ogg takes | `cargo xtask re mix <snapshot.json> assets_baked --wav out.wav` |
| `cargo xtask re pure-move-check` | checks that every meaningful old line survives a split, reporting visibility changes and new-only lines | `cargo xtask re pure-move-check <parent-sha>:engine/<old.rs> <new files...>` |
| `win_run.sh` / `cargo xtask re xkey` | the windowed game on a private Xvfb display with a scratch profile and no sound device, driven by a key script | header of `win_run.sh` |

`scripts/README.md` lists everything else.

For a split, run `cargo xtask re pure-move-check` from the candidate checkout's engine/ folder, naming the exact parent revision and
every resulting file, including the facade. File arguments resolve from the current directory, and revision
arguments use that directory's Git repository. Run it after formatting: whitespace is trimmed per line, but
rewrapping a statement across lines changes the comparison.

Exit 0 proves old-line containment under the helper's documented exclusions. Added executable lines can still
produce exit 0: inspect every new-only line, visibility change and the complete diff, and run the unchanged
behavior gates. Follow `engine/artifacts/briefs/SPLIT_RECIPE.md` for the full split proof and acceptance.
