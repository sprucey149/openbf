# FAMB-2 result: the fambaas stand, take damage, die and leave (2026-11-29)

Card FAMB-2 of `analysis/plan/FAMBAA.md` (issue #174). Behind the dev flag `--dev-fambaas`, off by default.
Branch `claude/famb-2`, base private main `09aa97ece`. Main `af5a07226` (bake, manifest and launcher changes only, no
`core` or `game` source) was merged after the checks below; `cargo check -p game --all-targets` and
`bake_versions.py check --base main` pass after the merge.

## What changed

- `core/src/sim/fambaa.rs` (new): `Sim::add_fambaa(role, spec)` stands a fambaa as a `VehicleKind::Turret` vehicle with
  zero seats, `team = home_team = owner`, `neutral_when_empty` false, no `spawn_pad`, HealthType building.
  `Sim::fambaas` records each one's role, spawn, handle and death tick; it is hashed (and fed to the static digest's
  props group) only when it holds a fambaa. `destroy_vehicle` records the death tick; nothing else changes on that path,
  so the death is the ordinary one with the class's `ExplosionName` as authored (none, FAMB-1's reading).
- Left out of: cutter repair (`repair.rs`, OURS decision 5), and the auto-turret, BF2 self-pilot and space pilot threat
  lists (`turrets.rs`, `self_turrets.rs`, `pilot_threats.rs`). `ai/fix.rs` already skips the Turret kind; rebuild never
  sees it (it is no `BuildingTurret`); `vehicle_regen` takes only hovers, walkers and flyers.
- `game/src/fambaa.rs` (new): the flag (`set_dev`, a thread-local `with_dev` for tests), the nab1 rule (shield on
  `perma_spawn10`, generator on `perma_spawn13`, which gives way), the owner rule and the feed names.
- `game/src/vehicle_pads.rs`: `vehicle_kind` maps `commandarmedanimatedbuilding` (`vehicle_class::FAMBAA_BASE`) to
  Turret; it stays out of `TURRET_BASES` (comment and unit test). `install_for_battle` (new; `install_for_mission`
  calls it with no attacking team) adds the fambaa classes to the class table, clears `perma_spawn13`'s rows before the
  pads go in, gives the fambaa classes an empty seat ring, and stands the fambaas at the end of the install, dropped to
  the terrain under the pad (within 2 m), owned by cp1's owner as the sim holds it then, else the mission's defenders
  (`attacking_team` 1-based). `mission_side_files` adds `bf1_nab1_h.ron` for `bf1_nab1`.
  `vehicle_class::health_type` defaults the fambaa base to building.
- `main/battle.rs` passes `MissionDef::attacking_team`; `main.rs` takes `--dev-fambaas` anywhere on the command line.
- `fx.rs` `Library::load`: `side_bf1/effects/nab1_h` for `bf1_nab1` only, after every retail layer (sets and texture dirs).
- `event_feed.rs`: a feed line "<killer> destroyed the shield fambaa / the shield generator" in the killer's relation
  colour (OURS, decision 7). The round stats' vehicle count is the ordinary destroy credit; no points, no ticket.
- `minimap.rs`: `vehicle_color` gives a seatless Turret-kind vehicle its owner's plain colour.
- `viewer/vehicles.rs`: a side vehicle with a `ManifestAnimated` record is skinned and loops its idle clip (phase from
  a hash of the slot, not the sim). A destroyed fambaa leaves a presentation ghost at its pose that plays
  `fambaa_death` from the recorded death tick, then is hidden.
- `main/headless.rs`: dev referee `OPENBF_DEV_FAMBAA_DESTROY_AT=<tick>` (with `--walk-replay` and the flag) destroys
  every fambaa after that tick, for captures.

Audit of the Turret-kind branches with zero seats: `seats.rs` (every branch is by seat index or mount: nothing to
enter), `ai/ride.rs` (turrets are skipped by autonomous search; `enter_seat` finds no seat), `ai/man.rs` (`free_seat`
finds none, so no offer), `guns.rs`, `seat_fight.rs`, `seat_assist.rs`, `hero_bodies.rs`, `saber_throw.rs`, `blast.rs`
(all by mount), `combat.rs` (no `instance`, so a plain vehicle surface), `ordnance.rs` (building impact surface),
`minimap.rs` (explicit branch), the announcer's `KIND_TURRET` (by mount), `holo/build.rs` (building turrets only),
`ai/avoid.rs` (any standing hull with soldier layers is a footprint: the fambaa's baked prims qualify while it lives and
leave with it), `pilot_threats.rs` (excluded), `viewer/turret_pose.rs` (no gun: skipped).

