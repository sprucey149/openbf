# Plan: BF1 Naboo Plains' fambaas and their shield dome (issue #174), first build

Status: plan, 2026-11-29. Source revision: private main `1973f5055`. Behaviour reference:
`analysis/re-fambaa-shield.md` (card FAMB; section numbers below are that file's).

Goal: BF1 Naboo Plains (`bf1_nab1`) always has the Gungan shield fambaa and generator fambaa,
with the lavender dome, in every mode it offers, in both eras. In the original game they load only
in the historical "Battle of Naboo" (`nab1c_h`, `NAB1_H.LVL`). openbf puts them in every Naboo
Plains battle.

## Decisions (maintainer defaults, taken as given)

1. **Owner.** The fambaas belong to the side that holds the defenders' home post `cp1` when the
   round starts: the Republic in Clone Wars Conquest, the Alliance in Galactic Civil War Conquest.
   With no posts (Hunt, where nab1's mission is CIS against the Gungans), they belong to the
   defending team, the Gungans: `MissionDef::attacking_team` is 1-based (`game/src/mission.rs`),
   `bf1_nab1_hunt` has `Some(1)` = its first team, `cis`, so the defenders are `gun`, port team
   index 1. The owner is read after the posts' starting owners are in the sim. Ownership is fixed
   for the match: capturing `cp1` later does not change it, and nothing re-teams or decays the
   fambaas (see "Sim: the buildings").
2. **Not mobile command posts in this build.** No spawning at them, no post values, no bleed lock,
   and no spawn-screen entry. Section 5 (the post component, 100/100/100 values, spawn points) is
   left for #82 / card FAMBP.
3. **Every nab1 mode, both eras.** Conquest CW (`bf1_nab1_con_cw`), Conquest GCW (`bf1_nab1_con`),
   its XL variant, and Hunt (`bf1_nab1_hunt`). nab1 has no CTF mission today. The rule keys on the
   map, not the mode, so a future CTF or other mode gets the fambaas without extra work.
4. **The pads, as in the historical layout.** The shield fambaa spawns on `perma_spawn10` and the
   generator on `perma_spawn13`. That pad's Republic and Alliance kaadu (`ClassRepDef` /
   `ClassAllDef`) is dropped, because the historical battle puts the generator there. The other two
   kaadu pads are unchanged.
5. **Never rebuilt.** A destroyed fambaa is gone for the match. This follows the original's
   RespawnTime of 6,000,000 s. The fusion cutter cannot rebuild it, and no regeneration is added.
   OURS: a damaged live fambaa cannot be repaired either (the original leaves repair open, RE 8).
7. **Kill credit (OURS).** Destroying a fambaa costs no ticket and gives no Hunt points (the
   Jawa rule). It gets a kill-feed line ("destroyed the shield generator" / "the shield fambaa")
   and the destroyer gets the port's ordinary building-turret destroy credit, nothing more: no
   vehicle-kill award progress. A playtest question for the maintainer.
6. **Difficulty is not retuned.** The dome changes nab1's balance: `cp1` stands 45.6 m from the
   shield fambaa, inside the dome. This build does not touch tickets, tiers or bot skill. A nab1
   parity read comes later, from `--session-stats` logs, once the tiers are tuned.

## What exists

| layer | what is there | where |
|---|---|---|
| RE | Full behaviour: pads, classes, ellipsoid, layer masks, one-way test, the shield and repair weapon loop, building death, the effect record. Measurements of the original game: timing and crossings. | `analysis/re-fambaa-shield.md`; `re-turret-ai.md` 4-5 (no AI: `Controllable 0` + `AutoFire 1`) |
| Effect record | `Shield` fx parser with BF1/BF2 keys and shape flag (`Type` "fambaa" = the dome). Already baked for the droideka. | `mungefs/src/shield.rs`, `bake/src/effects.rs` (`shields`), `manifest` `FxShield` |
| Droideka bubble | Sphere shield on the bolt sweep (`Target::Shield`), shield-first damage, the bubble draw (additive passes, depth tested, no depth write) | `core/src/sim/combat.rs` `sweep_bodies` / `sweep_bolt`, `core/src/sim/droidekas.rs`, `game/src/viewer/droidekas.rs`, `analysis/droideka-65.md` |
| Building turrets | `armedbuilding` as `VehicleKind::Turret`: health by HealthType building, fall/wreck, fusion-cutter rebuild, self-piloted seats (BF2) | `core/src/sim/building_turrets.rs`, `core/src/sim/self_turrets.rs`, `game/src/vehicle_class.rs` (`TURRET_BASES`) |
| Pads | Class per team from `Class<Side>` / `Class<Side>Atk/Def`. Neutral and locals rows spawn nothing. nab1 already loads `bf1_gun.ron` for the kaadu. | `game/src/vehicle_pads.rs` (`class_key_team`, `mission_side_files`, `install_for_mission`) |
| Side bakes | `bake vehicle` per side LVL (skinned model, clips, collision). Precedent for a map LVL: `TAT/TAT1.LVL` -> `side_bf1/vehicles/tat1`. Map-level class pull precedent: BF2 `SIDE/TUR.LVL` (`bake/src/side_classes.rs`). | `scripts/rebake.sh` (BF1 side block), `bake/src/vehicle.rs` |
| Animated models | Idle loop, one-shot clip and hide for BF2 animated props, as a pattern for the fambaa's idle and death clips | `core/src/animated_prop.rs`, `bake/src/animated_prop.rs` |
| Missions | `bf1_nab1_con`, `bf1_nab1_con_cw`, `bf1_nab1_hunt`. The Hunt mission already lists `nab_bldg_fambaa_shield` in its class load order but has no class for it. | `engine/missions/`, `scripts/gen_missions.py` |
| Tests that name it | The turret census says the fambaa is "placed nowhere". `turret_rig` leaves the fambaa model whole: 241 soft triangles span two nodes, so it gets no rigid rig. | `game/tests/suite/turret_gunner.rs:154`, `bake/src/turret_rig.rs:16` |

On the discs: `NAB/NAB1_H.LVL` (PS2 and Xbox BF1) has the two `entc`, two `wpnc`, the model
`nab1_walk_fambaa` (+ LOWD), skeleton, `nab_walk_fambaa` clips (`fambaa_idle`, `fambaa_death`),
collision prim `p_collision12`, textures `nab1_fambaa*` and `fambaa_shield2`, and the
`fambaa_shield` fx. `NAB1.LVL` has the two pads (and `FambaSpawnPath`, for #82). The class sounds
`famba_moan`, `famba_hurt` and `famba_death` have no sample in any BF1 sound LVL: by hash, over the
PS2 `SOUND/*.LVL` and the Xbox `Sound/*.lvl` (one hit in `TAT.LVL` for `famba_death` is a hash
coincidence: the clip is not a fambaa sound). They are silent in the original too.

## What is missing, by layer

### Bake
- Nothing from `NAB1_H.LVL` is baked. Missing pieces:
  - The fambaa's skinned model and LOD.
  - Its skeleton, with the `hp_fire` hardpoint. The generator's ray starts there, 10.5 m up.
  - The two clips and the collision prim.
  - The textures, and the class rows for both classes and both weapons, as `classes/bf1_nab1_h.ron`.
  - The `fambaa_shield` fx and its `fambaa_shield2` texture.
  - The `hud_dest_icon` map icon, if no side bake carries it already.
- `bake vehicle`'s base filter does not accept `commandarmedanimatedbuilding` (`bake/src/vehicle.rs`
  `is_vehicle_base`). The classes bake of a whole map LVL would emit every nab1 prop, so it needs a
  class-name filter.
- A copy without `NAB1_H.LVL` must still bake and play nab1, with no fambaas.

### Mission and pad data
- `ClassHisDef` is never resolved (`vehicle_pads.rs` reads only the four faction rows and neutral).
- There is no nab1 rule saying which pads carry fambaas, which team owns them (decision 1), or that
  `perma_spawn13`'s kaadu gives way (decision 4).
- `mission_side_files("bf1", "bf1_nab1")` does not list `bf1_nab1_h.ron`.
- Mission RONs need no change. The rule is per map, so Hunt's stray `nab_bldg_fambaa_shield` load
  entry stays harmless.

### Sim: the buildings
- No `commandarmedanimatedbuilding` in the sim. `vehicle_kind()` (`game/src/vehicle_pads.rs`)
  returns None for it, so today a pad naming it builds nothing. It should be a never-moving
  vehicle of kind Turret with the following:
  - `vehicle_kind` maps the base to `VehicleKind::Turret`; it stays **out of** `TURRET_BASES` on
    purpose (comment + unit test), so `building_turrets` fall / rebuild and the fusion-cutter
    rebuild never see it;
  - no seat any player or bot can take;
  - MaxHealth 10000, HealthType building, so damage is Damage x BuildingScale;
  - dropped to the ground at the pad (-107.14 to -107.46 measured);
  - left out of fix targets (`ai/fix.rs`), repair (decision 5) and bot threat tables.
- **Not a pad vehicle.** An ordinary pad vehicle is spawned empty with `team: None`
  (`neutral_when_empty`, `core/src/vehicle.rs`; `KEEPS_TEAM_BASES` holds only the command
  vehicles and the mine). `tick_vehicle_pads` calls `pad.follow(cp owner)` every tick, and
  `decay_pad_vehicle` kills an empty neutral pad vehicle after `IDLE_OUTSIDE` outside the post's
  region or `IDLE_CLASS_CHANGED` once the post changes hands. `perma_spawn10` / `13` carry
  ControlZone CP1, so a CIS capture of cp1 would decay the fambaas away. The original never
  decays them (RE 2: a self seat is its own pilot). So the two fambaas are installed **once at
  install, as fixed buildings**, the way install already places `TurretDef` building turrets
  before any pad ticks: `neutral_when_empty = false`, `team = home_team = owner`, no
  `spawn_pad`, so `follow`, decay and respawn never reach them. The two pads stay registered for
  their other rows: `perma_spawn10` has no other class; `perma_spawn13`'s kaadu rows are cleared.
- Every `VehicleKind::Turret` branch it now enters is audited with zero seats: `sim/seats.rs`,
  `ai/ride.rs`, `ai/man.rs`, `sim/guns.rs`, `minimap.rs` `turret_color`, the announcer's
  `KIND_TURRET` line, `holo/build.rs`, `ai/avoid.rs`, `sim/pilot_threats.rs`.
- The turret keys are the building classes' TURRET1 (RE 2): PilotType self, Controllable 0,
  AutoFire 1, TurretNodeName hp_fire, WeaponAmmo 2 (shield) / 0 (generator), YawLimits 150 210 on
  the generator only.
- At 0 health (section 5, `FUN_001bfa88` / `FUN_001bfb88`):
  - its turrets stop;
  - the sim takes the ordinary `destroy_vehicle` path: `Event::VehicleDestroyed { class, pos }`,
    the class's `ExplosionName` detonates if the class authors one (read in FAMB-1 and tested
    either way), and the vehicle is removed that tick with its hit bodies and collision. OURS /
    PROVISIONAL: the RE does not separate the collision's exit from the model's;
  - the viewer keeps a **presentation-only ghost** keyed off `VehicleDestroyed { class }` at that
    pose: it plays `fambaa_death` once, then hides. The sim never sees the ghost.
