# openbf - PLAN

One game from two. openbf brings Battlefront and Battlefront II together in a Rust game for Windows, Linux and macOS.
It uses one gameplay rulebook, BF2's shell and HUD, BF1's loading screens, and modern wgpu rendering over the original
maps. Players build it from their own supported copies. All original game data comes from those local inputs.

**Current scope: Instant Action and Galactic Conquest**, including flying vehicles, space battles and space maps, with
splitscreen and LAN play. Players get the game through the launcher (GitHub Releases), which sets it up from their own
copy and updates itself. No new features beyond agreed tasks.

## Architecture (locked)
1. **Rust runtime + wgpu renderer**; cross-platform via Vulkan/Metal/DX12.
2. **Offline asset bake** from the player's supported copies. LVL parsing happens exclusively during baking.
3. **Data-driven missions, no Lua VM at runtime.** The game binary never embeds a Lua VM or parses Lua bytecode.
   Both campaign and content-mod mission scripts are translated offline during asset bake / mod conversion into
   openbf's closed, deterministic action-tree IR and executed against explicit Rust engine bindings.
4. **Original-game evidence.** Check behaviour against the original games and their executables, and implement it in original Rust code.
5. **Same content, classic-plus look.** Same models, maps, silhouettes and palette; modern lighting on by default, a strict
   render mode as a runtime toggle that never changes gameplay.
6. **Modes are composable rulesets over rosters.** Mode x map x era is data, not code.
7. **Session cheat registry**: BF2-style pause-menu codes that reset on restart.

## Decisions

The maintainer's feature set holds the current gameplay and presentation decisions,
including deliberate differences from the originals. Ask on an issue when a decision matters.
References such as `PLAN §Heroes` and `PLAN §Modes & rules` point to those sections.
Changing a gameplay decision is the maintainer's call.

## Milestones (2026-09-25)
GitHub issues track current milestone scope. Done: P0 audits, P1 bake, P2 viewer, P3 soldier, P4 combat, P5 vertical slice, P6 shell, P6.5
infantry AI A-D, P9's N-pad `Sim::step` and libm-backed `core::fmath`.

- **M0 Health** (always): CI green, tests that test what they say, files at most 1,500 lines (`scripts/size_report.sh`), disk
  hygiene.
- **M-ALPHA, the public alpha** (2026-09-29): a full conquest round with drivable vehicles on six showcase maps (BF1 NAB1,
  TAT1, YAV2; BF2 UTA1, MYG1, HOT1) that reads as a real game in a 5-minute video. The alpha issue scope records these targets.
- **M1 Looks right.** Every map retains the look of its original game under the modern-port presentation rules.
  Every high-confidence comparison finding needs a fix or a recorded explanation.
- **M2 Vehicles:** every vehicle class each map ships spawns, and is drivable or flyable by player and AI with its weapons,
  turrets and enter/exit.
- **M3 Plays right.** Acceptance requires full Conquest rounds on all 34 ground maps to end by tickets with no units stuck,
  a `finished 34/34` sweep footer, and original-game spot checks.

Shipped beyond M3:
- **M5 (part)** Galactic Conquest, and splitscreen for up to 4 players (card SSCR: one sim, N cameras).
- **M6 PACK** (card PACK): the launcher builds one self-contained game from the player's own copy. GitHub Actions builds,
  signs and publishes the launcher ([release-signing](docs/release-signing.md)).
- **M7 Multiplayer:** LAN and VPN play, cap 16, bots fill the rest ([docs/lan.md](docs/lan.md)).

Later, and not current scope:
- **M4** Heroes, Space Assault's remaining rules, awards, class meta-unlock (what Instant Action needs of these is in scope).
- **M5 (rest)** Campaign and polish.
- Post-1.0: new modes, space and CTF reworks, campaign extension, Galactic Conquest tuning.

## After v0.3.0 (2026-12-17)

## How the project runs
- **Scope and decisions.** The source is public and contributions are welcome. Each player sets up the game from their
  own copy with the launcher; game assets, goldens and packed binaries are not public deliverables. The maintainer owns legal
  questions, feel checks and changes to the feature set. Implementation and acceptance are separate: an implemented feature
  can still owe original-game comparisons.
- **Authority.** Follow `AGENTS.md`, the session's instructions and any active stop controls.
- **Work and evidence.** [GitHub issues](https://github.com/sprucey149/openbf/issues)
  hold the public work list and contributor assignments. Each issue holds its scope and
  acceptance.
- **Parallel work.** Agree scope and ownership first; honor other contributors' claims; verify combined behaviour before
  integration.
- **Gates** (`cargo xtask gates`, with a maintainer-only gate list): CI, GPU tests and goldens, sim hashes, the round sweep,
  the arenas, byte-identical bakes. Goldens that move are declared, quantified and viewed before they are committed.
- **RE discipline** (`cargo xtask re check`): [V]/[D]/[H] tags, results marked `[O] UNAUDITED` until an auditor re-derives
  them, and PROVISIONAL on every unproven constant.


## Determinism & capture/replay spine
The sim is **fixed-step** (rate from audit A5), **seeded RNG**, **no wall-clock in sim
logic** (two diagnostic timers, `ai_wall_ms` in `core/src/sim/step.rs` and `TableStats.secs` in
`core/src/ai/tactic.rs`, are never hashed or read by the sim; `core::fmath`'s `no_wall_clock_in_core`
referee allows only those). The `game` binary must support from the start:
- `--map <baked-dir> --headless` (render offscreen)
- `--replay <inputlog>` (deterministic input playback)
- `--map <baked-dir> --headless --capture-frame <out.png>` (render one frame to PNG)
- `--sim-hash <ticks>` (run N ticks, print a hash of sim state)
This single architecture is what makes autonomous testing possible (golden frames,
replay diffs, state hashing) AND is the foundation for lockstep/rollback netcode. Treat
it as non-negotiable.

## Guardrails (legal and safety, never violate)
- The engine is original code. This is interoperability work with the player's own copies.
- **Never commit or upload** copyrighted assets (models, textures, audio, movies), extracted executables, code listings of the original games or baked
  assets. All are gitignored. Do not distribute a playable build containing LucasArts/Pandemic IP.
- Keep the player's own game files and their extracts (`iso/`, `extracted/`) read-only.
- Public publication follows `AGENTS.md`. The repo may ship a table of gameplay numbers and names, and nothing more of the games.

## Reference documents
Where each subsystem lives: [docs/agents/navigation.md](docs/agents/navigation.md).
