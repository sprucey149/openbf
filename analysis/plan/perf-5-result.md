# PERF-5 result: share eye-independent per-view CPU work in split frames (2026-11-29)

The 2026-11-27 note below this one decided not to build PERF-5 on the bench gate. The maintainer
asked for it anyway, for XL splitscreen on the couch PC. This is that build. All figures here come
from this workstation (i9-13980HX, RTX 4000 Ada laptop GPU). littlemallard was offline, so
**confirmation on the couch PC is still pending**.

## What the call trees showed (step 1)

Profile: main (1973f5055) built with frame pointers, `perf record --call-graph fp`. Scenario: kas2
XL, 4 views, 3840x2160, elite, seed 7, Team Size 200%, AI seats, split UI, pipelined, 30 s after
1500 warm-up ticks. Shares are of the main thread's sampled cycles.

| where | share of main thread |
|---|---|
| `step_world` (sim and per-tick extras) | 38.6% |
| `split::render_views`, all of it | 44.3% |
| - `render_view` for the 4 views (`render_scene`) | 29.2% |
| - building views 1-3 (`split::build_view`) | 15.1% |
| view 0's build (`ReplayFrame::build_view`) | 4.8% |
| `Fx::submit_walk`, all 4 views | 12.2% |
| - `LiveEffect::draws_with_bias` | 10.0% |
| -- evaluating particles (`emitter::Instance::particles`) | 4.1% |
| -- EMITTER child effects, rebuilt in every view | about 2.3% |
| wgpu command encoding at `finish` | 12.0% |
| - `set_bind_group` tracking inside it | 8.2% |
| `render::particles::build` (sort and vertices, all views) | 4.3% |
| copying the particle list in every view (`Cow::to_mut`) | 1.3% |
| `memmove`, all callers | 8.8% (vertex uploads 1.6%, Vec growth 1.5%, sim 2.6%) |
| static list culling and sorting in `render_scene` (boxes, `sort_runs`) | under 1% |
| muzzle points in views 1-3 (`SoldierVisuals::fire_points`) | 1.6% |

Each view draws only about 1,000-1,100 `DrawCmd`s on kas2 XL (waited bench, 4 views: 1063, 1128,
1062 and 1002). So the planned shared base static list and the precomputed static world boxes
would save under 1% of the main thread. They were not built. Each view makes 2,500-2,950 draw
calls, and about 670 of them are particle runs. The texture rebinds are not the waste: a counting
build found 94 repeated binds in 110,000 particle-run binds, and about 30% of the roughly 120
opaque-run binds per view. Encoding cost goes with the number of draw calls, which depends on the
eye. The eye-independent CPU work worth sharing is the effect particles.

### Inside `split::build_view` (views 1-3)

The 15.1% row above is inclusive: it holds views 1-3's share of `Fx::submit_walk`, so the
effects are most of it. A second profile breaks it down. That profile was taken on this branch
(aa92abf02) built with frame pointers, with `perf record --user-callchains --call-graph fp`.
The run was kas2 XL, 4 views, 3840x2160, elite, seed 7, Team Size 200%, AI seats, split UI,
`--bench-lockstep 300` after 1500 warm-up ticks. Shares are of the main thread's samples inside
the frame loop (5,862 samples; load and warm-up are left out). Each sample is counted under
`build_view`'s direct callee.