- Nav: the nab1 nav is baked from `NAB1.LVL`, which has no fambaa, so it does not know two large
  bodies stand 18 m apart beside cp1. While a fambaa lives its footprint is an `ai/avoid.rs`
  obstacle; at death the obstacle goes.
- The digest must hash fambaa state only when the map has fambaas. Every other map's hashes and
  the LAN soak's static digest then stay unchanged.

### Sim: the shield body and the ordnance test
- No ellipsoid and no one-way test. Needed:
  - Half-axes (60, 30, 60) at the shield fambaa's origin (ShieldOffset 0).
  - Present only while the shield is on (section 3.4).
  - A segment that starts inside misses.
  - Otherwise only an inward crossing counts (`FUN_0016e030`, section 3.5).
- What meets it (section 3.5: the bolt / missile sweep, the grenade and the beacon sweeps), per
  port flight path. A bolt or missile that stops at the dome **ends there with its normal impact
  and blast** (RE 3.5: it stops and explodes); only the direct hit goes to shield points
  (flags 1), and a stopped rocket's splash still hurts what is inside its radius:
  - `sim/combat.rs` `sweep_bolt`: bolts stop, direct hit to shield points.
  - `sim/missiles.rs` (`chord_hit` / `fly_missiles`): missiles stop and detonate.
  - `sim/guided.rs` (remote-guided rockets): stop and detonate, as missiles.
  - `sim/ordnance.rs` `fly_shells` carries every gravity bolt, not only grenades, so the response
    is chosen by ordnance kind (`weapon/ordnance.rs` `OrdKind`): impact shells (mortar, tank
    shell) stop and detonate like a bolt; lobbed ordnance (`grenade`, `sticky`, `haywire`,
    `beacon`) bounces off the outside without damage. The bounce is [D] in the RE (derived), not
    measured. "Beacon" is the RE's third sweep (`FUN_0027eff8`); in the port it is lobbed
    ordnance, so it takes the grenade rule.
  - Flyer bombs and vehicle shells: whichever of the paths above they use; the builder lists each
    one against the code and names its response in the commit.
  - Its impact effect is BF1's existing `ImpactEffectShield` (`Surface::Shield`, `core/src/impact.rs`).
