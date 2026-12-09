# Galactic Conquest plan

Status: BUILT, December 8, 2026. P1 landed 2026-11-29; P1b-P8 landed in one commit (5302573fe,
2026-12-03) and were reviewed and fixed on claude/gc-fixes. Decisions in section 11 not marked
approved were built as drafted and still await the maintainer. Known gaps, in order:
- LAN GC (P7) is built on the single-player galaxy screens (claude/lan-gc, December 8, 2026) and
  tested in-process (host and guest sessions over a lossy, coalescing link; `--net-soak --gc`).
  It stays behind OPENBF_LAN_GC=1 (needed on every machine) until a two-machine playtest.
  Not yet: a turn timer, and a guest without the opt-in plays a host's GC battles as plain
  rounds.
- Focus is per seat with one rule (4.9, 4.13; claude/gc-split, claude/gc-focus-menu): `gc_focus`
  answers for single player, splitscreen, LAN host and guest. The host drives setup, each seat
  picks its own side, the active side's commander drives the galaxy and each side's commander
  its card, and a quit loses for the quitter's side. On a LAN machine a local commander acts;
  while a remote one does, nobody here acts and the machine's first seat browses. Splitscreen
  and LAN machines with several players share one per-seat press path (`step_gc_seats`); the
  mouse acts for the keyboard's seat and drives the live screens only when that seat may. Any
  other seat's Start (keyboard Esc) opens its own view-only GC menu: status line, the GC menu's
  rows with only Resume (and Leave Game on a LAN guest) enabled; a turn passing to that seat
  closes it. Still open: on a one-player LAN machine (and a multi-player one's first seat)
  Start while watching opens the ordinary GC menu, as before.
- Pad lane navigation (galaxy/nav.rs) is built and tested but not wired in; the overview steps
  through bodies in list order.
- The defense grid card is not sold (UNBUILT_BONUSES): its turrets need the posts' baked turret
  paths (2.5/4.7). The space-battle sky (4.6) is not wired.
- The strategic AI is hand-tuned in ai.rs, not driven by the galaxy's AiTuning (2.7/4.8).
- Saves are zstd RON, not the D16 encoder. Advanced blasters misses saber melee, tow, tracers
  and splash. BF1 scout, ARC and hero-named classes fall back to "soldier" in gc_battle.rs.
- Mod frontier outer ring radius (OUTER_RING_RADIUS = 24) puts outer bodies near the centre.
- Outside splitscreen pad Y never opens the shop (menu_edges strips North); keyboard P is
  unmapped.

Tags: [V] read in code, data or bytecode; [D] derived from what was read; [H] hypothesis, to check
at build time. openbf's own rules are canonical; the original games are evidence. Where this plan
quotes an original value it is evidence for a default, never a constraint.

Sources used (all read for this plan; facts are copied in section 2 so the plan stands alone):
- The BF2 shell's Galactic Conquest scripts (`ifs_freeform_*`, 32 files) and the mission scripts
  `setup_teams` and `spa3c_ass`, read from the player's own copy; script positions are cited as
  `<function> pc <n>`.
- The BF1 shell's metagame scripts (`metagame_*`, `ifs_meta_*`, Lua 4.0).
- Engine behaviour of both games, checked against the original game (PC) where noted.
- The baked galaxy `engine/assets_baked/bf2_gal1/manifest.ron`.
- The R1 community survey (FEATURE_SET research task R1): public mod pages and a community
  MIT-licensed multiplayer Galactic Conquest addon for the PC game (ideas only, no code).
- openbf code at the base revision (file:line cited inline).


## 1. Goal and scope

Goal: one Galactic Conquest (GC) for openbf, played with BF2's rules (galaxy map, fleets on
lanes, credits, unit unlocks, bonus cards, space then ground battles), in which **every BF1 and
every BF2 map is a conquerable location**. This follows FEATURE_SET.md ("Galactic Conquest:
KEEP, BF2 galaxy-map + credits version") and the maintainer's decisions of 2026-11-29:

1. BF2-style rules: galaxy map, fleets, credits, bonuses.
2. One GC covers all maps. Every BF1 and BF2 map is fed into the same galaxy, with BF2-style
   menus, setup screens and galactic overview.
3. The galaxy gains the planets BF2's galaxy lacks (Bespin, Rhen Var) and hosts the BF2 maps the
   original GC never used (Death Star, Tantive IV, Jabba's Palace). No map is dropped, in either
   era: all 40 catalog maps (16 BF1 + 24 BF2) are in every GC, as 33 ground sites, 1 orbital site
   (Tantive IV) and 6 space sites (each BF2 space map bound to the body it depicts). A world with
   several maps shows each map as its own site, with its own owner, battle and links.
4. Data-driven: bodies, sites, lanes, eras, sides, economy and bonuses (including their effect
   sizes) come from a galaxy definition the bake writes from the player's copy plus openbf's
   additions. Mods add sites or planets by data, with no code change. Removing a mod never
   corrupts a saved GC: its sites go dormant, and a GC whose era or sides came from that mod
   waits, read-only, until the mod is back (4.10).

BF1's own GC rules are not built as a separate mode (section 2.9 keeps them as evidence only).

In scope: single player against the AI, splitscreen (co-op and versus), LAN with a host, autosave
after every turn and battle, mod maps and mod planets, a later importer for PC mod GC tables.

Out of scope for the first release: online play beyond LAN, running any GC Lua at runtime,
importing original GC save files, replaced GC screens or AI from PC mods, bonus ids outside the
stock nine, auto-resolve (proposed as a later option, section 11).

## 2. How the originals work

### 2.1 Where the BF2 rules live [V]

- BF2's GC is shell Lua: the `ifs_freeform_*` scripts in SHELL.LVL. The engine adds only five
  things: a zlib snapshot of Lua values, a `metagame` game-rules flag, a side per controller, a
  last-battle-winner slot and a per-team bonus manager that battle code checks.
- Chain: `ifs_freeform_start_<scenario>` -> `ifs_freeform_init_cw|gcw` -> `ifs_freeform_init_common`.
  The init `Setup` functions fill plain tables: `planetDestination` (lanes), `planetValue`,
  `spaceValue`, `planetMission`, `spaceMission`, `teamCode`, `fleetClass`, `planetBase`,
  `planetStart`.
- The rules logic is small (about 1.5k of the PC's 10.4k source lines); the rest is UI built on
  BF2's IF* screen framework.

### 2.2 Galaxy data [V] lift `init_cw` pc 158, `init_gcw` pc 179-365

- CW: 13 planets `cor dag fel geo kam kas mus myg nab pol tat uta yav`; star nodes
  `star02 04 05 06 07 12 13 15 17 20`. `Setup` deletes `end hot end_system hot_system kam_star
  geo_star tantive`.
- GCW: 13 planets `cor dag end fel hot kas mus myg nab pol tat uta yav`; nodes
  `star02 03 04 05 06 07 10 12 13 15 17 18 20` and `kam_star` (Kamino is space-only in GCW).
  `Setup` deletes `geo kam kam_system geo_system end_star hot_star tantive`.
- Lanes (`planetDestination`): CW has 34 undirected pairs, GCW 38 [D from the tables]. CW-only:
  cor-myg, geo-star07, geo-tat, pol-star02, star02-star20, star15-star17. GCW-only: cor-star18,
  end-star18, end-star20, hot-star02, hot-star03, myg-star18, pol-star03, star07-star10,
  star10-star12, star10-tat.
- On the PS2, CW `star17` lists `star15` but `star15` does not list `star17` back; movement
  uses the start node's list, so that lane is one-way. The PC text has no `star15` there.
- Planet values `{victory, defeat, turn}`: bases 100/35/10 (CW kam, geo; GCW hot, end);
  CW cor mus nab uta and GCW cor dag mus yav 60/20/3; the rest 50/20/3. Space battles 30/10.
- Bases: CW Republic `kam` ("Cloning Facility"), CIS `geo` ("Droid Foundry"); GCW Rebels `hot`
  ("Echo Base"), Empire `end` ("Shield Bunker").
- `planetStart`: CW REP {cor, kam, nab}, CIS {geo, uta, mus}; GCW ALL {hot, yav, dag},
  IMP {end, cor, mus}.
- Missions: one mode per planet, `con`: `cor1 dag1 fel1 geo1 kam1 kas2 mus1 myg1 nab2 pol1 tat2
  uta1 yav1` (CW, suffix `c`) and the same with `end1 hot1` instead of `geo1 kam1` (GCW, `g`).
  Space: CW {spa3c, spa6c, spa7c}_ass, GCW {spa1g, spa8g, spa9g}_ass, one picked at random.
- Fleet models: CW `gal_prp_assaultship` / `gal_prp_fedcruiser`; GCW
  `gal_prp_moncalamaricruiser` / `gal_prp_stardestroyer`. Icons `<side>_fleet_normal_icon` and
  `_stroke`.
- Scene: `GAL\GAL1.LVL` holds `<p>`, `<p>_system`, `<p>_camera`, `<p>_fleet1/2` per node,
  `gal_prp_galaxy`, and the fleet model classes. Voice and music: `SOUND\GAL.LVL` (`gal_vo`,
  `gal_vo_slow`, `gal_music`). Load screen `LOAD\GAL_CON.LVL`.

The baked scene holds more than either era uses [V `engine/assets_baked/bf2_gal1/manifest.ron`]:
- a Death Star body `dea` (class `gal_prp_death_star`, at x 26.7, z -116.0) with `dea_camera` and
  `dea_fleet1/2`, at the position of GCW's `star18` (25.4, -118.6);
- `tantive` (`gal_prp_tantive`) at (144.4, 121.3), beside Tatooine (145.0, 121.0);
- star slots no era uses: `star01` (-145, -51), `star08` (40, 164), `star09` (115, 161),
  `star11` (171, 101), `star14` (217, -87), `star16` (138, -121), and `star19` (-37, -100, camera
  position only). Each of 01, 08, 09, 11, 14 and 16 already has `_camera` and `_fleet1/2` anchors.

### 2.3 Setup screens [V] `ifs_sp_campaign`, `start_*`, `customsetup`

| Scenario | Script | Era | Human side | Human holds |
|---|---|---|---|---|
| 1 Birth of the Rebellion | `start_all` | GCW | Rebels | hot, dag, yav |
| 2 The Confederate Uprising | `start_cis` | CW | CIS | geo, mus, uta |
| 3 Republic Sovereignty | `start_rep` | CW | Republic | cor, kam, nab |
| 4 Dark Reign of the Empire | `start_imp` | GCW | Empire | cor, end, mus |

- The AI side holds every other planet. Each side starts with one fleet at a random pick from
  its `planetStart`. Every pad plays co-op on the human side.
- "Versus" (`customsetup`; the PS2 shows it only in splitscreen): era; random or fixed layout;
  victory Total Conquest, Turn Limit (5-100, default 10) or Credit Acquisition (40-1000 in 10s,
  default 200). Base Conquest exists in the code but the scroll skips it. No starting fleets.
  A random layout gives each side its three `planetStart` planets and splits the rest by shuffle.
- `ifs_freeform_sides`: each pad picks side 1 or 2; a side with no pad is AI. Both pads on one
  side is co-op; one per side is versus, turn-taking on one screen with the battle in
  splitscreen.
- A leftover multiplayer GC option (`ifs_mp_maptype`, `ScriptCB_SetMetagameRulesOn`) is never
  pushed. BF2 has no LAN or online GC.

### 2.4 A turn [V] `main.f15`, `fleet`, `purchase_unit`, `purchase_tech`

- A turn is one side's move; `turnNumber` rises by one per side.
- Shopping, any order and amount:
  - Fleet on an owned planet without one of your fleets: cost 0, 100, ... 1300 by fleets owned.
    The table stops there, so 14 fleets is an accidental cap [D].
  - Permanent unit unlocks: soldier and pilot free; assault, sniper, engineer 100; marine 80
    (space only); officer, special 180.
  - Bonus cards into 3 slots. Every card's "research" is pre-owned, so the 100-credit research
    step never happens [D]. Play costs on the PS2: adrenaline 20, reinforcement 20,
    defense_grid 20, bacta 40, supply_cache 40, armor 40, espionage 60, blaster 60,
    leadership 80. The PC differs: supply_cache 20, defense_grid 40.
- Then move one fleet along a lane to a node without your own fleet, or skip. An enemy planet,
  or a node now holding both fleets, starts a battle.
- Victory is checked in `NextTurn`, after the summary.

### 2.5 Battles [V] `battle_mode`, `battle_card`, `main.f12-f13`

- Both fleets on one node: space battle. Your fleet at an enemy planet with no enemy fleet: planet
  battle. Attacking an enemy planet that holds an enemy fleet: space first; if the attacker wins,
  the planet battle follows in the same turn.
- Order: mode screen (auto-accepts, one mode) -> attacker card -> defender card. A card calls
  `ActivateBonus(team, "team_bonus_"..bonus)` and is used up. AI card picks are weighted by
  `hints` patterns over the mission name (for example `con$` 3, `^spa` 0), with weight 2 left
  for "no card".
- Launch: `SetMissionNames`, `SaveState`, `SaveMissionSetup({units, world})`,
  `MetagameSetSide` per pad, `SetDifficulty`, `EnterMission`. That pre-battle `SaveState` is the
  original's autosave point.
- In the mission, `SetupTeams` adds a class only if `units[side][class]` is set (98 of 128 BF2
  mission scripts call it) [V `setup_teams` pc 12-81]. Space maps load the sky of the saved
  setup's `world` (`ReadDataFile("SPA\\spa_sky.lvl", world)`) [V `spa3c_ass` pc 226-237].
  `SaveMissionSetup` passes the selected planet's name as `world` when the node is a planet and
  `spa` when it is a star node [V `ifs_freeform_main` f12 pc 17-22]; `kas` is only the mission's
  own fallback when no setup is saved (Instant Action) [V `spa3c_ass` pc 229-237].
- Under `metagame` rules [V, checked against the original game (PC)]:
  - heroes are off; only the leader card turns them on;
  - no side switching; each pad spawns on its bound side;
  - quitting from the pause menu loses the battle (Restart hidden, key
    `ifs.pause.warn_quit_meta`);
  - the AI respawn cap is lifted;
  - teams are normalised by side id, so GC side 1/2 is canonical whatever team the mission gave
    each side.

Bonus cards [V card table; effects V, checked against the original game (PC)]:

| Card | Bonus id | Effect in battle | openbf today |
|---|---|---|---|
| adrenaline | `energy_boost` | stamina regenerates 3x | `energy_restore` exists (`core/src/soldier.rs:96`), no x3 |
| supply_cache | `supplies` | 2x clips | noted as not built (`core/src/ai/arsenal.rs:21`) |
| reinforcement | `garrison` | once, at 20 % reinforcements: +20 % of max | none |
| defense_grid | `autoturrets` | turrets on each held post's turret path | turret paths not baked |
| bacta_refinery | `bacta_tanks` | +1 % max health per second | none |
| advanced_armor | `combat_shielding` | spawn with +25 % max health | none |
| espionage | `sabotage` | enemy vehicles spawn at 25 % health | none |
| blaster_amplification | `advanced_blasters` | damage x(1 + ODF `BonusAmplification`), `BonusColor` bolts | `team_bonus_scale` parsed (`core/src/weapon/ordnance.rs:246-273`), every caller passes `false` (`core/src/sim/combat.rs:355`) |
| leadership | `leader` | heroes on, first hero after 120 s | `HeroUnlock` has no such rule (`core/src/sim/heroes.rs:26-33`) |

The engine also has `sensor_array` (enemies on the minimap), which no card uses. The
manager keeps one slot per team and is reset at level teardown; a voice line announces each
team's bonus 5 s after the start.

### 2.6 Results and victory [V] `main.f13`, `main.f31-f34`

- The winner gets `victory` credits, the loser `defeat` (space battles 30/10).
- Planet battles only: the planet goes to the winner; a captured base becomes neutral (0) and
  leaves play. Each side then gets the sum of `turn` over the planets it owns. This is the only
  income; there is none per turn.
- The loser's fleet at that node is destroyed. The AI remembers the last 3 battle planets.
- Starting credits are 100 per side.
- Total Conquest: own every planet still in play and the enemy has no fleets. Turn limit N:
  after 2N turns, most planets wins, then most credits. Credits limit N: first to N. Base
  Conquest: the enemy has lost its base (not selectable). The end screen plays `gcwin<side>1`.

### 2.7 AI [V lift, constants match the PC]

- Tuning: `turncount 5`, `fleetscore 15`, `enemyvaluescale 0.5`, `threatscale 0.5`,
  `aggression 1.0`.
- Planet value `0.5*(victory + turn*5) + 0.5*(defeat - 15)`, discounted 1/8, 1/4, 1/2 for the
  last three battles, spread over the graph halving per hop, plus fleet threat.
- Each turn: one weighted purchase (units `(100 + enemy unit value)/cost`, cards
  `(40 + enemy card value)/cost` while a slot is free), one weighted fleet build (odds of none grow
  with cost), one weighted move `2^(0.2*(value_dest - value_here))`.

### 2.8 Saving [V] `main.f35/f36` and the engine's save path

- `SaveMetagameState` packs 26 values: custom prefs, scenario (PS2: `teamCode[1]`, so a reload
  re-runs only the era start), profile->team, lastSelected, lastFleet, planetTeam, planetFleet,
  planetNext, teamResources, units owned, tech cards, tech in use, playerTeam, turnNumber,
  curScreen, fleet turn/start/next, launchMission, activeBonus, winnerTeam, fleetBattle,
  recentPlanets, planetResources, battleResources, soakMode. Zlib level 9 into a 0x200-byte
  buffer; the memory-card save is that buffer.
- The result screen asks to save after every battle. A reload with no battle result re-applies
  `launchMission` and `activeBonus`, so a battle cannot be dodged by reloading.

### 2.9 BF1, as evidence only [V `metagame_state.luac` pc 482 and the BF1 shell scripts]

- BF1's GC has no credits, fleets or purchases. 10 planets: six contested with 2 maps each
  (Bespin, Kashyyyk, Naboo, Rhen Var, Tatooine, Yavin), four home planets with 1 map (Endor,
  Geonosis, Hoth, Kamino; the era drops two). No lanes. A planet held on both maps gives a free
  one-battle bonus (Regeneration, Reinforcements, SensorJam, Hero, Sabotage, AdvancedTraining).
- BF1 had splitscreen and online GC. The host alone writes each decision, and the engine sends
  all planets' state to clients while metagame rules are on [V, engine]. That is a precedent for
  host authority with replicated state.

### 2.10 Community practice (R1 survey)

- PC mods load through numbered `custom_gc_<n>.lvl` shell slots; slot clashes are a known pain
  point, and only one custom GC can be loaded at a time. Large GCs need separately installed map
  packs.
- Ideas seen: big merged galaxies (38 and 141 planets), choose-your-planets setup, catch-up
  income, per-planet battle tuning, several GCs in one menu, auto-resolve, GCs for custom eras,
  an unused battle-mode screen offering CTF or Hunt per planet.
- The MIT multiplayer GC addon: the host owns the campaign and its save; peers receive the whole
  state on every change; one commander per side makes the strategic choices from a closed action
  set; the AI turn runs only on the host; optional turn timer; battles launch after every peer
  acknowledges the setup.

## 3. What openbf has today

- Shell: `RowId::GalacticConquest` (`engine/crates/ui/src/shell_ps2.rs:154`, key `ifs.sp.meta`
  at 206) is disabled in the Singleplayer stack (503) and the Splitscreen list (583). No GC
  `Page` (121-142) or `ShellCommand` (315-339). Tests asserting the grey row:
  `ui/src/shell_ps2/tests.rs:374, 872`, `game/tests/suite/shell_layout.rs:58`. The Rise of the
  Empire pages and `campaign_saves` already use the disc's metagame save keys
  (`ifs.meta.load.*`) and are the template for GC load/save pages [V].
- Battles: every map the original GC launches exists as an openbf mission (`bf2_<map>_con(_cw)`,
  legacy `tat2_con`, `bf2_spa{1,3,6,7,8,9}_ass`), and so do all BF1 Conquest missions and BF2
  `dea1`, `tan1`, `tat3` [V `engine/missions`, generated]. `round_setup::setup_for`
  (`game/src/main/round_setup.rs:51`) builds a `BattleSetup` from map, mode, armies and era;
  `mission::pick_for_era` falls back to another pair's mission when the map has none for the
  asked armies, which the log calls "a cross-era pair" (`game/src/mission.rs:562-574, 707`) [V].
- Map catalog: 16 BF1 maps (`ui/src/shell/catalog.rs:179`) and 24 BF2 maps (129), with eras per
  map [V]. Era-locked: BF1 `end1`, `hot1` (GCW), `geo1`, `kam1` (CW); BF2 `end1`, `hot1` (GCW),
  `geo1` (CW); space maps `spa3/6/7` CW, `spa1/8/9` GCW.
- Result: `w.sim.outcome` (`game/src/main/windowed.rs:2603-2608`), consumed by
  `finish_campaign_round` (2508), which a GC result path can copy [V].
- Forced human sides exist: `HumanSeat.team: Option<u8>` (`game/src/netplay/dto.rs:259-268`) [V].
- `ScriptCB_SetGameRules("metagame")` is treated as campaign rules for scripts only
  (`game/src/campaign_bindings/sim_ai.rs:115-129`); `ScriptCB_IsMissionSetupSaved` is stubbed
  false (`campaign_bindings/general.rs:17`) [V].
- LAN refuses campaign rounds (`round_setup.rs:199-202`); `start_campaign` clears `split_party`
  (`windowed.rs:1536-1549`) [V].
- Galaxy scene: `bf2_gal1` is baked (`launcher/src/pipeline/rebake.rs:388-410`) with globes,
  fleets, the 12 `gal_shell_*` card models, anchors, effects and music; `front/gal.rs`
  `GalPlanetView` draws one planet at a time for Rise of the Empire. Missing: GC 2D shell art
  (`SHELL_TEXTURES`, `bake/src/shell.rs:70-79`, has 8 sheets, none of the fleet icons, seals or
  lock icon), lanes, fleets on the map, picking, whole-galaxy view [V].
- Saves: `Profile` holds `CampaignProgress` (`game/src/profile.rs:429, 507-521`) in a strict
  `profiles.ron` catalog. The private v1 checklist moves profiles to a binary catalog with
  per-record checksums and atomic writes, with no compatibility and no new `serde(default)` [V].
- Mods: `extensions::mods::ModMapSummary` (`extensions/src/mods.rs:197-227`) carries
  `stock_row`, `legacy_code`, `modes_custom_eras`, `sound_planets` and `era_overrides`; custom
  eras and modes run through `mods_runtime` (PR #197). Nothing models a GC [V].
- The offline Lua 5.0 reader and restricted evaluator exist in `mungefs::lua50`
  (`eval.rs:940 evaluate_toplevel`), used for addon `addme.script` [V].
- A mod era's metadata `ModEraMeta` (`extensions/src/mods.rs:231-237`) holds only `name` and
  `icon`; it carries no sides [V]. `pick_for_era` returns `None` for a custom era whose
  `<map>_<mode>_era_<era>.ron` is missing (`game/src/mission.rs:713-731`), while for stock eras
  `pick_index` (`mission.rs:562-574`) runs the map's default mission with the armies as picked [V].
- Difficulty: `core::skill::Difficulty` has four tiers, Easy, Normal, Hard and Elite
  (`core/src/skill.rs:233`), and every round setup takes one (`round_setup.rs:32, 60, 256`) [V].
  Adaptive difficulty (`core/src/sim/adaptive.rs`, FEATURE_SET) drifts bots by up to 10 % when the
  humans are all on one side, and is off with humans on both sides [V].
- LAN content: `netplay::content::ContentManifest::intersect` (`game/src/netplay/content.rs:72`)
  gives what every peer can play (maps, games, mods); a peer without a round's map is benched
  ("you join the next round", LAN_MULTIPLAYER 4.2) [V]. The lobby payload
  (`HostCommand::SetLobby`) is capped at `net::msg::MAX_LOBBY` = 64 KiB and `Msg::Request` at
  `MAX_REQUEST` = 4 KiB (`net/src/msg.rs:20, 23`) [V].
- Rebake: every step is called with `?`, so a failing step fails the rebake; shell-Lua work is
  already skipped for a PC LVL-dir source (`launcher/src/pipeline/rebake.rs:380`,
  `generate_shell_credits`) [V].

## 4. Design: where GC lives

**Native Rust rules, data from the player's copy.** [D]

- Running the disc's GC Lua is ruled out: PLAN.md forbids a Lua VM at runtime; the scripts are
  UI-mixed and call about 100 shell natives; `scripts/campaign_ir.py` rejects 7 of the 32
  (`break` in ai, battle_card, fleet, purchase_tech, purchase_unit; nesting in freeform_load).
- The data scripts (`init_common`, `init_cw`, `init_gcw`, `start_*`) are read offline at bake
  time and their tables become the stock layer of the galaxy definition. openbf's additions
  (new bodies, grouped sites, merged lanes, rulebook values) are a committed openbf data file.
- A new workspace crate **`galactic`** holds the rules: definition loading, state, actions, turn
  flow, economy, victory, AI, save format. It depends only on `manifest` (schema) and serde, has
  no wall clock and draws randomness from its own seeded generator, so it is deterministic,
  fast to test headless, and the same on every peer.
- The `game` crate glues it to the shell, the galaxy renderer, battles, splitscreen and LAN.
- Battle effects (bonuses, class whitelist, metagame rules) live in `core`, off by default, so
  every non-GC round stays bit-identical (`--sim-hash 100` pin unchanged).

### 4.1 The galaxy definition (data)

Schema in `manifest/src/galactic.rs` (one definition for bake and runtime). The bake writes
`engine/assets_baked/galactic/galaxy.ron`. Outline:

```
GalaxyDef(
  version, sources: [(copy, digest, known: bool)],   // which shell scripts it came from
  scene: "bf2_gal1",
  bodies: [ Body(
    id: "tat", name_key, kind: Planet | Station | Star,       // star nodes are bodies too
    anchor: Entity("tat") | Slot("star16") | Pos(x, y, z),   // GAL1 entity or a free slot
    model: Some("gal_prp_tatooine"), sky_world: "tat",       // default "spa" (stars, new bodies)
    sites: [ Site(
      id: "bf2.tat3", map_key: "bf2_tat3",    // catalog key; resolves eras and missions
      label_key, role: Ground | Orbital | Space, pin: Some((lat, lon)),
      values: (victory, defeat, turn), base_of: None | Some("all"),
      tags: ["vehicles"], links: ["bf2.tat2", ...] ) ],
    hold_bonus: (turn) ) ],
  lanes: [Lane(a: "bes", b: "hot", eras: Both | Only("cw"))],   // undirected, era-tagged
  eras: [ Era(id: "gcw", sides: ["all","imp"], bases, starts, space_pool, fleet_class,
              fleet_icon, side_names) ],
  scenarios: [ Scenario(id, era, name_key, human_side, holds, rest_to) ],  // fleets: era starts
  economy: (start_credits, fleet_cost: Linear(100), units: [...], cards: [Card(id, bonus,
            cost, hints)], space_value, slots: 3),
  bonuses: [ Bonus(id: "energy_boost", params: { "stamina_regen_permille": 3000 }) , ...],
  ai: (turncount, fleetscore, enemyvaluescale, threatscale, aggression),
)
```

- Every keyed collection in `GalaxyDef`, `Galaxy` and `GcState` is a `BTreeMap` or a `Vec`
  sorted by id, never a `HashMap`, so encodings are byte-stable across runs and peers.
- `bonuses` holds the effect sizes of the ten engine bonus ids (the nine carded ones plus
  `sensor_array`) as integer per-mille or tick parameters, which core reads from
  `BattleSetup.gc`. A card is `(id, bonus, cost, hints)` in data, so a mod or overlay can retune a
  card or add one for any of the ten ids (for example `sensor_array`) without a code change. A
  new effect kind still needs code.

- Site ids are stable strings: `bf1.<map>`, `bf2.<map>`, `mod.<mod id>.<map key>`. Saves and
  links use ids, never indexes.
- `map_key` is the catalog key (`ui::shell::catalog`), so the legacy keys (`tat1` = BF1 Dune
  Sea, `tat2` = BF2 Mos Eisley, `bf1_tat2` = BF1 Mos Eisley) resolve in one place.
- Two layers merged by the bake: the **stock layer** read from the player's shell scripts
  (lanes, values, missions, starts, bases, fleet classes, card table, AI tuning) and the
  **openbf layer** (`bake/src/galactic/openbf_layer.rs`, RON in a Rust constant since the export refuses `.ron` files, committed: new bodies, site grouping,
  extra lanes, the rulebook values that replace per-copy differences, scenario holdings for the
  new bodies).
- Copies differ in a few values (card costs, the one-way star17 lane; 2.2, 2.4). Every value
  that differs between known copies always comes from the openbf layer, whatever the copy, so
  every player gets the same galaxy without per-copy corrections [D]. The bake records the shell
  scripts' digest. **An unknown digest warns; a corrupt copy refuses.** An unknown copy bakes,
  with a logged warning, only when its tables pass every check: both eras' planets, lanes,
  values, starts, bases and missions present and consistent; every string identifier-shaped
  (`[a-z0-9_.]`); side codes and text keys openbf's; unit classes and card hints known; every
  scene name (anchors, models, fleet classes and explosions, card meshes, deleted entities) in
  the baked `bf2_gal1` scene, so the step runs after that bake; the evaluator never cut short by
  a bound; and the merged result equal to the pinned galaxy (`PINNED_LANES`, `PINNED_HOPS`,
  `PINNED_GALAXY` in `bake/src/galactic.rs`). Anything else, including a value that differs
  but still reads as valid, is refused with the reason logged: the openbf layer, not the copy,
  decides the galaxy [D, P1 review]. A seeded corruption run (600 cases of 1-4 bytes inside the
  GC scripts) baked either nothing or the reference bytes [V].
- Derived site data is not stored: a site's tags (`site_tags`) and default links
  (`site_links`, used when `links` is `None`) are worked out from the definition by the shared
  rules in `manifest::galactic::rules`, which the bake, the runtime `Galaxy` and mod overlays
  all call (`apply_layer_bodies`, `apply_overlay`, `union_lanes`, `validate`, `validate_era`,
  `era_lanes`, `hops`). A site a mod adds to a stock body therefore joins its default ring.
- Scenario starting fleets are the era's `starts`, by design: each stock `start_<id>` fills
  `planetFleet` with one random pick per side from the era's `planetStart` [V: the four start
  scripts' constants]. `Scenario` has no fleet field; the bake refuses a start script that sets
  its own `planetStart` or fixes a fleet outside it.
- The galactic bake step is **non-fatal**: an extraction or validation failure, an unknown copy
  whose tables do not validate, or a source the extractor cannot read logs the reason and writes
  no `galaxy.ron`, so the rebake succeeds and the GC row stays grey. Any earlier `galaxy.ron` is
  removed before the source is read, the new one is written through a temporary file and a
  rename, and a reader panic is caught and logged as a skip. A PC LVL-dir source is read
  from its `shell.lvl` the same way where the reader handles its script chunks [H: the PC
  shell's script encoding was not read; no PC copy was present]; until that is confirmed a PC
  LVL-dir source writes no galaxy and logs "unsupported source". That leaves PC-install players
  without GC, so it is tracked as packet **P1b** (7) and blocks P6 for PC installs. The Xbox shell copy was read
  at P1 [V]: its tables validate and bake a galaxy byte-identical to the console copy's, once
  the shop's card order (which the two copies list differently) is set by the openbf layer
  (`card_order`); see `gc-setup-result.md`.
- At GC start the runtime builds a `Galaxy` from the definition, the content available (single
  player and splitscreen: the installed maps and active mods; LAN: the lobby's content
  intersection, 4.9) and the era: a site whose map is not available is left out; a body with no
  site left is left out with its lanes; a lane not tagged for the era is left out. The openbf
  layer is chosen so leaving out Bespin, Rhen Var or both (the bodies that need BF1) never
  disconnects either era's graph (a bake test checks every subset). The Death Star is a stock BF2
  map, present whenever a galaxy exists.

### 4.2 The merged galaxy (default layout) [D; positions V from the GAL1 manifest]

18 bodies, 40 battle sites (33 ground, 1 orbital, 6 space) and 12 star nodes (star02 03 04 05
06 07 10 12 13 15 17 20), in one definition for both eras:

| Body | Anchor | Sites (catalog key; eras with own missions) | Base |
|---|---|---|---|
| Coruscant | `cor` | bf2 cor1 (both) | |
| Dagobah | `dag` | bf2 dag1 (both) | |
| Death Star | `dea` (station, replaces `star18`) | bf2 dea1 (both) | |
| Endor | `end` | bf1 end1 (GCW), bf2 end1 (GCW) | GCW Empire: bf2 end1 |
| Felucia | `fel` | bf2 fel1 (both) | |
| Geonosis | `geo` | bf1 geo1 (CW), bf2 geo1 (CW) | CW CIS: bf2 geo1 |
| Hoth | `hot` | bf1 hot1 (GCW), bf2 hot1 (GCW) | GCW Rebels: bf2 hot1 |
| Kamino | `kam` (a planet in both eras) | bf1 kam1 (CW), bf2 kam1 (both) | CW Republic: bf2 kam1 |
| Kashyyyk | `kas` | bf1 kas1, bf1 kas2, bf2 kas2 (both) | |
| Mustafar | `mus` | bf2 mus1 (both) | |
| Mygeeto | `myg` | bf2 myg1 (both) | |
| Naboo | `nab` | bf1 nab1, bf1 nab2, bf2 nab2 (both) | |
| Polis Massa | `pol` | bf2 pol1 (both) | |
| Tatooine | `tat` | bf1 tat1, bf1 tat2, bf2 tat2, bf2 tat3 (both); bf2 tan1 as an orbital site at `tantive` | |
| Utapau | `uta` | bf2 uta1 (both) | |
| Yavin 4 | `yav` | bf1 yav1, bf1 yav2, bf2 yav1 (both) | |
| Bespin (new) | slot `star01` | bf1 bes1, bf1 bes2 (both) | |
| Rhen Var (new) | slot `star16` | bf1 rhn1, bf1 rhn2 (both) | |

Space sites (role Space, not owned; each binds a BF2 space map to the body it depicts) [V map
names `ui/src/shell/tests.rs:21-26`]: spa1 Yavin 4, spa3 Kashyyyk, spa6 Mygeeto, spa7 Felucia,
spa8 Hoth, spa9 Tatooine.

- Count: 33 ground sites (16 BF1 + 17 BF2), 1 orbital site (bf2 tan1) and 6 space sites: 40
  battle sites, one per catalog map (16 BF1 + 24 BF2). Every GC, in either era, contains all 40
  when both games are installed.
- Eras: a GC is played in one era (its two sides). A site whose map has no mission for that era
  is played as a cross-era battle through the existing fallback (`pick_index`: the map's default
  mission with the GC's armies), so Hoth and Endor stay in a CW galaxy and Geonosis in a GCW one.
  The same applies to space maps. No map is dropped. (Decision D1.)
- Space battles: a space battle at a body with a space site uses that site's map (cross-era
  where needed, so CW plays spa8 over Hoth and GCW plays spa3 over Kashyyyk); a space battle at
  any other body or a star node draws from a pool of all six, least recently played first, with
  a seeded tie-break. So every space map is reachable in both eras and all six rotate. Sky:
  `sky_world` of the body, `spa` for star nodes (as the original passes), and for the new bodies
  Bespin, Rhen Var and the Death Star a `sky_world` in the openbf layer, default `spa`.
  (Decision D9.)
- Lanes: each lane is tagged with the eras it exists in, so each era keeps its own shape.
  - Stock lanes between nodes both eras have keep their own era: both-era lanes stay `Both`,
    the CW-only lanes cor-myg, pol-star02, star02-star20 and star15-star17 stay CW, and the
    GCW-only star07-star10, star10-star12 and star10-tat stay GCW. The one-way star17 lane becomes
    two-way in CW. `star18` becomes the Death Star body.
  - Bodies missing from one era's table get that era's openbf lanes, copied from their lanes in
    the other era, so those lanes become `Both`: in CW, Hoth {star02, star03} (with star03's pol
    lane), Endor {star20, dea} and the Death Star {cor, myg, end}; in GCW, Geonosis {star07, tat}.
    Result: 42 lanes `Both`, 4 CW-only, 3 GCW-only.
  - New bodies, both eras: Bespin {hot, star02} (not star20: that would join both ends of the
    star02-star20 shortcut), Rhen Var {yav, myg, star15}.
  - That is 49 lanes in the definition: CW plays 46, GCW 45. Every body keeps at least two lanes
    in each era, with or without Bespin and Rhen Var. [D, computed from the tables in 2.2]
  - Base distance (a P1 test pins it): GCW Hoth to Endor stays 9 hops, as in the original GCW;
    CW Geonosis to Kamino stays 2 (geo-tat-kam), as in the original CW. An earlier draft merged
    both eras' lanes into one graph, which cut GCW Hoth to Endor to 3; era tags avoid that.
- Bases and starts per era as in 2.2. The four stock scenarios keep their human holdings; every
  body not listed (including Bespin, Rhen Var, the Death Star, CW Hoth and Endor, GCW Geonosis
  and Kamino) goes to the AI side, matching the original's "the AI holds the rest".
- Kamino in GCW: the original's space-only `kam_star` is dropped; Kamino is a full body.

### 4.3 Grouped sites: look, links and rules

Look [D]:
- Overview: each body is its globe. A body with several sites draws a ring of small site beacons
  around the globe, one per site, coloured by owner (side colour; grey for neutral or out of
  play; hollow for dormant, see 4.10). A held body (all in-play sites one side's) draws a full
  ring in that side's colour.
- Orbital sites (Tantive IV) are a small ship marker in orbit, using `gal_prp_tantive`.
- Selecting a body moves the camera to `<p>_camera` and opens the site list beside it (BF2
  list style): map name with source ("Mos Eisley (BF1)"), owner, values, and links drawn as arcs
  between beacons.

```
   overview                         body view (Tatooine)
      o Hoth                         +-------------------+  Tatooine
     /                               |     .-""-.        |  > Dune Sea (BF1)      Empire
  Bespin o--* star02                 |  o /      \ o     |    Mos Eisley (BF1)    Rebels
            |                        |   |  TAT   |      |    Mos Eisley (BF2)    Empire
            *--- star20 --- o Endor  |  o \      / o     |    Jabba's Palace      Empire
                                     |     '-..-'   >=   |    Tantive IV (orbit)  Rebels
   (ring of beacons = sites)         +-------------------+  [A] attack  [Y] fleet
```

The sketch is a proposal; the renderer packet starts from an agreed sketch (decision D13).

Links [D]:
- **Lanes** join bodies and star nodes; only fleets use them.
- **Site links** join sites on one body. Default: a ring in catalog order (a single link for two
  sites); an orbital site links to every ground site. The openbf layer or a mod can override.

Rules [D]:
- One move per side per turn, from a closed action set (`GcAction`); purchases (units, cards,
  fleet builds) are free actions, as in BF2:
  - `Move { fleet, to, land: Option<site> }`: move a fleet one lane. On arrival at a node with an
    enemy fleet, a space battle follows; if the attacker wins and `land` names an enemy site, the
    landing follows in the same turn (the original's space-then-ground). With no enemy fleet and
    `land` set, the landing is the battle. Arrival without a landing is allowed and ends the move,
    including at a body with enemy sites.
  - `Land { body, site }`: a fleet already in orbit of a body with no enemy fleet attacks any
    enemy site there without moving. It uses the turn's one move.
  - `Push { from, to }` (ground push, decision D4): a side that owns a site attacks a linked enemy
    site on the same body without a fleet. It uses the turn's one move.
  - `Skip`.
- A body whose sites are all dormant (4.10) or out of play stays a transit node: fleets may move
  through it, stop there and fight space battles there; it has no landings, no fleet builds and
  no hold bonus, and does not count as a held body.
- Building a fleet needs at least one owned site on the body and no fleet of either side
  there, so two opposing fleets never share a body without a battle.
- Fleet losses: a space battle destroys the loser's fleet; a landing (from a move, from
  orbit, or after a won space battle) destroys the attacker's fleet only if the attacker
  loses, as in BF2; a ground push destroys no fleet, and a defender's fleet in orbit is
  never destroyed by a ground battle.
- A captured base site becomes neutral and out of play, as in BF2; the base body's other sites
  carry on as ordinary sites.
- Income after each planet battle: the sum of `turn` over owned in-play sites, plus each held
  body's `hold_bonus`. Defaults (PROVISIONAL, replace: tuning pass, SPECS item 7): every site
  50/20/2, base sites 100/35/6, hold bonus 2 per body, 4 for a base body; space 30/10.
- Victory counts owned ground and orbital sites in play (space sites are never owned): Total
  Conquest = every in-play site and no enemy fleets; Turn limit = most sites, then most held
  bodies, then credits; Credits limit unchanged; Base Conquest = the enemy's base site is taken.
  A dormant base site counts as not taken, so Base Conquest cannot be won against that side
  until the site wakes; when a GC starts with no base for a side (a custom era without one),
  Base Conquest is not offered.
- Bonus cards stay bought cards (BF2). BF1's free bonus for a held planet is an option, off by
  default (decision D15).

### 4.4 State model and save format

The state (`galactic::state::GcState`), serde, no `serde(default)` anywhere:

- `header`: format version, openbf build id, galaxy digest.
- `galaxy`: the **frozen** `Galaxy` this GC started with (bodies, sites, lanes, era, economy,
  bonus parameters, AI tuning) and its digest. Budget [V, P1 review]: the baked definition with
  whitespace stripped is 14 572 bytes once derived tags, resolved links and scenario fleets are
  no longer stored (15 966 before), already close to P2's 16 KB. P2 measures the frozen copy
  with the binary v1 encoder and drops what the runtime can rebuild (the other era's lanes and
  bases, the scenarios, the card hints); if it still does not fit, P2 revises the 16 KB figure on
  purpose rather than by accident. Embedding it keeps a save playable when mods or
  data change later. It is immutable after start; LAN sends it once (4.9).
- `setup`: scenario id or custom prefs (era, layout seed, victory rule and limit, options), the
  difficulty tier (4.12), and the mods the GC started with (id and version), including the mod
  that supplied a custom era or its sides, if any.
- `rng`: the generator state.
- `turn`, `active_side`.
- `sides[2]`: side code, controller (AI, local seats, LAN commander), credits, owned units
  (bitset over the unit list), card slots `[Option<CardId>; 3]`, recent battles (3, for the AI).
- `sites`: `BTreeMap` site id -> owner (`Side(0|1) | Neutral | OutOfPlay`) and `dormant` flag.
- `fleets`: `BTreeMap` body id -> fleets there, at most one fleet per side per body.
- `space_recent`: the space maps last played, for the least-recently-played pool.
- `pending`: `Option<PendingBattle { kind: Space | Ground, body, site, attacker,
  approach: Fleet | Push, map key, mission seed, cards: [Option<CardId>; 2],
  then_ground: Option<site> }>`, written before launch
  so a reload relaunches the same battle (no dodging by reload, as in 2.8).
- `log`: battles fought (for the end screen and stats).
- `seats`: profile -> side map for local players (display only; not authority).

Save files [D, fits the v1 binary-profile plan]:
- Kept **out of `Profile`**: a required field breaks every `profiles.ron` before v1 and a
  `serde(default)` breaks the v1 rule; GC state also changes every turn.
- One file per GC: `openbf_data/galactic/<owner profile>/<gc id>.gcs`. Layout: magic `OBGC`,
  format version (u16), payload length, payload (the v1 encoder, decision D16), CRC-32 of the
  payload. Atomic write (temp file, flush, rename). A bad checksum or another version is refused
  with a message and the file is left alone; there is no migration (v1 rule).
- Autosave: after every turn (summary) and after every battle result, plus the pre-battle
  `pending` write. One rolling file per GC; "Save as" makes a copy under a new id.
- The owner key is the profile's catalog slot id if it is stable across renames, else the name
  [H: check `profile::store::Slot`].

### 4.5 Presentation: galaxy map and screens

- Renderer: a `GalaxyView` grown from `front/gal.rs` `GalPlanetView`: all globes and
  `gal_prp_galaxy`, overview and body zoom (the original's map-camera natives become a camera
  rig between `gal_prp_camera_pos` and `<p>_camera`), fleet models at `<p>_fleet1/2` (for new
  bodies the slot's `star01_fleet1/2`, `star16_fleet1/2`), lanes as camera-facing beams, site
  beacons, selection and move highlights, picking by screen projection.
- Bespin and Rhen Var globes: their sites are BF1 maps, so these bodies exist only when BF1 is
  installed; the BF1 shell holds planet meshes for both [H: names to find in BF1 SHELL.LVL]. A
  stand-in tinted globe covers a failed bake (decision D3).
- Screens, BF2 style, in `ui::shell_ps2`: scenario list (4 stock + Versus/custom + Load), custom
  setup (era, layout, victory type and limit, mod sites on/off), sides (one pad per seat picks a
  side), galaxy (turn HUD: side, credits, turn), purchase units, purchase cards, fleet build,
  battle (body/site description, attack, back), card pick (attacker then defender), result
  (credits breakdown), summary, end (the `gcwin<side>1` movie where baked), GC pause menu, saves
  (from `campaign_saves`).
- Assets to bake: GC shell textures (`<side>_fleet_normal_icon/_stroke`, `seal_<side>`,
  `lock_icon`; PC originals first per the upscale rule), the GC load screen `LOAD\GAL_CON.LVL`,
  the metagame voice bank and music [H: `SOUND\GAL.LVL` or `SOUND\SHELL.LVL`]. Input, audio and
  text are in 4.13-4.15.

### 4.6 Battle hand-off and result

- `galactic` produces a `GcBattle { site or space, body, map key, mode, era sides, attacker,
  per-side units, per-side card, sky world, seed }`.
- `round_setup::gc_setup` (new, beside `campaign_setup`) builds it through `setup_for`'s mission
  pick (map key + `con` or `ass`, the era's armies, cross-era fallback) and adds `BattleSetup.gc:
  Option<GcRound>`:
  - forced sides: every human's team from their GC side (`HumanSeat.team = Some(..)` in LAN and
    split; `player_team` alone);
  - class whitelist: the mission's class list filtered by owned units. The unit list maps to
    class roles per roster (BF2: soldier, assault, sniper, engineer, officer, special, pilot,
    marine). BF1 rosters need a role table [H: which classes BF1 maps carry in openbf];
  - the two cards, as team bonuses in `core`;
  - metagame rules: no side switching, quit counts as a loss, Restart hidden, heroes by the
    heroes rule (decision D7), and the original's lifted AI respawn cap only if the openbf
    rulebook wants it (it changes difficulty tuning; default keep openbf's tuned spawning);
  - space battles: the body's space site, else the six-map pool's least recently played map
    (seeded tie-break), as in 4.2; sky from the node's `sky_world` (`spa` for star nodes), as the
    original's saved setup does, where openbf's space missions take a world sky [H: openbf's
    space-sky selection], else their default;
  - difficulty: the GC's tier (4.12).
- Team mapping: GC sides are canonical; the result maps the winning mission team back to a GC
  side by faction (and by the pick's `player_team` swap for cross-era picks).
- Result: `finish_gc_round` (modelled on `finish_campaign_round`) reads `w.sim.outcome`, or a
  quit (loss for the quitting seat's side), hands `GcOutcome { winner }` to `galactic::apply`,
  autosaves, and returns to the result screen.
- Tickets, tiers and awards: the map's own tuned tickets and tier apply; cards are a bonus on top
  (awards stay a bonus too). Garrison's mid-battle top-up is the one ticket change.

### 4.7 Bonuses in battle (core)

- `core::sim::team_bonus`: a per-team bitset set at round start, hashed into the sim state only
  when non-empty (so non-GC rounds keep their hash).
- Effect sizes come from the galaxy definition's `bonuses` table through `BattleSetup.gc`
  (integer per-mille or ticks, so every LAN peer computes the same); the values in 2.5 are the
  openbf layer's defaults. `sensor_array` (enemies on the minimap) is implemented too, so data can
  give it a card.
- Effects: the nine of 2.5. `advanced_blasters` passes `true` to the existing
  `team_bonus_scale` path; `leader` adds a hero unlock rule (120 s); `garrison` once at 20 %;
  `supplies` doubles clips; `energy_boost` x3 stamina; `bacta_tanks` regen; `combat_shielding`
  spawn health; `sabotage` enemy vehicle spawn health; `autoturrets` needs post turret paths
  baked and comes last (a separate packet if the bake work is large).
- Announce: the `team_bonus_<n>` voice lines 5 s after the start, where baked.

### 4.8 AI opponent turns

- Port of 2.7, site-aware: a site's value uses the planet formula with its own values; a body's
  value is its sites' plus its hold bonus; values spread over the era's lanes halving per hop.
  The scored move set is the action set of 4.3: `Move` (with or without a landing), `Land` from
  orbit, `Push` and `Skip`; on a landing the AI picks the target site by weight.
- One strategic AI at every tier by default (the original has one); scaling it by tier is
  decision D21.
- Card picks use hints over site tags (`space`, `vehicles`, ...) instead of mission-name
  patterns, so the AI does not buy useless cards (an R1 idea).
- The AI runs inside `galactic` (headless), on the host only in LAN. Tuning lives in the galaxy
  definition.

### 4.9 Splitscreen and LAN sessions, autosave ownership

- Splitscreen: the host seat picks Galactic Conquest from the Splitscreen list. The sides screen
  lets each seat pick a side (co-op: all on one side; versus: seats on both). The active side's
  seats drive the galaxy screens (lowest seat on that side commands; others watch). Battles are
  played in splitscreen with each seat forced to its side; the GC launch keeps `split_party`
  (unlike `start_campaign`). The host profile owns the save. Saves: the original keeps separate
  splitscreen GC saves (SPLITSCREEN.md, symbols only); openbf keeps one GC save list per owner
  profile, and a splitscreen GC is saved there with its seated profiles recorded and marked
  "splitscreen" in the list (decision D22).
- LAN: the host picks Galactic Conquest as the session type (FEATURE_SET "Host (P1) sessions").
  - Content: at GC start the host builds the session `Galaxy` from
    `ContentManifest::intersect` over every seated peer (maps, games, active mods), as
    LAN_MULTIPLAYER 4.2 requires for every offered map. A host with BF1 and a peer without it
    gives a galaxy with no Bespin, Rhen Var or BF1 sites. A peer that joins or rejoins later
    without a site's map is benched for battles on that site ("you do not have <map>; you join the
    next round") and watches the galaxy screens as usual; the galaxy is not changed for it. A
    saved LAN GC resumed with peers that lack content uses the same bench rule; sites whose map
    the host itself lacks go dormant (4.10).
  - The host runs `galactic` and is the only authority. Each side has one commander (default:
    its lowest-numbered human); commanders send closed `GcAction` requests in `Msg::Request`
    (4 KiB cap, ample for one action), which the host validates and applies. Others watch with
    their own camera and selection.
  - Transport: the frozen `Galaxy` goes once, at GC start and to each joiner, as a `Gc::Galaxy`
    envelope inside the lobby payload (`HostCommand::SetLobby`), identified by its digest and
    split into numbered chunks if it would not fit beside the lobby DTO under `MAX_LOBBY`
    (64 KiB). After every applied action the host sends only the mutable state (`GcState`
    without the galaxy; whole, never deltas) as a `Gc::State { galaxy_digest, .. }` envelope.
    Adding the envelope to the lobby DTO is a lobby encoding change and is part of the LAN soak
    static-digest re-pin.
  - A battle is an ordinary `LoadRound` with `RoundSetup` extended by the GC fields (cards,
    units, forced teams, bonus parameters, tier); the static digest of the LAN soak is re-pinned,
    as for earlier DTO changes. The lockstep sim gives every peer the same winner; the host
    applies it.
  - After a battle: each local player's post-match stats pages and, in LAN, the "waiting for
    players" ready check (FEATURE_SET post-match results) come first, then the GC result screen.
    Every profile's career stats and awards save as for any round.
  - Optional turn timer (off by default); card picks for both sides can happen at once.
  - A leaving peer's seats fall back to the AI for the rest of the battle and the GC continues;
    the host leaving ends the session.
  - As built (claude/lan-gc, December 8, 2026; `game/src/netplay/gc.rs`,
    `main/windowed/lan_gc.rs`, `main/windowed/front/galactic.rs`):
    - Screens: the host picks Galactic Conquest in the lobby (its button, or Select / Tab) and
      uses the single-player setup screens; the sides screen lists every seat, guests' further
      players included, and each guest moves only its own seats. Guests join the galaxy screens
      when the sides screen opens and leave them only by leaving the game.
    - Seam: `GcSession` has a driver (local, LAN host, LAN guest). The screens issue the same
      `GcAction`s; the host checks the sender's machine holds the commander seat (the lowest
      slot on the acting side, or on the card's side for a card pick) and applies them; a guest
      queues them as `GcRequest::GcAction`. Watchers see "Waiting for <name>" with their action
      inputs disabled; on a machine with several players only the commander's pad, keyboard
      and mouse drive, through the same per-seat path as splitscreen, and the others open a
      view-only GC menu (4.13). AI sides play on the host, between frames, never while it reads a battle result.
    - Transport: every lobby state carries one envelope (`GcEnvelope`): phase, seats, a state
      number, the mutable state with its log cut to the last 32 entries (the whole log's counts
      beside it), the card picks, the last result (numbered) and at most one galaxy chunk.
      Chunks are 8 KiB of the compressed galaxy, at most 256, each held 0.15 s (longer than the
      lobby's 100 ms coalescing) and rotated over what each guest still lacks; a guest reports
      what it holds (`GcRequest::GcGalaxy`) on change and every second while chunks still come,
      so dropped or coalesced states and late joiners recover. Guests take chunks in any order
      and refuse oversized or out-of-range chunks and a total over the cap before
      decompressing (8 MiB cap). Tests keep a long campaign on the largest galaxy (stock plus
      141 mod bodies) plus a full lobby under `MAX_LOBBY`. The wire change raised the LAN
      protocol to 13; the round's encoding, and so the static digest, did not change.
    - Battles: both commanders pick at once (the AI for AI sides), then the host launches an
      ordinary `LoadRound` with `RoundSetup::gc`; teams come only from each seat's side. LAN
      battles keep single player's metagame pause rules and bonus announcements. After the
      stats pages and the ready check everyone returns to the galaxy on the result screen; the
      host applied the outcome when its own end screens closed.
    - Saves: the host autosaves a `lan_` save (sides `LanCommander`, seated names recorded) after
      every change, listed with a [LAN] badge; loading it on a LAN host reopens the sides
      screen with each name's side. A guest keeps one fork copy per host and campaign
      (`lan_<host>_<campaign>`) in its own save list, its own side local and the rest AI.
    - Leaving: a guest's seats leave the campaign and its side's command passes to the next
      human on that side, or to the AI (in a battle, the net core's bot takes the slot). The
      host leaving Galactic Conquest returns everyone to the lobby; the host ending the session
      ends it for everyone, guests keeping their fork copies.
- Autosave ownership (SPECS_AND_DEFERRED open item 8): recommended **hybrid**. The host writes
  the authoritative save. Every peer stores each snapshot as a read-only copy marked with its
  origin, which it can later continue solo as a new GC (a fork, never merged back). This matches
  the BF1 and community precedents and costs a few kilobytes per turn. (Decision D11.)
- Plan alignment: LAN_MULTIPLAYER.md section 11 lists "Galactic Conquest in multiplayer" as later
  work; when this plan is approved, that entry is updated to point here (not changed by this
  draft).

### 4.10 Mods: adding sites and planets by data

Hook, in order of precedence [D]:
1. **Explicit GC overlay**: a `galactic.ron` beside the mod in `openbf_data/mods/<mod>/` (or a
   user overlay under `openbf_data/galactic/overlays/`) declares, per map key, `planet: "tat"`
   (join a body) or a new body (id, name, anchor slot or position, lanes, model, sky world), site
   values, links and tags. Same schema as the openbf layer.
2. **Mod modes or eras on a stock map** (`ModMapSummary.stock_row` set): no new site; the
   existing site gains that era's mission (a custom-era GC can then use it).
3. **Code prefix**: a `legacy_code` whose first three letters name a body (`tat4` -> Tatooine)
   and that is not a stock map code joins that body.
4. **Sound planet**: a single `sound_planets` entry naming a body [H: check the values mods
   carry].
5. Otherwise a **new frontier body** for the mod map, placed at the next free slot (`star08`,
   `star09`, `star11`, `star14`, `star19`, then generated outer-ring positions), linked to its
   two nearest bodies or star nodes, with a stand-in globe. (Decision D12.)

- Custom eras (PR #197): a mod era can host a GC when its two sides are known, from the mod's
  GC overlay, else from the factions of the mod era's own mission files (`ModEraMeta` carries
  only a name and icon, so `era_overrides` cannot supply sides). Every site stays in that GC: a
  site with no `<map>_<mode>_era_<era>.ron` plays the map's default mission with the custom
  era's armies, the same cross-era fallback `pick_index` gives stock eras. This needs a GC path
  that falls back where `pick_for_era` returns `None` today [D; H: that a mod era's army codes
  resolve to rosters outside its own missions]. (Decision D23; if declined, custom eras stay out
  of GC until such a fallback exists.)
- A custom-era GC validates its own graph before it starts: `validate_era` (connectivity and
  the two-lane rule, with each subset of the BF1-only bodies left out) over the lanes that reach
  that era. Those are the `LaneEras::All` lanes plus the overlay's: the stock CW-only and
  GCW-only lanes do not reach a mod era, so a galaxy that is valid for both stock eras can still
  fail for a mod era [D, P1 review]. A failure leaves that era out of GC with a logged reason.
- Custom-era fallbacks where the mod supplies none: fleet class and icon of the GCW sides (the
  overlay can name its own); side names from the faction names; starts by the custom setup's
  random layout; no base, so Base Conquest is not offered.
- Mod GC scenarios: a later importer reads a PC mod's `custom_gc_<n>.lvl` and its shell LVL, runs
  its `init_*`/`start_*` data functions in the restricted `mungefs::lua50` evaluator with a stub
  `this`, and writes an overlay. Replaced screens, AI or bonus ids outside the nine are reported
  as unsupported. One registry of GCs, so mods never clash over slots.
- **Mod removed while a GC is saved**: the save holds the frozen galaxy, so bodies, lanes and
  positions remain. Sites whose map is no longer installed become **dormant**: they keep their
  owner, are drawn hollow, cannot be attacked or picked, give no income and do not count for
  victory. A pending battle on a dormant site is cancelled, the move undone and its cards
  returned. The load screen lists the missing mods. Reinstalling the mod wakes the sites as they
  were (matched by site id). Mods added after a GC started do not enter it (decision D14).
  - A body whose sites are all dormant (a frontier body made for a removed mod) stays a transit
    node under the 4.3 rule; overlay-added lanes and bodies stay as frozen.
  - A dormant base site counts as not taken (4.3).
  - A GC whose era or sides came from a removed mod cannot be played: it is listed as "needs mod
    <name>", opens read-only (galaxy and standings only), and the file is left intact; it plays
    again when the mod is back.

### 4.11 The shell row

- Until the single-player GC phase lands, the row stays grey. A dev-only switch
  (`--galactic-conquest`, not in release builds) enables it for testing, and the shell tests keep
  asserting grey without it.
- When live: enabled when `galactic/galaxy.ron` and `bf2_gal1` are baked (BF2 installed). With
  BF1 only, the row stays grey (decision D10). In the Splitscreen list it goes live with the
  splitscreen phase; in LAN it appears as a session type with the LAN phase.
- The dev switch and the `--gc-battle` flag (P4) are absent from release builds.

### 4.12 Difficulty [D]

- The GC setup screen (scenario or custom setup) picks an openbf tier, Easy to Elite, defaulting
  to the profile's Instant Action tier. In splitscreen and LAN only the host picks it. The tier
  is frozen in `GcState.setup` and passed through `gc_setup` into every battle's `BattleSetup`
  (decision D21 covers changing it mid-GC; default: fixed).
- Each battle is an ordinary round of its map at that tier: the per-map, per-tier tuning, the
  tickets and the several-players bonus apply exactly as in Instant Action or a LAN round with the
  same seats; tiers stay tuned with awards off, and cards and awards are bonuses on top.
- Adaptive difficulty runs as in any round: on in co-op GC battles (humans all on one side), off
  in versus battles (humans on both sides).
- The strategic AI is the same at every tier by default (D21).

### 4.13 Input on the galaxy screens [D, original V `ifs_freeform_main` f30, `fleet`, `focus`]

The original: the left stick picks, among the selected node's lane neighbours, the one whose
screen direction best matches the stick (press past 0.64 deflection, release under 0.1); L1/R1
in the fleet screen cycle fleets, L2 backs out of the planet focus view, Start opens the GC menu,
and the PC fleet screen takes mouse clicks with double-click to move.

openbf bindings (agreed with the D13 sketch before P5):

| Action | Pad | Keyboard | Mouse |
|---|---|---|---|
| Move the cursor between nodes | left stick or d-pad: lane neighbour nearest the direction | arrows / WASD, same rule | hover |
| Select node / open body view | A | Enter / Space | click |
| Cycle own fleets | L1 / R1 | Q / E or Tab | - |
| Move selected fleet | A on a highlighted neighbour | Enter | double-click on the neighbour |
| Body view: move between sites | stick / d-pad up-down (list), left-right (beacon ring) | arrows | hover on list or beacon |
| Attack / land / push | A | Enter | click the action button |
| Purchases (units, cards, fleet) | Y opens the purchase menu | P | click |
| Back / zoom out | B (L2 as in the original) | Esc / Backspace | right-click |
| Zoom | right stick or triggers | + / - | wheel |
| GC menu (save, quit, options) | Start | Esc at the overview | menu button |

- Focus: in splitscreen the galaxy screens are one full-screen view; only the active side's
  commander pad (4.9) navigates and acts; other pads can open a view-only GC menu with Start. In
  versus, focus passes at each turn change. In LAN each peer moves its own cursor and camera;
  only the commander's actions are sent.
- P5 and P6 tests drive a whole turn (select fleet, move, land, card pick) with pad input only,
  and with keyboard only.

### 4.14 Audio and presentation

- Load screen `LOAD\GAL_CON.LVL` while battles load from GC [V, named in 2.2]; baked in P5.
- Music: `gal_music` on the galaxy screens [V bank name]; which cue per era and side, and on
  result, summary and end, is to be read from the shell scripts' music calls [H].
- Voice: `gal_vo` / `gal_vo_slow` turn and event lines (turn start, battle won or lost, planet
  captured, fleet destroyed, victory) [H: line-to-event map from the scripts]; the
  `team_bonus_<n>` card lines 5 s into a battle (2.5) [H: bank holding them].
- End: the `gcwin<side>1` movie where baked [V name], else the end screen alone.
- Splitscreen: the galaxy screens are one view with one listener and one music stream; battles use
  SPLITSCREEN.md's listener and announcer rules unchanged.

### 4.15 Localisation

- From BF2's baked table: the GC screen keys (`ifs.freeform.*`), planet names
  (`planetname.<p>`) and descriptions (`ifs.freeform.planetdesc.<p>`) [V keys in the `focus`
  script].
- From BF1's table: Bespin and Rhen Var names and descriptions, which BF2's GC strings lack
  [H: key names in BF1's tables].
- openbf's own GC strings (ground push, hold bonus, dormant site, "needs mod", the "(BF1)" and
  "(BF2)" source labels, custom-setup options, tier picker) live in openbf's own text table with
  an English fallback [H: the table's location at build time].
- Mod overlays carry `name_key` / `label_key`, falling back to the mod's own text, then to the
  map name.

## 5. Risks

- **Game length.** 34 owned sites (33 ground + Tantive IV) against BF2's 13 planets, one move
  per turn: Total Conquest could take three times the battles. Mitigations: ground pushes, hold bonuses, turn and credit limits in
  every scenario, and the tuning pass driven by headless AI-vs-AI runs. The default victory may
  need to change after measurement.
- **Cross-era battles** on era-locked maps (CW Hoth, GCW Geonosis) use the other era's posts and
  spawn layout with another pair's armies; parity (40/60 to 60/40) is unmeasured there.
- **Galaxy renderer** is the largest new piece (whole-galaxy camera, beams, beacons, picking).
- **Economy** with many sites inflates credits; every value is PROVISIONAL until the tuning pass.
- **Bonuses touch core**: they must stay off and unhashed outside GC, or every golden and the
  sim-hash pin move.
- **Autoturrets** need command-post turret paths that are not baked.
- **Class whitelist on BF1 rosters** needs a role table that does not exist yet.
- **Shell data extraction**: the restricted evaluator may need a function-call entry for the
  init `Setup` functions [H]; the fallback is a constant walk of the bytecode.
- **Copy differences**: copies differ (card costs, one lane); an unknown copy may differ
  again (the Xbox copy differs only in the card order, read at P1). Values that differ come from the openbf layer, an unknown digest only warns,
  and a failed extraction leaves the GC row grey without failing the rebake (4.1).
- **Cross-era space battles** (spa8 in CW, spa3 in GCW) and custom-era fallbacks run missions
  with armies they were not built for; parity unmeasured.
- **Mod placement** by heuristics can put a map on the wrong body; overlays fix it by data.
- **LAN**: snapshot size and frequency are small, but commander hand-off on disconnect and the
  re-pinned static digest need care.

## 6. Phased roadmap

Phases are numbered by their packets (section 7).

| Phase | Packet | Content | Visible? |
|---|---|---|---|
| 1 | P1 | Galaxy schema, openbf layer, non-fatal bake extractor, `galaxy.ron` | no (bake output only) |
| 2 | P2 | `galactic` crate: state model, save format | no |
| 3 | P3 | Rules, victory, economy, AI, headless tests, AI-vs-AI tool | no |
| 4 | P4 | Battle side in `core` and `round_setup`: bonuses, whitelist, forced sides, metagame rules, tier, result | dev flag; edits core and the pause menu, guarded by the hash pin and unchanged-menu tests |
| 5 | P5 | Galaxy renderer, input, GC shell assets | dev flag |
| 6 | P6 | Single-player GC: shell pages, saves, autosave, row live | yes |
| 7 | P7 | Splitscreen GC, then LAN GC with hybrid saves | yes |
| 8 | P8 | Mod sites and bodies, overlays, dormant sites, custom-era GCs; later the PC mod GC importer | yes |
| 9 | - | Economy tuning pass (SPECS item 7, R1 ideas) on AI-vs-AI data and playtests | values only |

Phases 1-3 add no runtime code path a player can reach. Phase 4 touches shared battle code and
is invisible only as long as its acceptance holds (sim-hash pin, goldens, unchanged pause menu
outside GC). Per the release rules, follow-ups (tuning, the mod importer, autoturrets) never
block a release, and one playtest build is made at the end of a batch.

## 7. Build packets

Ordered. P1-P3 are safe to land once approved: no runtime or menu change. P1 adds
`galactic/galaxy.ron` to the `common` bake group's output, so it bumps `common` (8 to 9) and
its card declares `rebake=common`; that is the only existing group whose players rebake, and
it is what makes cached bakes write the galaxy (a `GALAXY_FORMAT` change bumps `common` again).
A separate `galactic` group (its own version, `bake_cache.py` entry and `REBAKE_GROUPS` slot)
can replace this before P6 if a common rebake per format change proves too costly. P4 changes
shared battle code behind a dev flag.
Each lists its files, change and acceptance. Tests run filtered to the packet.

### P1. Galaxy definition: schema, openbf layer, bake

- Files:
  - `engine/crates/manifest/src/galactic.rs` (new; `GalaxyDef` and friends), `manifest/src/lib.rs`
    (module), `manifest/src/tests.rs` (round trip).
  - `engine/crates/bake/src/galactic.rs` (new; extract the stock layer from the BF2 shell's
    `ifs_freeform_init_common/cw/gcw` and `start_*` and `purchase_*` scripts, merge the openbf
    layer, validate, write `galactic/galaxy.ron`), `bake/src/galactic/openbf_layer.rs` (new,
    committed openbf data: bodies, sites, links, era-tagged lanes, space-site bindings, sky
    worlds, bonus parameters, and every rulebook value that differs between copies),
    `bake/src/galactic/tests.rs`, `bake/src/main.rs` or `lib.rs` (subcommand / call).
  - `engine/crates/mungefs/src/lua50/eval.rs` only if the evaluator needs a "call this function
    with a stub table" entry.
  - `engine/crates/launcher/src/pipeline/rebake.rs` and `scripts/rebake.sh` (run after
    `bf2_gal1`, as a non-fatal step: its error is logged, never returned with `?`).
  - `engine/CRATES.md` rows.
- Change: the bake writes `engine/assets_baked/galactic/galaxy.ron`; nothing reads it yet.
- Acceptance:
  - extracted stock tables equal section 2.2 for the player's PS2 copy (13 planets per era, the
    lane pairs, values, bases, starts, missions, space pools, card costs);
  - merged galaxy: 18 bodies, 33 Ground + 1 Orbital + 6 Space sites (40) with BF1 and BF2
    installed, 49 lanes (CW 46, GCW 45), every lane endpoint exists; in each era the graph is
    connected and every body has at least two lanes for every subset of {bes, rhn} left out;
  - base-to-base hop counts per era equal the originals: GCW hot-end 9, CW geo-kam 2;
  - coverage: for each era, every Instant Action catalog map (16 BF1 + 24 BF2) is exactly one
    site, and every space map is reachable in both eras (bound site or pool);
  - every site's `map_key` is in the catalog; a game test (skipped when missions are not
    generated) resolves a mission for every site in both eras through the GC pick (own mission
    or cross-era fallback);
  - PC: a PC LVL-dir source refuses with a logged reason ("unsupported source"), deferred to
    P1b; the Xbox copy gives a galaxy byte-identical to the PS2 one;
  - an unknown shell script that bakes the pinned galaxy warns; a corrupted one leaves the
    rebake succeeding, with no `galactic/` output and a logged reason (4.1);
  - `scripts/cmp_bake.sh` shows only the new `galactic/` output; byte-deterministic on rerun;
  - the export check passes on the new files.
- Open after P1 (each must close before P6 makes the GC row live; P6 checks this list):
  - (a) PC copy: no PC shell has been read, so PC-install players get no galaxy (P1b);
  - (b) the game test resolving a mission for every site in both eras through the GC pick is
    replaced at P1 by a check that each site's default `<key>_con/_ass.ron` exists; the GC-pick
    test lands with P3's `pick_index` use;
  - (c) card costs are not extracted (the stock table keys them by a boolean, which the
    evaluator drops), so the stock check covers names, bonuses, meshes and hints only; costs
    come from the openbf layer for every copy (D6). Extraction needs boolean keys in
    `mungefs::lua50`, evidence only;
  - (d) `scripts/cmp_bake.sh`: the `common` group was scratch-baked against the base commit's
    bake and differs only by `galactic/galaxy.ron` [V, `gc-setup-result.md`]; the full-tree run
    is the landing gate's (`scripts/gates.py` files `galactic/` under `common`, which the card
    declares).

### P1b. PC shell scripts

- Files: `engine/crates/bake/src/galactic.rs` (`Source::PcLvlDir`), the layer's
  `known_sources`, `bake/src/galactic/tests.rs`.
- Change: read a PC install's `shell.lvl` script chunks (check `mungefs::lua50::extract_scripts`
  against the PC chunk layout and bytecode ABI), add its digest to `known_sources`, drop the
  "unsupported source" refusal.
- Acceptance: the PC copy bakes the pinned galaxy byte-identical to the PS2 and Xbox ones (a
  test skipped when no PC copy is present); until this lands a PC install has no GC, and P6
  must not ship the live row to PC-install players without saying so.

### P2. `galactic` crate: state model and save round trip

- Files: `engine/crates/galactic/Cargo.toml`, `src/lib.rs`, `src/galaxy.rs` (runtime `Galaxy`
  from `GalaxyDef` + installed map keys + active mods; leaving out missing sites and empty
  bodies), `src/state.rs`, `src/save.rs`, `src/rng.rs`, `src/tests/{state,save}.rs`;
  `engine/Cargo.toml` (member), `engine/CRATES.md`.
- Change: types and the file format of 4.4; `new_game(galaxy, setup, seed)` for each stock
  scenario and the custom setup (fixed and random layout). The runtime reads `galaxy.ron` with
  `ron` and `manifest::galactic::check_loaded`; a missing file, one that does not parse, another
  `GALAXY_FORMAT` or one that fails validation means "GC unavailable", never a panic.
- Acceptance:
  - for each scenario: new game -> save -> load gives an equal state, and the same state
    encodes to the same bytes in two separate processes (no `HashMap` in any keyed collection);
  - a flipped payload byte is refused by the checksum; another format version is refused; a
    truncated file is refused; a leftover temp file is ignored;
  - a full 18-body galaxy save is under 16 KB; the state carries the tier and the starting mods;
  - a galaxy built with a site's map missing leaves the site out; a save loaded with a map
    missing marks that site dormant, and restores it when the map returns;
  - no `serde(default)` in the crate (grep in the test).

### P3. Headless rules core and AI

- Files: `engine/crates/galactic/src/{rules.rs, economy.rs, battle.rs, victory.rs, ai.rs}`,
  `src/tests/{rules,economy,victory,ai}.rs`, `examples/gc_sim.rs` (AI vs AI over N seeds:
  winner, turns, battles, credit curves).
- Change: `actions(state)`, `apply(state, GcAction)`, `next_battle(state) -> Option<GcBattle>`,
  `apply_outcome(state, GcOutcome)`, `check_victory`, `ai_turn(state)`; battles are resolved by
  the caller (tests use a seeded fake resolver).
- Acceptance:
  - one test per rule, each citing its 2.x source or naming the openbf change: fleet cost
    linear with no cap; unit and card costs from data; three card slots, card used up; `Move`
    with a landing on any enemy site; `Move` without a landing ends the move; `Land` from orbit
    uses the turn's move; space first, ground in the same turn on a win; ground push only along
    site links; lanes filtered by era; space battle map from the body's space site, else the
    six-map pool least recently played; base site becomes out of play; the loser's fleet
    destroyed; income only after planet battles, including hold bonuses; each victory type;
    dormant sites ignored; an all-dormant body is a transit node; a dormant base blocks Base
    Conquest; `pending` set before launch and cleared by the outcome;
  - the AI's scored actions include `Move` with and without landing, `Land`, `Push` and `Skip`;
  - determinism: the same seed gives the same transcript hash on two runs;
  - `gc_sim` over 32 seeds per era finishes every game under each victory type and prints median
    and tail game length (the first input to the tuning pass).

### P4. Battle side: team bonuses, whitelist, forced sides, metagame rules (dev flag)

- Files: `engine/crates/core/src/sim/team_bonus.rs` (new), `core/src/sim/combat.rs` (pass the
  team bonus at 355 and the other callers), `core/src/soldier.rs` (stamina x3, spawn health),
  `core/src/sim/heroes.rs` (leader rule), the reinforcement and vehicle spawn sites,
  `core/src/sim/state/tests.rs` (pin unchanged); `game/src/main.rs` (`BattleSetup.gc`),
  `game/src/main/round_setup.rs` (`gc_setup`), the pause menu in `ui` (Restart hidden, quit
  warning `ifs.pause.warn_quit_meta`), `game/src/main/windowed.rs` (`finish_gc_round`), a dev
  flag `--gc-battle <site> [--gc-card <side>:<card>] [--gc-units ...]` for Instant Action.
- Change: everything in 4.6 and 4.7 except autoturrets (P4b if the turret-path bake is large),
  with effect sizes read from `BattleSetup.gc`, and the tier passed through.
- Acceptance:
  - `--sim-hash 100` pin unchanged; goldens unchanged (no bonus means no new state hashed);
  - a non-GC Instant Action round's pause menu is unchanged (Restart shown, no
    `warn_quit_meta`); the `--gc-battle` flag is absent from release builds;
  - one core test per bonus effect on a small sim, including `sensor_array`, and one test that a
    changed parameter changes the effect;
  - `--gc-battle` runs at the tier it is given;
  - an IA round with `--gc-battle` launches with forced sides and only the owned classes,
    returns the winner, counts a pause-menu quit as a loss, and hides Restart;
  - LAN static digest unchanged (no DTO change yet).

### P5. Galaxy renderer and GC shell assets

- Files: `engine/crates/game/src/main/windowed/front/galaxy.rs` (new, from `front/gal.rs`),
  `render` additions for beams and beacons if needed, `engine/crates/bake/src/shell.rs`
  (`SHELL_TEXTURES` additions), BF1 shell globe bake for Bespin and Rhen Var.
- Change: a `GalaxyView` driven by a `GcState` (overview, body zoom, fleets, lanes, beacons,
  picking), behind the dev switch, from an agreed sketch.
- Acceptance: headless golden screenshots of the overview and a body view for a fixed state;
  picking unit tests (screen point -> body/site); stick-direction tests (direction -> lane
  neighbour, press and release thresholds); a pad-only and a keyboard-only test that move the
  cursor, select a fleet, move it and open a body view; shell texture bake adds only the new
  sheets and the GC load screen.

### P6. Single-player Galactic Conquest

- Files: `engine/crates/ui/src/shell_ps2.rs` (pages, `ShellCommand::GalacticConquest(..)`, row
  enabled when baked), `ui/src/shell_ps2/galactic.rs` (new pages),
  `game/src/main/windowed/front/galactic.rs` (`App::gc_command`), `front.rs` dispatch,
  `front/campaign_saves.rs` reuse for GC saves, the tests that flip
  (`ui/src/shell_ps2/tests.rs:374, 872`, `game/tests/suite/shell_layout.rs:58`).
- Change: the flow of 4.5 with autosave after every turn and battle.
- Acceptance: a scripted shell test plays new GC -> turn -> battle (fake result) -> result ->
  autosave -> quit -> load -> continue -> end screen, with pad input only; the setup's tier
  reaches the battle; post-match stats pages come before the GC result; a real battle on one
  site in a playtest build; with BF1 not installed, Bespin and Rhen Var are absent and the graph
  stays connected.

### P7. Splitscreen and LAN GC

- Files: `game/src/local_seats.rs` (side per seat), the sides page in `ui`, `front/galactic.rs`,
  `game/src/netplay/dto.rs` (`RoundSetup` GC fields), `game/src/netplay/lobby.rs` (the `Gc`
  envelope in the lobby DTO; both changes re-pin the LAN soak static digest),
  `game/src/netplay/` galaxy-once and state envelopes, `GcAction` in `Msg::Request`, galaxy from
  `ContentManifest::intersect`,
  `round_setup.rs` (`battle_setup` accepts GC rounds), GC save copies on peers.
- Change: 4.9.
- Acceptance: splitscreen co-op and versus play a battle with each seat on its side; LAN soak
  with a GC round (host plus one peer) agrees on the result; a peer keeps a copy it can load solo;
  a leaving peer's seats go to the AI; a host with BF1 and a peer without it get a galaxy with no
  Bespin, Rhen Var or BF1 sites, and no battle launches on content the peer lacks; a later joiner
  without a site's map is benched for that battle; a maximum-size galaxy (stock plus 141 mod
  bodies) goes over in chunks under `MAX_LOBBY` and each per-action state fits in one payload.

### P8. Mod sites, overlays and dormant sites

- Files: `engine/crates/galactic/src/mods.rs` (placement rules of 4.10), `extensions/src/mods.rs`
  only if a GC field is needed in the summary, `game/src/mods_runtime.rs` (active mod maps ->
  galaxy input), overlay schema in `manifest/src/galactic.rs`, the load screen's missing-mod list.
- Change: 4.10 except the PC mod GC importer (a later packet).
- Acceptance: tests with fake mod summaries for each placement rule; an overlay moves a map to a
  chosen body; removing a mod from a saved GC makes its sites dormant and reinstalling restores
  them; an all-dormant frontier body stays a transit node; a dormant base blocks Base Conquest;
  a saved GC whose era mod is removed opens read-only as "needs mod <name>", the file unchanged,
  and plays again when the mod returns; a custom-era GC contains every stock site (own era
  mission or the default-mission fallback with the era's armies); a custom era with no base
  offers no Base Conquest and uses the fleet and icon fallbacks.

## 8. What is deliberately different from BF2 (to name in FEATURE_SET when built)

- One galaxy with every BF1 and BF2 map; sites grouped on bodies; space maps bound to bodies;
  era-tagged lanes; ground pushes; hold bonuses.
- Undirected lanes; no 14-fleet cap; no research tier; no starports; Base Conquest selectable;
  victory types in every scenario.
- Cross-era battles where a map lacks the GC's era.
- LAN GC with host authority and hybrid saves (BF2 has none).

## 9. Checks before each build packet

- Re-read the cited lines at the packet's base revision (this plan's line numbers are from
  `1973f5055`).
- Confirm the [H] items the packet depends on, and update this file.

## 10. Sources of the facts (summary)

Section 2 cites its script functions and pcs and the manifest values. PC values are
"checked against the original game (PC)". The BF1 notes were read from Lua 4.0 bytecode with a
throwaway tool; the turn rule "a winning attacker attacks again" was read from bytecode and not
run in an emulator. The community survey rests on public mod pages and one MIT addon.


## 11. Decisions for the maintainer (each with the recommended default)

**Answered 2026-11-30:** D2, D6, D9, D21, D22 and D23 are approved as their defaults. On D6 the
maintainer added the reason: every copy of the game produces the same openbf game, so a player
with any copy can play with anyone else; per-copy values never change openbf's rules. The space
battle rule is confirmed as BF2's: a space battle happens only when two opposing fleets meet
(at a planet or a star node), destroys the loser's fleet, and never counts toward ownership,
income from planets or victory.

- **D1 Cross-era battles.** Era-locked maps play in the other era through the existing
  cross-era fallback, so no map is dropped. Default: yes.
- **D2 New bodies and placement.** Bespin at slot `star01` (lanes hot, star02); Rhen Var at
  `star16` (yav, myg, star15); the Death Star as a station body at GAL1's own `dea` entity in
  place of `star18`; Tantive IV as an orbital site of Tatooine; Kamino a full body in GCW; lanes
  era-tagged so each era keeps its original base distance (4.2). Default: as listed.
- **D3 Globes for Bespin and Rhen Var.** Default: bake the BF1 shell's planet meshes (always
  present when those bodies exist), a tinted stand-in only if that bake fails.
- **D4 Ground pushes along site links.** Default: on.
- **D5 Site economy.** Default: the PROVISIONAL values of 4.3 until the tuning pass; income only
  after planet battles, as in BF2; catch-up income off.
- **D6 Card costs where copies differ.** Default: openbf costs adrenaline 20, reinforcement 20,
  defense_grid 20, bacta 40, supply_cache 40, armor 40, espionage 60, blaster 60, leadership 80,
  from the openbf layer for every copy (evidence: one copy has these, the PC has supply_cache 20
  and defense_grid 40); the tuning pass may change them.
- **D7 Heroes in GC battles.** Default: off unless the side played Leadership (BF2), with the
  hero lock rule.
- **D8 BF2 oddities.** Default: lanes undirected, no fleet cap, research tier dropped,
  starports dropped, Base Conquest selectable, all victory types in every scenario.
- **D9 Space maps.** Default: each of the six is the space site of the body it depicts (spa1
  Yavin 4, spa3 Kashyyyk, spa6 Mygeeto, spa7 Felucia, spa8 Hoth, spa9 Tatooine), used for space
  battles there; space battles elsewhere draw from all six, least recently played first; the
  other era's maps play through the cross-era fallback. Space sites are not owned. Alternative:
  owned space sites (a space battle there changes an owner), which changes BF2's rules.
- **D10 BF1-only installs.** Default: the row stays grey (the galaxy scene and rules data come
  from BF2).
- **D11 Autosave ownership in LAN (open item 8).** Default: hybrid; host-authoritative save, peers
  keep read-only copies they can continue solo as a fork.
- **D12 Mod maps with no declared planet.** Default: auto-placement by the rules of 4.10 (prefix,
  sound planet, else a frontier body), with a setup toggle to leave mod sites out.
- **D13 Galaxy-map look.** Default: the ring-of-beacons sketch in 4.3, agreed before P5 starts.
- **D14 Mods added or removed during a saved GC.** Default: the galaxy is frozen at start; missing
  maps make dormant sites; new mod maps join only new GCs.
- **D15 BF1 ideas.** Default: not built (free bonus for a held planet, home super-weapons); can
  be options later.
- **D16 Save encoder.** Default: the one the v1 profile plan picks; postcard if GC lands first.
- **D17 Where the rules live.** Default: a new `galactic` crate (fast headless tests), not a
  module in `game`.
- **D18 Battle modes per site.** Default: Conquest (Space Assault in space) only; per-site mode
  choice (CTF, Hunt) later.
- **D19 Auto-resolve.** Default: not built; a later option, off by default.
- **D20 LAN commanders and timers.** Default: one commander per side (lowest-numbered human),
  turn timer off.
- **D21 Difficulty.** Default: one tier per GC, picked at setup (host only in split and LAN),
  fixed for the whole GC; the strategic AI the same at every tier. Options: allow a tier change
  from the GC menu between battles; scale the strategic AI (for example its aggression) by tier.
- **D22 Splitscreen GC saves.** Default: one GC save list per owner profile; a splitscreen GC is
  saved under the host profile with its seated profiles recorded and a "splitscreen" marker,
  instead of the original's separate splitscreen saves.
- **D23 Custom-era GCs.** Default: offered, with every stock site played through a new GC
  fallback (the map's default mission with the custom era's armies) where the mod era has no
  mission. Alternative: custom eras stay out of GC until that fallback is built; no GC ever
  leaves maps out.

## 12. Review notes (draft 2)

Review findings of 2026-11-29, each checked against the sources. Accepted (applied above):
- Lanes collapsed GCW Hoth-Endor from 9 to 3 hops, by star02-star20 and by Bespin's star20 lane
  [V: recomputed from the 2.2 tables]. Fixed with era-tagged lanes, Bespin on {hot, star02} only,
  and a P1 pin of base distances per era (4.2).
- Space maps were era-locked pools, so each GC skipped three. Now bound to bodies plus a
  six-map pool, with a P1 coverage test (4.2, D9). (Raised three times; one fix.)
- Custom-era GCs dropped sites. Now a default-mission fallback, raised as D23 (4.10).
- `era_overrides` cannot carry sides (`ModEraMeta` is name and icon) [V]; sides come from the
  overlay or the mod era's mission factions.
- Star-node space battles pass `spa`, not `kas` [V `ifs_freeform_main` f12]; every body,
  including star nodes and new bodies, has a `sky_world` defaulting to `spa`.
- Site counts: 33 ground + 1 orbital (+6 space); the `Star` body kind added; the {bes, rhn, dea}
  subset test reduced to {bes, rhn}, since the Death Star is stock BF2.
- Turn actions: explicit `Land` from orbit, arrival without landing allowed (4.3, P3, 4.8).
- LAN content: galaxy from `ContentManifest::intersect`, bench rule for later joiners, P7 test
  with a peer lacking BF1 (4.9).
- Copies: differing values from the openbf layer for every copy; unknown digest warns; the
  galactic bake step is non-fatal; PC LVL-dir and Xbox reading recorded as [H] (4.1, P1).
- Mod removal: transit rule for all-dormant bodies, read-only "needs mod" for a missing era mod,
  dormant base counts as not taken, custom-era fallbacks for fleet, icon, base and starts
  (4.3, 4.10, P8).
- LAN transport: galaxy once by digest and chunked, mutable state per action, `GcAction` in
  `Msg::Request`, lobby DTO change in the re-pin, size test (4.9, P7).
- Byte determinism: `BTreeMap` or sorted `Vec` for every keyed collection; two-process test
  (4.1, P2).
- Phase and packet numbering aligned; P4 acceptance checks the non-GC pause menu and that the
  dev flags are absent from release builds (6, P4).
- Public text: decompiler line and function citations moved into private blocks; D6 reworded as
  an openbf rulebook choice with copy values as evidence.
- Difficulty (4.12, D21), input (4.13), audio and presentation (4.14), localisation (4.15),
  bonus effect sizes as data (4.1, 4.7), plan alignment with LAN_MULTIPLAYER, SPLITSCREEN and
  the post-match flow (4.9, D22).

Rejected or narrowed, with the reason:
- "On load or rejoin, sites a peer lacks become dormant": narrowed. Dormancy would change the
  shared galaxy for every player because of one peer; the existing LAN bench rule ("you join the
  next round") is used for that peer instead, and dormancy is kept for content the host lacks.
- "Update LAN_MULTIPLAYER.md section 11 now": deferred until this plan is approved, as the
  finding itself says; noted in 4.9.
- Mentions of a console copy as evidence ("on the PS2, star17 ..."; 2.4 card costs) are kept:
  they state which copy a value came from, not a rulebook choice.