## Tests (filtered by name)

- `cargo test -p core --lib fambaa`: 9 passed (the 8 acceptance tests plus `the_fambaas_are_hashed_only_when_present`).
  The repair test has a control: the same spawn as a plain turret is repaired by the same cutter.
- `cargo test -p game --lib -- fambaa commandarmedanimatedbuilding nab1_library`: 6 passed
  (`commandarmedanimatedbuilding_is_turret_kind_but_not_a_building_turret`, `a_fambaa_is_drawn_in_its_owners_plain_colour`,
  `nab1_library_finds_the_fambaa_shield`, `a_fambaa_kill_is_a_feed_line_and_no_point`, two `fambaa::tests`).
- `cargo test -p game --bin game nab1_fambaas`: 1 passed (`nab1_fambaas_stand_in_every_mode`).
- `cargo test -p game --test suite -- vehicle_pads turret_gunner::census fambaa`: 10 passed, 1 failed:
  `vehicle_pads::the_showcase_maps_place_their_droids` fails on `bf2_hot1` (19 health droids against 18). Pre-existing:
  the same test fails the same way on main (af5a07226) against the shipped bake, and on this branch against the shipped
  bake alone (no FAMB-1 overlay).
- `cargo clippy -p core -p game --all-targets`: no warning in the touched files.

The data-gated game tests need `classes/bf1_nab1_h.ron` and `side_bf1/{vehicles,effects}/nab1_h` (FAMB-1's bake). They
were run against the shipped bake with FAMB-1's 11 new files overlaid; on the shipped bake alone they skip.

## Measurements (this workstation)

- `game --static-digest --map all`, flag off: byte-identical to main's 64 lines (FAMB-1's main digest; main since then
  changed no sim code) on the shipped bake and on the overlaid bake. Flag on (overlaid): only `bf1_nab1 con` and
  `bf1_nab1 hunt` move, groups `props` and `vehicles` alone.
- `one_player_gate.py`, no `--update`: every row matches (bf1_hot1 702742aaa5212161, bf2_uta1 bfeaeb0d24de8db7,
  bf2_spa1 064e247849c498f3, LAN soak static digest 524ccf69f1e4a6ca).
- `bake_versions.py check --base main`: passes (no bake change).
- Positions in every mode: shield (-4.002, -107.460, -77.798), generator (-4.0, -107.460, -59.798). Owner: Alliance
  (GCW con), Republic (CW con), `gun` (Hunt), each cp1's owner at the start (Hunt: the defenders).
- Bench, `nab1_fambaa_bench` (ignored test, release): bf1_nab1 GCW Conquest, 8 seeds x 3 min, fambaas off and on.
  Bots on foot within 20 m of a pad sampled every 5 s: off 478 samples, 30 still (moved under 1 m in 5 s); on 550, 41
  still. Stalled deaths: off 0, on 1 (seed 4, 67 m from either pad). Rescues 0 everywhere. Mean tick 0.54-0.66 ms both
  ways. Seed 1 with the fambaas on, run twice: d98fc42f56105eb4 both times.
- Captures (`--capture-frame` / `--capture-series`, `--cam 71,-98,-68.8,90,-5`, about 75 m off): both fambaas idling
  (the head moves between ticks 100 and 200); destroyed at tick 30, the death clip (5 s) plays and both models are gone
  from tick 195 on. PNGs kept outside the repo, in a local scratch folder (game art).

## Deviations

- XL: bf1_nab1 has no XL (XL is BF2 Geonosis, Hoth and Kashyyyk only; the setup refuses it). The test runs
  Conquest at 200 % Team Size as the large-population case instead.
- The ghost is keyed off the death tick the sim records where it emits `VehicleDestroyed` (`Fambaa::died`), not off the
  event stream itself, so a frame that skips ticks still plays the clip at the right time.
- The plan's "stall count near the pads" bench is the ignored test above, not `--bench` (which has no such counter).
- Hunt's pads key no kaadu (the Hunt sides are CIS and Gungans), so `perma_spawn13` has nothing to clear there.

## Left

- FAMB-3: the dome, the generator link, and removing `--dev-fambaas` (nab1's digest then moves deliberately).
- The fambaa classes reach the shipped bake only with the maintainer's next `rebake.sh side classes`.
- `the_showcase_maps_place_their_droids` on `bf2_hot1`: to be checked against main.