| part of views 1-3's build | share of main thread | depends on the eye? |
|---|---|---|
| `split::build_view`, all of it | 14.2% | |
| - `Fx::submit_walk` (after this branch's sharing) | 8.5% | the remaining work does: thinning, fade and facing per view |
| - soldier list: `pose_unit` over every unit for `draws`, `weapon_draws`, `cloth_draws` | about 1.0% | partly: it skips the units this view's LOD hides |
| -- skinning palettes (`palette_from_pose`) | 0.24% | no, and already shared: memoized per tick on `UnitVisual::palette`, computed by whichever view first draws the unit |
| - soldier LOD choice (`prepare_view`, `lod::View::choose`) | 0.53% | yes: frustum and distance per view (`soldier_vis/lod.rs:181`) |
| - soldier body list (`body_draws`) | 0.15% | yes: low or full body is this view's LOD choice |
| - weapons, saber hilts and blades, cloth | 0.8% | mostly yes: drawn only for this view's visible units; cloth only at full LOD |
| - muzzle flashes (`flash_fire_points`, `flash_draws_at`) | 0.46% | partly: only soldiers whose flash is up |
| - vehicles (`VehicleVisuals::draws`) | 0.60% | the walker rig palettes in it (`aimed`, `fin_palette`, 0.4%) do not; the CPU skinning they feed is already cached by palette and is not redone per view |
| - `walk_draws` (`target_draws`, `player_body_hidden`) | 0.67% | yes: each local player's own magnet target and own body |
| - point lights (`BoltVis::submit`) | 0.49% | yes: the terrain lights are gathered around the eye |
| - blend in and out, `camera_see_through` | 0.55% | yes: each local player's own view of the blend and their own see-through set |
| - instance list (`view_draws_with_hidden_instances`) | 0.03% | yes: the viewer's own hidden and fallen sets |

So the non-effect part of views 1-3's build is about 5.7% of the main thread. The parts that do
not depend on the eye and are still redone per view are the walker rig palettes (about 0.4%) and
the part of the soldier walk that does not depend on LOD (well under 1%). Together that is under
about 1% of the main thread. Skinning prep (the palettes) is already shared, and building the
instance list costs almost nothing.

## What changed (step 2)

- `game::fx` (`Fx::share_views`): in a split frame every view draws the same live effects at the
  same clock. Each emitter instance's particles are now computed once and kept, and the further
  views reuse them. Only the view's distance thinning, fade and facing are still done per view.
  - A kept list records the thinning level it was computed at. A view at that level or a sparser
    one filters the list (`draw::KEEP` levels are nested, and the order is kept). A view that
    needs a denser level computes it again.
  - EMITTER child effects (`children::build`) are built once per emitter, and each view draws
    them.
  - The key is the exact input. The kept data is reused only when the effect definition (`Arc`
    identity), the clock, the effect frame and the instance's multipliers and offset all match
    bit for bit, and so does a stamp the instance takes anew whenever its bursts change
    (`Instance::inputs`). So stale data cannot be reused, whatever runs between views.
  - The window and the bench set it each frame: on with more than one view, off with one. With
    it off the draws are made as before.
- `split::build_view`: the further views take `flash_fire_points`, the same as view 0, not
  `fire_points`. `flash_draws_at` reads only the points of soldiers whose flash is up. The old
  call posed every soldier on the map in every view.
- `render` (`particles::build_into`): the particle and bolt vertex, run and blur lists are kept
  in the renderer and refilled, with no allocation per view. The leaves, fog cloud and dust go
  into a kept list of their own, so the frame's particle list is no longer copied in every view.
  Runs from the sky build and the world build never merge, as before.
- Bench (`detailed_bench.rs`, bench-only):
  - The waited split bench (`--bench-views`) records each view's build-and-submit instructions
    (`work`).
  - `--bench-pipelined` rows carry `instr` and `draw_instr`.
  - New `--bench-lockstep <n>`: the pipelined run (window path, split UI) for exactly n frames of
    one tick each on a fixed 1/30 s clock. Two builds then draw the same frames, so their
    instruction counts and last-frame `--capture-frame` compare directly.

## Images (step 3)

- `--capture-frame` stills, waited bench, 900 ticks then 4 frames, 3840x2160. kas2 XL and mus1,
  1, 2, 3 and 4 views. main against this branch: **all 8 PNGs byte-identical**, with the same
  final sim hashes. This was done before and after merging main (1973f5055 and 1c9f4ddd5).
- The window's split path (`render_views` with HUDs, AI seats), lockstep, 300 frames, last-frame
  capture. kas2 XL 1, 2, 3 and 4 views; hot1 XL 4 views; mus1 1 and 4 views. **Every PNG is
  byte-identical** to main, with the same tick hashes, before and after the merge.
- `cargo test -p game --test split_capture -- --ignored --test-threads=1`: 3 passed on both
  trees, and **all 68 PNGs are byte-identical** between main and this branch. The 4-view
  1920x1080 capture was looked at.
- A temporary check build, not committed, ran the window path on kas2 XL, mus1 and hot1 XL, 4
  views pipelined, 60 s each. On every effect it compared the shared draws with the unshared
  draws (31 million particle draws), and it compared `flash_fire_points` with `fire_points`
  (40,000 flash draws). Every comparison was equal.

## Tests

- `scripts/one_player_gate.py`: every row matches (lan_soak ok, 1559 ticks, 4312 hash checks).
  Run three times; the last run was after merging main.
- `cargo test --release -p game --lib fx::`: 131 passed, 5 ignored (after the merge too). New:
  `shared_view_particles_draw_as_each_view_alone` draws a rocket trail and the first effect with
  EMITTER children from 4 eyes in a turning order. Over 40 ticks the shared draws equal each
  view's own.
- `cargo test --release -p render --lib particles`: 15 passed (after the merge too). New:
  `building_into_a_reused_frame_matches_separate_builds_joined` checks that a reused frame matches
  two separate builds joined, with no run merged across the sky and world boundary.
- `split_capture`: 3 passed (above). That comparison was made before the merge. The merge
  brought no render, fx or split code, only shell and stats text changes that both sides share.
- clippy on render and game: no new warnings in the touched code. rustfmt clean.

## Measurements (step 4)

**Instructions are the firm reading.** The workstation carried a load average of 15-20 from other
jobs throughout, and wall-clock milliseconds moved by up to 40% between like-for-like runs.

Lockstep, the window's split path with HUDs, 300 frames on the P-cores. Main-thread user-mode
instructions per frame, mean. main (1c9f4ddd5, with the bench patch applied) against this branch
after merging it:

| scenario | draw + submit (all views) | whole frame (tick, UI, draw) |
|---|---|---|
| kas2 XL 4 views | 143.1 M -> 129.5 M (**-9.5%**) | 214.3 M -> 203.2 M (-5.2%) |
| kas2 XL 3 views | 116.3 M -> 105.5 M (-9.3%) | 186.5 M -> 178.5 M (-4.3%) |
| kas2 XL 2 views | 85.5 M -> 78.8 M (-7.7%) | 157.4 M -> 154.2 M (-2.1%) |
| hot1 XL 4 views | 111.6 M -> 103.7 M (-7.1%) | 151.6 M -> 143.7 M (-5.2%) |
| mus1 4 views | 44.9 M -> 43.6 M (-2.8%) | 57.4 M -> 56.1 M (-2.2%) |
| kas2 XL 1 view | 18.01-18.15 M -> 18.14-18.16 M (three runs each: inside main's own spread) | 91.2-91.3 M -> 91.5 M (+0.2%) |
| mus1 1 view | 10.74 M -> 10.77 M (+0.3%) | 18.22 M -> 18.26 M (+0.2%) |

The same table on the tree before the merge (main 1973f5055) gave kas2 XL 4 views 166.2 M to 150.6 M
(-9.4%), hot1 XL 4 views -6.3% and mus1 4 views -2.7%. At 1 view it gave kas2 -0.8% and mus1
+0.1% (three repeats). The merge brought sim changes from main, so the hashes and absolute counts
moved on both sides. Pre-sizing the particle sort list took mus1 at 1 view from +0.5% to +0.1% on
that tree. The waited split bench (kas2 XL 4 views, 40 frames, build and submit of the 4 views,
before the merge) went from 92.4 M to 85.2 M per frame (-7.8%).

Lockstep main-thread CPU, kas2 XL 4 views, p50/p95 ms: main 28.9/32.7 and 21.9/27.9; this branch
22.4/28.1, 22.6/26.5 and 21.5/24.6. That is the direction of the instruction counts, but the
spread is load noise.

Pipelined wall-clock runs, 60 s, alternating main / branch / branch / main, AI seats, split UI.
Frame and main-thread CPU p50/p95 in ms:

| scenario | main | this branch |
|---|---|---|
| kas2 XL 4 views | frame 19.4/33.6, 21.4/31.3; CPU 18.8/32.1, 20.9/30.5 | frame 13.1/23.3, 20.2/27.9; CPU 12.9/22.6, 19.7/26.6 |
| hot1 XL 4 views | frame 13.5/27.4, 21.1/70.0; CPU 13.3/26.8, 20.2/53.8 | frame 9.7/19.2, 18.2/59.9; CPU 9.6/18.3, 17.4/48.4 |
| mus1 4 views | frame 8.4/24.8, 6.3/13.6; CPU 8.2/22.5, 6.2/13.2 | frame 6.1/15.5, 7.2/18.6; CPU 6.1/15.0, 7.0/17.6 |
| kas2 XL 1 view | frame 1.9/14.2, 1.7/15.1; CPU 1.9/12.9, 1.6/13.7 | frame 1.6/10.8, 1.6/20.8; CPU 1.4/10.2, 1.4/19.9 |

This workstation draws kas2 XL 4 views at about 50 fps, so it is not the couch PC's 30 fps
regime, and these rows cannot be read for a vsync step. On littlemallard the bench's kas2 XL
4-view draw lap was about 20 ms (perf-0). If the 9.4% instruction saving carries over as time,
that is about 1.5-2 ms of the main thread. That is an expectation until the couch PC measures
it. The pipelined wall-clock rows above were run before the merge.

## Deviations

- The planned shared base static list and precomputed static world boxes were not built. The
  call trees put static culling under 1% of the main thread on kas2 XL (about 1,000 draws per
  view). The shared work is the effects instead.
- The scope's other candidates, per-object transforms, skinning prep and instance buffers, were
  not built either. The breakdown of `split::build_view` above shows why. Soldier palettes are
  already computed once per tick and shared between views. Walker CPU skinning is cached by
  palette. The instance list costs 0.03% of the main thread. The rest of the per-object work
  follows each view's own LOD choice, its visible set or its local player. What is left that
  does not depend on the eye (walker rig palettes, the part of the soldier walk that does not
  depend on LOD) is under about 1% of the main thread.
- Wall-clock rows are from a heavily loaded workstation. Instruction counts carry the result.
  No run was made on littlemallard.
- The waited bench's `work` instruction column and the lockstep mode were added for this
  measurement. They are bench-only.

## What is left

- littlemallard: pipelined kas2 XL and hot1 XL 4 views and mus1 4 views, alternating binaries.
  Also `--bench-lockstep 300` for instruction counts on the couch PC's CPU.
- The rest of the per-view cost depends on the eye: wgpu encoding (about 2,500 draw calls per
  view, a third of them particle runs), the particle sort and vertices, each effect's draw
  list, and the per-object lists of views 1-3 (see the `split::build_view` breakdown; under about
  1% of the main thread there does not depend on the eye). The next CPU step on XL is still the sim off the main thread (perf-0), not more sharing.

---

# PERF-5 decision: gate not met, not built (2026-11-27)

## Decision

PERF-5 (share eye-independent per-view CPU work in split frames) starts only if per-view CPU work
keeps kas2 XL above the 33.3 ms vsync step, and the expected saving would get it under that step.
The landed packets already have it under the step on the plan's p50 reading, by a clear margin.
So the gate is not met and nothing was built. PERF-0's proposed p95 reading is borderline (see
below) and does not carry the decision.

This is a bench verdict only. The night's kas2 XL 4-view frames averaged about 35 ms (two-tick
frames about 55 ms), and the bench under-reads those by about 12 ms. XL 4-view splitscreen on the
TV is still expected to run at about 30 fps after this batch; nothing here should be read as XL
reaching 40 or 60 fps. The playtest build's frame profile decides the next step (see "What would
reopen it").