- What passes:
  - soldiers, vehicles and remote droids;
  - aim, reticle, lock-on and turret rays;
  - AI sight;
  - blast splash and the blast's sight ray;
  - fat rays, saber throws, the Force and mines.
- BF2 beams on a cross-era pair: BF2 has no dome, so the original gives no answer. OURS: a beam stops
  at the dome like a bolt. `trace:` BF2's beam query mask against layer 0x800.
- A new `Target::Dome(VehicleHandle)` (the droideka's `Target::Shield(UnitHandle)` names a unit).
  It is added to every match: `mines.rs`, `repair.rs`, `beam.rs`, `saber_throw.rs` (+ its
  collision tests), `saber/hits.rs`, `combat.rs`, `hero_weapon.rs`, `projectile.rs`, and the
  headless event log (`game/src/main/headless.rs`). `combat.rs` `is_passed` keys the dome to its
  fambaa (`Target::Vehicle(h)`), so a piercing beam treats dome and body as one entity. The
  game-side hit consumers that use wildcards (`blackbox.rs`, `event_feed.rs`, hit markers) get
  explicit dome arms; `blackbox.rs` with a unit test.
- Lockstep: the ellipsoid and pulse-ray math uses the crate's `fmath` helpers only.

### Sim: the generator link and the drop
- The loop (section 4), modelled at its observable rule at the 30 Hz tick, which is also the original game's
  update:
  - The shield weapon holds up to 2 clips. While it has a loaded clip it fires: shield = max =
    100000, and the shield is on.
  - The shield drains 100000 per second.
  - It is off when the shield reaches 0.
  - The generator pulses every 0.1 s.
  - Each pulse casts a fixed 50 m ray from `hp_fire` along its local -z (YawLimits 150-210 centred:
    yaw 180) against the bodies an aim ray sees, **skipping the generator's own body** (the ray
    starts on its back).
  - `hp_fire` is the baked bind-pose node: the presentation idle clip never moves the sim's ray
    origin. Measured: from (-3.94, -96.85, -58.98) along (0, 0, -1), first hit the shield fambaa.
  - If the first hit is the shield fambaa, it gains one clip.
