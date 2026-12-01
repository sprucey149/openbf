# FAMB-3 result: the dome blocks ordnance from outside; the generator keeps it up (2026-11-29)

Card FAMB-3 of `analysis/plan/FAMBAA.md` (issue #174). Branch `claude/famb-3`, base private main `ba8bc1eec`.
The fambaas are now on in every BF1 Naboo Plains battle (`--dev-fambaas` is gone). nab1's digest moves on purpose.
No other map's digest moves.

## What changed

- `core/src/sim/fambaa.rs`: the shield state `FambaaShield` (points, on, clips, shot and pulse clocks) on `Sim`,
  hashed with the fambaas only when there are any. `Sim::tick_fambaa_shield` runs just before the bolts fly and does
  three things in order:
  - the drain: 100000 a second;
  - the generator's pulse, every 3 ticks: a 50 m ray from the bind-pose `hp_fire` along local -z that passes the
    generator's own hull and tests hulls, map bodies (ORDNANCE) and soldiers on foot. A first hit on the shield fambaa
    loads a clip, up to 2;
  - the shot, every 3 ticks while a clip is loaded: it sets the shield to 100000 and puts the dome up.

  At tick 0 the shield is 0 and off with 2 clips, so the dome is up from tick 1. `Sim::dome()` is `None` when there is
  no shield fambaa, when the dome is down, or when the shield fambaa is dead (the dome goes at once, OURS).
  `dome_entry` is the one-way ellipsoid test at (60, 30, 60), plain IEEE arithmetic and `sqrt`. `Sim::damage_dome`
  takes shield points only and emits the new `Event::DomeHit`.
- `Target::Dome(VehicleHandle)`, with arms in:
  - the hashes (`projectile.rs`, `hero_weapon.rs`);
  - `combat.rs`: `is_passed` keys the dome to its fambaa, and the resolve arm takes shield points only and keeps the
    round's impact (`Surface::Shield`) and blast;
  - `mines.rs`, `repair.rs` (no mending, OURS);
  - `beam.rs` (a beam stops at the dome, OURS);
  - `saber_throw.rs` (passes, with a new unit test), `saber/hits.rs`;
  - `guided.rs`, the headless repair log (`y<i>g<g>`), and a headless `dome_hit` line.
- Hooks:
  - `sweep_bolt`: the dome is met by every round that sweep carries (bolts, missiles, shells), so missiles and impact
    shells stop and detonate there with their normal blast;
  - `guided_contact` offers the dome, and `guided_strike` takes the contact damage off the shield;
  - `sweep_sticky`: thrown grenades bounce off the outside as `Surface::Dome` with the ellipsoid normal and do no
    damage ([D] in the RE). A dome contact never sticks, never rests and counts no bounce: the class's rebound on
    the normal, no friction along it, and at least 1 m/s out and 2 m/s down the slope (`DOME_PUSH`, `DOME_SLIDE`,
    PROVISIONAL), so a grenade, detpack or beacon never lies in mid-air on the dome and stays there after it drops.

  Every hook starts with `self.dome()`, which returns at once when there are no fambaas.
- Foot bots (OURS, needs the maintainer's yes):
  - `gunner_foot`: a bot on foot outside an up dome holds its fire and its throw when the line from its eye to the
    target, or its gun's own line out to that range, enters the dome. It reports no fight range, so it walks its route
    as a walled line (#189) does. It also reports `domed`. A charge already drawn is held while the line is domed,
    as through a walled line, so it is never released into the dome.
  - `brain/ground.rs`: a free domed bot with no goal of its own (or already arrived) closes on its enemy. A domed bot
    is not excused from the stall watch (`legacy.rs` likewise).
  - `perception::choose_target`: a foot bot outside ranks a contact behind the dome 1000 below the rest, so it switches
    to a target it can shoot.
  - New counter: `NavStats::dome_held`. Vehicle and flyer bots are unchanged and still shoot the shell.
- Game side:
  - `vehicle_pads.rs` sets the generator's pulse from the baked `hp_fire` node;
  - `fambaa.rs` drops the dev flag and keeps a thread-local `without` for A/B runs;
  - `main.rs` and `headless.rs` drop the flag (the death referee env var stays);
  - `blackbox.rs` has a `dome_hit` row (schema 21) and a unit test;
  - `event_feed.rs` has explicit arms: no hit marker or hit count for a dome hit, no critical mark on the dome.
- `xdet_tests.rs` has two dome scenarios (fire from outside and inside, AI on both sides; the generator down).
- `round_setup.rs` has the nab1 game test, which now checks the pulse ray and its first hit, and a new ignored bench,
  `nab1_dome_bench` (`NAB1_DOME_MODE=hunt` for Hunt).

## Tests (filtered by name)

- `cargo test -p core --lib fambaa`: 32 passed. That is the 23 FAMB-3 tests in `fambaa/dome_tests.rs` plus FAMB-2's
  9. Review fixes added `a_grenade_on_the_crown_slides_off_to_the_ground` (a slow grenade dropped on the crown reaches
  the ground, and nothing is in the air after the shield fambaa dies) and
  `a_foot_bot_outside_holds_a_drawn_charge_at_an_up_dome` (a drawn charge outside is not released into the dome; the
  no-dome control releases). Both fail with their fix reverted. The rocket-blast test now checks that the rocket
  struck on the dome once and that the soldier inside took no direct hit, only the blast.
- `cargo test -p core --lib the_fambaa_dome_does_not_stop`: 1 passed.
- `cargo test -p core --lib -- gunner_foot perception beam saber guided missiles ordnance combat fambaa droideka`:
  391 passed.
- `cargo test -p game --lib -- fambaa commandarmedanimatedbuilding nab1_library blackbox::tests::a_dome event_feed`:
  46 passed.
- `cargo test -p game --bin game nab1_fambaas`: 1 passed, against the shipped bake with FAMB-1's 11 files overlaid.
  The pulse runs from within 0.6 m of (-3.94, -96.85, -58.98) along -z, and its first hit is the shield fambaa.
- `cargo clippy -p core -p game --all-targets`: no warning in the touched files. The new and touched code is
  rustfmt-clean.

## Measurements (this workstation)

- `one_player_gate.py` without `--update`: every row matches (bf1_hot1 702742aaa5212161, bf2_uta1 bfeaeb0d24de8db7,
  bf2_spa1 064e247849c498f3, LAN soak static digest 524ccf69f1e4a6ca).
- `game --static-digest --map all`, main against the branch:
  - shipped bake: identical;
  - shipped bake plus FAMB-1's overlay: only `bf1_nab1 con` and `bf1_nab1 hunt` move.
- BF1 droideka map (bf1_nab2 CW Conquest, seed 3, 3600 ticks, `--sim-trace`): the trace from main and the branch is
  byte-identical (d8b3e5339c941260).
- `game --net-soak --map bf1_nab1` with the fambaas on: 0 mismatches, 0 desyncs, 10198 hash checks, static digests
  equal.
- `scripts/xdet.sh`: PASS. Linux, Windows (Proton 11 wine) and aarch64 each print 430 identical lines with pins passing.
  The dome scenarios are included. See Deviations for the linker shims.
- `bake_versions.py check --base main`: passes. There is no bake change.
- `nab1_dome_bench`, Conquest GCW, 8 seeds x 3 min, final code:
  - foot shots held for the dome: 433 bot-ticks a minute;
  - the dome was up the whole time;
  - shots from foot bots outside that still entered the dome: almost all were misses that flew on past a target
    outside it (per seed 30-690). At a target behind the dome: 0-11 per seed. Short of the target: 0-20 per seed;
  - the longest a foot bot outside, with its target behind the dome, stayed within 1 m of one spot: 8.6 s (seed 3).
    Five seeds are over 5 s. Every such case is a bot in Travel/Leg with zero velocity whose walk point sits about
    0.2 m from it, on nab1's south approach around (-30, -139), (29, -128) and (15, -136). Several of them did not see
    their target, so they were not holding fire for the dome. None was in a fight or hold.
  - With the fambaas off, counted where the dome would stand, bots stand and fight for up to 14.6 s.
- Hunt nab1 read (8 seeds x 3 min, no retune; this run was before the close-on-when-idle change):
  - with the fambaas: CIS won 2, Gungans won 2, 4 undecided;
  - without: CIS won 4, Gungans won 3, 1 undecided;
  - foot shots held: 790 bot-ticks a minute.

  It goes in the test-build checklist as the parity watch.

## Deviations

- Lobbed rounds: the bounce lives in the thrown-grenade sweep. A gravity bolt in `fly_shells` is always a shell
  (`Bolt::shaped` gives gravity to `OrdKind::Shell` only), so no lobbed round reaches `fly_shells`.
- Beams stop at the dome (the plan's OURS rule). `a_piercing_beam_counts_dome_and_fambaa_once` shows one share on the
  dome, no fambaa damage, and the `is_passed` keying both ways.
- The pulse-ray coordinate check against the bake is in the nab1 game test. The core test with that name checks the
  ray, the pass of the generator's own hull and the first hit on a synthetic pair.
- The plan's "advances along its route to the target" is built as:
  - the bot walks its own route (the #189 walled-line rule);
  - a straight close-on to the enemy happens only when it has no goal or has arrived.

  A straight steer at the target in every case put bots against ledges on nab1.
- "No bot holds still for more than 5 s" is NOT met: 8.6 s at worst, all in the Leg stall described above. Nothing
  points at the dome rule itself, but it is not proven either. This acceptance line is open: the branch is not
  landing-ready until the maintainer waives it or defers it to the Leg-stall nav item below, or that stall is traced
  and fixed.
- XDET needed two local linker shims, kept in the session scratch folder and not committed:
  - Windows: `-lsynchronization` mapped to `-lapi-ms-win-core-synch-l1-2-0`;
  - aarch64: `--fix-cortex-a53-843419` dropped.

  The installed rustc 1.100 adds both flags, and the zig wrappers from `xdet.sh setup` predate it. `WINE` was pointed
  at Proton 11's wine. The failures come from the toolchain, not from this branch (not rerun on main).
- No XL for nab1, as in FAMB-2.

## Left

- The maintainer's yes or no on the foot-bot rule at the playtest. It is one guarded branch in `gunner_foot` plus the
  pick penalty in `perception`.
- The Leg stall on nab1's south approach (a walk point under the bot's feet with no progress): a mover or nav item to
  trace. Blocks landing unless the maintainer waives or defers the 5 s acceptance line.
- Hunt nab1 parity at the test build (read above; no retune).
- FAMB-4: the lavender dome draw, reading `Sim::dome()`.
- The fambaa classes reach the shipped bake only with the maintainer's next `rebake.sh side classes`. Until then the
  shipped bake has no fambaas and nab1 plays as before.