Pipelined bench on littlemallard: kas2 XL, 4 views, split UI, AI seats, scale 1.0, 60 s after
1500 warm-up ticks.

| state | frame p50 / p95 ms | main CPU p50 / p95 ms | source |
|---|---|---|---|
| PERF-0b (main before PERF-2) | 31.3 / 35.2 | 30.1 / 33.9 | perf-0-result.md |
| after PERF-2 | 30.2 / 33.9 | 29.2 / 32.9 | perf-2-result.md |
| after PERF-3 (two runs) | 29.3 / 33.0; 29.4 / 33.1 | 28.5 / 32.1; 28.5 / 32.2 | perf-3-result.md |

kas2 XL pipelined has not been re-measured since PERF-4 landed (main 06ef7bdf9/4c1463873).
PERF-4 removed about 1.2 ms of GPU work from a kas2 XL 4-view frame. On PERF-0's coupling (GPU
load costs main-thread CPU time) it should lower these figures slightly, as it did on mus1 (main
CPU p50 13.5 to 12.9 ms, perf-4-result.md); that is an expectation, not a measurement.

The p50 aim (at or under 33.3) was already met at PERF-0b, 2-4 ms clear, and that is what the
decision rests on, together with PERF-0's finding that most of the night's gap is the second tick
and the unexplained 12 ms rather than per-view work. The p95 reading after PERF-3 (33.0 / 33.1)
sits 0.2-0.3 ms under the step, inside the bench's run-to-run drift (about 0.2-0.4 ms between
like-for-like runs: 33.9 in PERF-2 against 34.3 / 34.1 as PERF-3's "before"; 33.3 / 33.4 on
PERF-0's repeat). So p95 is borderline on one instrument, not met.