- Tick 0: the shield is 0 and off (finite WeaponAmmo, RE 3.1), the shield weapon holds its 2
  clips, the generator's pulse timer starts at 0. The first shot comes on the first tick, so the
  dome is on from tick 1. The pulse phase is fixed by the round start, never by a random draw.
- Tick order within a tick: drain, then the generator pulse, then the shield weapon's fire tick.
- The original makes no team or type test on the ray (section 4), so a body on the ray takes the
  pulse instead. Derived, not measured: the ray runs level about 10.6 m above the ground (-96.85
  against -107.46), so a soldier or kaadu on the ground cannot cross it. Only a jumper, a flyer or
  a tall body that reaches the ray can starve the shield (it then drops about 1 s later and returns
  within 0.1 s once clear). The build keeps this.
- Generator dead: no pulses, so the shield is off about 1.0 s later (measured +1.001 s) and stays
  off.
- Shield fambaa dead: OURS, the dome goes at once. The RE leaves both readings open: a 1 s decay
  (section 5, "the shield then decays") or removal at the next update (the owner's alive bit in
  `FUN_00293920`). The removal reading is taken. `trace:` `FUN_00225520`'s weapon deactivate
  `FUN_0026dff8`.

### AI awareness
- Original: the AI's sight rays and gathers never test layer 0x800, so bots see and pick targets
  through the dome and their bolts strike it (section 3.5). The original's bots outside keep spending shots
  on the shell.
- No bot targets the fambaa buildings themselves. That is open in the original (section 8 [H]). This
  build keeps them out of the threat table, so only humans and splash damage hurt them.
- Proposed deliberate difference (OURS), foot bots only: bots keep the original's targeting and
  see through the dome. A foot bot whose line of fire to its target enters an up dome from outside
  does not fire; it switches to a target not behind the dome if one is in its pick, and otherwise
  advances along its route to the target. Copying the FFLN hold is not enough: that holder steps
  aside, and a bot on a Tactician position stands still, so it would camp outside holding fire.
  Grenade throws follow the same rule. `measure:` the original's bot shots into the dome per minute
  (`nab1c_h`). This needs the maintainer's yes at the playtest; one guarded branch, easy to turn
  off.
- Vehicle gunners, drivers and flyers (`ai/gunner.rs`, `ai/seat_fight.rs`, `ai/flyer_weapons.rs`:
  AATs, STAPs, fighters on nab1) keep shooting the shell, as the original's bots do. No change.
- Bots never go after the generator in this build. In an all-bot match the dome then lasts the
  whole match. The original gets bots there only through the post role (section 5, 87 % of the CIS's
  goal draws), which is #82.

### HUD and minimap
- Minimap: `MapTexture hud_dest_icon`, `MapScale 3`, in the owner's plain team colour, while the
  fambaa lives. The Turret-kind path (`turret_color`) pales an unmanned turret's colour, so the
  fambaa takes an explicit branch with its own unit test. The vehicle icon path already reads
  MapTexture.
- The aimed-at health readout follows the existing vehicle and building readout. No spawn-screen
  entry (decision 2), and no objective text: the historical scripting stays dropped.

### Audio
- The class sounds have no samples on any BF1 disc (see above), so the fambaa makes no sound, as in
  the original. Bolt impacts on the dome use BF1's `ImpactEffectShield`. Impacts on the building use
  its own surface. Nothing new to bake.

### Render: the fambaas
- Skinned draw of `nab1_walk_fambaa` from the new side bake:
  - `fambaa_idle` loops; its start phase comes from presentation randomness, never the sim's.
  - On the death event, `fambaa_death` plays once and the model is hidden after it.
  - LOD as the other vehicles.
- The model has no rigid rig (`turret_rig`), so the draw takes the skinned vehicle path the kaadu
  uses.

### Render: the lavender dome
- The `fambaa_shield` record: Radius 60, Height 30, texture `fambaa_shield2` scrolled at 0.1,
  `Color` 255 255 255 255 and `SpecularColor` 240 160 255 (lavender). By key hash
  (`mungefs/src/shield.rs`): 0xb28af6f4 = 0.8 (unread in both games), `TurnOnTime` 0x08aab3aa =
  10 s, `TurnOffTime` 0xc8a9e3c6 = 2 s. BF1 stores them one word lower than BF2 (+0x30 / +0x34 /
  +0x38 against +0x34 / +0x38 / +0x3c). So the look is likely a 10 s grow at match start and a 2 s
  shrink, while the sim's dome is gone about 1 s after the feed stops. PROVISIONAL until FAMB-4's
  short RE: the sim dome's on/off and the visual grow / shrink are kept separate.
- The draw is unread [H]: the shape-1 branch of BF1 `FUN_00388ee8`. The droideka bubble uses the
  same function's other branch.