## Tests and measurements

None. No code changed, so the one-player gate, captures and bench runs were not needed. No new
littlemallard run was made; the figures above are the landed packets' own numbers, all from
before PERF-4. A kas2 XL 4-view pipelined run on current main would confirm the p95 margin, but
the decision does not depend on it.

## What would reopen it

- The playtest build's frame_profile (black-box) records, which exist on main without PERF-1.
  PERF-1 (partial delivery, awaiting sign-off) would add split-frame acquire and busy figures and
  session-log lines; use them if it lands, otherwise read the black-box records alone. PERF-0
  found that the bench under-reads the night by about 12 ms on kas2 two-tick frames. If the
  playtest records show kas2 XL p50 or p95 over 33.3 ms with per-view render work as the cause
  (not the second tick), the gate is met and PERF-5 runs as planned. That means call trees first (memmove callers, top `render_scene` costs, per-view draw
  counts), then a shared base static list, precomputed static world boxes and reused scratch
  Vecs.
- hot1 XL, where most frames are still over 20 ms (p50 23.4 after PERF-2). Its next vsync step
  (16.7 ms) is far off, and the frame cost is not mainly per-view CPU work. Any work there is a
  separate packet with its own target.
- The cheap, image-neutral parts (precomputed static world boxes, reused scratch Vecs) could
  later be a small CPU-tidy packet, with byte-identical captures as its proof. They are not
  built here because the gate does not ask for them.