- First build (PROVISIONAL):
  - the upper half of the 60/30/60 ellipsoid;
  - scrolled `fambaa_shield2`;
  - the droideka bubble's additive blend (Cs.As + Cd), depth tested, no depth write;
  - drawn from inside as well, behind a PROVISIONAL constant (a 120 m additive shell around cp1 may
    wash out a defender's view, and it stacks with droideka bubbles);
  - shown while the sim's dome is on, with the grow / shrink as above.
- The three 2026-10-16 frames of the original game (`dome_out110`, `dome_out75`, `dome_in30`) and
  their states are no longer on disk, so the frame comparison stays unchecked until they are
  recaptured.

## Build packets (ordered; each lands on its own)

Tonight: FAMB-1 and FAMB-2. FAMB-3 and FAMB-4 follow. Until FAMB-3 lands the fambaas are spawned
only under the dev flag `--dev-fambaas` (off by default), so no build ships shieldless fambaas and
nab1's default digest does not move. FAMB-3 removes the flag and turns them on.

Standing checks for every packet:
- `scripts/one_player_gate.py` passes **without** `--update`. Its scenarios (bf1_hot1, bf2_uta1,
  bf2_spa1) and the LAN soak's static digest (bf1_tat2) must not move.
- That gate does not cover every map, so each packet also runs `game --static-digest --map all`
  (tick 0, cheap) and diffs it against main. Only nab1's lines may move, and only once the
  fambaas are on.
- Focused tests by name only.
- Land through `scripts/land.py --no-publish`.
- One test build at the end of the batch, not per packet.

### FAMB-1: bake the fambaa from NAB1_H (no gameplay change)
- `bake/src/vehicle.rs`: a separate `is_fambaa_base` predicate used only by the vehicle bake.
  The shared `is_vehicle_base` stays as it is, so `bind_pose.rs` and `hardpoints.rs` output for
  every map of both games is unchanged.
- `bake classes` and `bake vehicle` gain the same class filter: the two fambaa classes, the two
  weapons and their transitive ClassParent chain.
- `scripts/rebake.sh`:
  - `classes` group: `bake classes NAB/NAB1_H.LVL classes/bf1_nab1_h.ron` (filtered);
  - `side` group: `bake vehicle NAB/NAB1_H.LVL side_bf1/vehicles/nab1_h` (filtered) and
    `bake effects NAB/NAB1_H.LVL side_bf1/effects/nab1_h bf1`; the map icon if missing;
  - each line with its own NAB1_H.LVL existence guard and cache key; skipped quietly without it.
- Every BF1 map scans `side_bf1/vehicles/*` in sorted order, and `nab1_h` sorts before `rep`
  (first-wins hardpoints / spheres / vis floors / walker bakes, last-wins vis boxes,
  first-dir-wins textures). Hence the vehicle filter, and a check that no texture in
  `nab1_h/textures` shares a name with another `side_bf1` dir.
- Read and record the classes' `ExplosionName` (FAMB-2 tests it).
- Acceptance:
  - A disc-gated bake test (`fambaa_bake_*`), reading resolved values through `ClassDb`:
    - building classes: MaxHealth 10000; TURRET1 PilotType self, Controllable 0, AutoFire 1,
      TurretNodeName hp_fire, WeaponAmmo 2 (shield) / 0 (generator), YawLimits 150 210 on the
      generator only;
    - weapons: MaxShield 100000, AddShield -100000, ShieldRadius "60 30", RoundsPerClip 1 / 0,
      ShotDelay 0.1, TriggerSingle 0, LockOnRange 50, BuildingAmmo 1;
    - `vehicles.ron` holds exactly the two fambaa classes; clips `fambaa_idle` and
      `fambaa_death`, the `hp_fire` node and the collision prim are present.
  - A mungefs test parsing the real `fambaa_shield` record: Type "fambaa", 60, 30, colours,
    scroll 0.1, 0xb28af6f4 0.8, TurnOnTime 10, TurnOffTime 2.
  - `turret_gunner` census comment and assert updated if the fambaa now shows in a baked db.
  - Bake gate: `scripts/cmp_bake.sh` over the side, classes and maps groups of both games,
    byte-identical except the new files.
  - `game --static-digest --map all` unchanged against main; one-player gate unchanged.

### FAMB-2: the fambaas stand, take damage, die and leave (behind `--dev-fambaas`)
- `core/src/sim/fambaa.rs` (new): the two fixed buildings as above: Turret kind, zero seats,
  `team = home_team = owner`, never neutral, no pad link, HealthType building, 10000 health, no
  rebuild, repair or regeneration. Excluded from `ai/fix.rs`, seat offers and bot threat tables.
  Footprints as `ai/avoid.rs` obstacles while alive. Hashed only when present.
- `game/src/vehicle_pads.rs`:
  - `vehicle_kind` maps `commandarmedanimatedbuilding` to Turret; not in `TURRET_BASES` (comment
    and unit test);
  - a nab1 rule installs the fambaas at `perma_spawn10` / `perma_spawn13` at install, owner =
    cp1's owner after the posts' starting owners are set, or the Hunt defenders (port team index
    from `attacking_team`, 1-based);
  - `perma_spawn13`'s kaadu rows are cleared; `mission_side_files` adds `bf1_nab1_h.ron`.
- `game/src/fx.rs` `Library::load`: for `bf1_nab1` only, a `side_bf1/effects/nab1_h` layer after
  every retail layer (the DLC layer's rule), so retail names and variant caches are unmoved.
- Death: the ordinary `destroy_vehicle` path; the class's ExplosionName as authored; kill credit as
  decision 7. Viewer: skinned fambaa (idle loop, phase from presentation randomness), a
  presentation ghost on `VehicleDestroyed` that plays `fambaa_death` then hides; minimap icon in
  the plain owner colour.
- Every Turret branch listed above checked with zero seats.
- Acceptance:
  - Core tests:
    - `a_fambaa_takes_building_scaled_damage_and_dies_at_zero`;
    - `a_dead_fambaa_never_returns` (no pad respawn, no cutter rebuild over 10 min);
    - `nobody_can_board_a_fambaa`;
    - `a_fambaa_cannot_be_repaired`;
    - `a_fambaa_keeps_team_and_health_after_cp1_falls` (capture cp1 for the other side; team and
      full health unchanged 10 min later);
    - `an_empty_fambaa_takes_no_idle_decay` (10 min);
    - `the_fambaa_blast_matches_its_class` (ExplosionName detonates or not, as authored);
    - `a_fambaa_kill_costs_no_ticket_and_no_hunt_points`.
  - Game tests: `commandarmedanimatedbuilding_is_turret_kind_but_not_a_building_turret`;
    a minimap test for the plain owner colour; `nab1_library_finds_the_fambaa_shield` with
    `bf1_tat2`'s library unchanged.
  - An assets-gated game test, `nab1_fambaas_stand_in_every_mode`, over con, con_cw, hunt and XL
    with the flag on: two buildings within 0.5 m of (-4, -107.46, -77.8) and (-4, -107.46, -59.8);
    owner Republic / Alliance / `gun` (asserted as the Hunt defenders' index); install order puts
    the post owners first; `perma_spawn13` spawns no kaadu, the other kaadu pads unchanged.
  - Flag off: `--static-digest --map all` unchanged against main. Flag on: a short bf1_nab1
    `--bench` at 8 seeds with a stall / stuck count near the pads, and two runs at the same seed
    give the same hash.
  - The one-player gate unchanged.
  - Captures with `--capture-frame`: both fambaas idling from about 75 m, and after both are
    destroyed (scripted damage) with the death clip played and the models gone.

### FAMB-3: the dome blocks ordnance from outside; the generator keeps it up (turns the fambaas on)
- `core/src/sim/fambaa.rs`: the shield state, tick-0 values, tick order and the generator pulse
  ray (bind-pose `hp_fire`, self-excluded), as above.
- The ellipsoid one-way entry test (`fmath` only) and `Target::Dome(VehicleHandle)` with every
  arm, `is_passed`, the headless log and the game-side consumers.
- Hooks per flight path as listed above; a stopped round keeps its impact and blast.
- The foot-bot rule (retarget or advance, never camp); vehicle and flyer bots unchanged.
- Remove `--dev-fambaas`; nab1's digest moves deliberately (say so in the commit; no other map).
- Acceptance (core tests, named):
  - `the_dome_test_is_one_way` (outside to in hits at the surface; inside to out misses; a segment
    wholly inside misses; a graze);
  - `the_shield_is_on_from_tick_one`;
  - `the_shield_is_reset_every_tenth_and_never_falls_under_90000` (450 ticks: on 450 of 450; with
    drain before the shot at 3333.3 per tick and a 3-tick cycle the low is 90000, asserted as
    min >= 89990);
  - `the_shield_drops_about_a_second_after_the_generator_dies` (off within 0.95-1.10 s, still off
    12 s later);
  - `the_pulse_ray_runs_from_hp_fire_and_first_hits_the_shield_fambaa` (from baked hp_fire and the
    pad yaw: about (-3.94, -96.85, -58.98) along -z, first hit the shield fambaa, the generator
    itself skipped);
  - `a_body_on_the_ray_starves_the_shield_and_it_returns_within_a_tenth` (the body placed on the
    ray, about 10.6 m up);
  - `a_bolt_from_75_m_stops_at_the_dome_and_spares_the_fambaa` (health unchanged over 4 s);
  - `a_bolt_from_inside_hits_the_fambaa` (health falls by Damage x BuildingScale per hit);
  - `a_shot_from_inside_leaves_freely`;
  - `a_missile_from_outside_stops_and_detonates_at_the_dome`;
  - `a_rocket_stopped_at_the_dome_hurts_a_soldier_inside_its_blast`;
  - `a_guided_rocket_from_outside_stops_at_the_dome`;
  - `an_impact_shell_from_outside_detonates_at_the_dome`;
  - `a_grenade_bounces_off_the_outside`;
  - `splash_crosses_the_dome`;
  - `soldiers_and_vehicles_pass_through`;
  - `a_piercing_beam_counts_dome_and_fambaa_once`;
  - `the_dome_goes_with_the_shield_fambaa`;
  - `a_foot_bot_outside_does_not_fire_into_an_up_dome_and_does_not_camp`;
  - `a_bot_inside_fires_out`.
- Further checks:
  - `--static-digest --map all`: only nab1 lines move;
  - a short bench-hash comparison on a BF1 map with droidekas against main, so the sweep hooks are
    shown to be no-ops without a dome;
  - `game --net-soak --map bf1_nab1` once, and `scripts/xdet.sh` (the ellipsoid and ray math in
    lockstep across targets);
  - bf1_nab1 con, 8 seeds: foot-bot shots held per minute, and no bot held still holding fire for
    more than 5 s;
  - the one-player gate and the LAN soak's bf1_tat2 digest unchanged;
  - the F9 black box shows dome hits as shield damage (the `blackbox.rs` unit test).

### FAMB-4: the lavender dome is drawn
- Short RE first: the shape-1 branch of BF1 `FUN_00388ee8` (mesh, UVs, scroll, blend, the
  0.8 / TurnOnTime 10 / TurnOffTime 2 keys). The grow and shrink stay PROVISIONAL until it is
  read.
- Then the draw in the viewer beside `viewer/droidekas.rs`, reading the baked `fambaa_shield` record
  and the sim's dome on/off; the visual grow / shrink never feeds the sim. Drawn per view in
  splitscreen. Values not yet read carry PROVISIONAL with `trace:`.
- Acceptance:
  - a GPU test through `scripts/gpu_tests.sh` (`--test-threads=1`): the dome draws lavender over a
    known background and is absent when down;
  - captures at 110 m, 75 m, inside at 30 m (also with droidekas present), and shield down;
  - compared against the original game's frames, or marked unchecked;
  - nab1 frame time on this workstation, single view and 4-view splitscreen, within 0.2 ms of
    FAMB-3's.

Dependencies: FAMB-1 before FAMB-2, FAMB-2 before FAMB-3. FAMB-4 needs FAMB-1's fx bake and the
dome on/off accessor from FAMB-3; it can start against a stub once FAMB-2 lands.

## Risks and open points
- **Balance:** the dome shelters `cp1` and the defenders' spawn area. Attackers must walk in or take
  down the generator. No retune (decision 6).
- **Hunt nab1 is the likeliest parity break:** 8 CIS against 32 Gungan defenders, every CIS bolt
  from outside stops at the dome, and bots never attack the generator. The test build's checklist
  carries a quick Hunt nab1 bench read (no retune) so the maintainer sees it at the playtest.
- Bots never destroy the generator until #82 gives the fambaas a post role.
- Nav: the nav does not know the fambaas; the avoid obstacles cover them while they live. The
  FAMB-2 stall count checks it.
- The inside view of an additive 120 m shell may wash out defenders' screens; FAMB-4 keeps it
  behind a PROVISIONAL constant.
- The original game's frames for FAMB-4 need recapturing.
- Open in the original and kept as named choices: the shield-fambaa death timing (OURS, dome at
  once), collision removed at death (OURS), beams (OURS, stop), repair (OURS, none), kill credit
  (OURS, decision 7), whether bots target the building (not in this build), the pad's spawn-health
  factor (`FUN_002b0238`; not applied, the fambaas are installed, not pad-spawned).

## Critique review (2026-11-29)

Each finding was checked against the code at `1973f5055` and `analysis/re-fambaa-shield.md`.
All 28 were accepted, one with a correction:
- Pad decay and re-teaming (two findings): confirmed. `decay_pad_vehicle` and `pad.follow` reach an
  empty `team: None` pad vehicle; BF1 classes never clear `neutral_when_empty`
  (`self_seats` is BF2-only). Fixed by installing the fambaas as fixed buildings.
- `vehicle_kind` / `TURRET_BASES`, the fx layer, `destroy_vehicle` removing at once, the shared
  `is_vehicle_base` callers, the extra `Target::Shield` matches and `is_passed`, `turret_color`
  paling unmanned turrets, `fly_shells` carrying every gravity bolt, FFLN's step-aside, and the
  side-vehicle sort order: all confirmed in code and folded in above.
- Shield record keys: confirmed against `mungefs/src/shield.rs` and RE 6.
- Gap starvation, missile detonation, beacons, turret-key asserts, the 90000 low, death readings,
  Hunt parity, public text, kill credit (decision 7), the AI fire paths, the all-map digest and
  lockstep checks, ClassParent chain, nav, tick-0 state, scope and the inside view:
  accepted as stated.
- Hunt owner numbering: accepted, with a correction. The finding says "team 1 is gun in that
  file". `attacking_team` is 1-based, so `Some(1)` is `cis` (first team) and the defenders are
  `gun` at port index 1. The plan names the field and numbering and the test asserts it.
- `--static-digest --map all` and `--net-soak --map bf1_nab1` exist (`game/src/main/static_digest.rs`,
  `net_soak.rs`), so the digest and lockstep checks are runnable as written.
