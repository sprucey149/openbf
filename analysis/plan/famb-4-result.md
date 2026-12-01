# FAMB-4 result: the lavender dome is drawn (2026-11-29)

Card FAMB-4 of `analysis/plan/FAMBAA.md` (issue #174). Branch `claude/famb-4`, base private main `d1f205055`
(FAMB-3 landed). This change is render only. The sim and its digests do not move.

## Short RE (the shape-1 branch)

The full reading, with line citations, is in `analysis/re-fambaa-shield.md` section 6.1. In summary:
- **Mesh** (`FUN_003879a8`, second branch). It is built once from the record:
  - 33 columns round the full turn, 2 pi / 32 apart, by 10 rows;
  - row r sits at elevation (r - 1) pi / 16, so the first row is one step below the fambaa's origin and the last
    is the crown;
  - the vertices lie on the 60 / 30 / 60 ellipsoid, with the ellipsoid's normals;
  - U = column / 8, which wraps the sheet four times round the dome;
  - V = 1 + 0.08 x wobble(angle) - r / 9, and 0 on the crown. The wobble is a fixed sum of four cosines, so the
    lower edge is ragged.
- **Grow and shrink** (`FUN_0037c390`): the grow runs from 0 to 1 over `TurnOnTime` (10 s) and back to 0 over
  `TurnOffTime` (2 s). Then the effect is removed.
- **Draw** (`FUN_00388ee8`):
  - The mesh is never scaled. A texture matrix shifts the coordinates by (frac(age x 0.1), 1 - grow), with V
    clamped. Because `fambaa_shield2` ends in a bright band and then a clear row, the dome appears at the crown
    first. Its bright edge sweeps down to the ground over the 10 s, and back up over the 2 s off.
  - Blend: Cs x As + Cd, depth tested.
  - The sheet and the shared `specular` table are bound, with `Color` and `SpecularColor`.
  - There is no inside test on this shape.
- **Key 0.8**: none of the three functions reads it. It stays unread.

## What changed

- `game/src/viewer/fambaa_dome.rs` (new, beside `viewer/droidekas.rs`):
  - the mesh (`dome_grid`), the wobble, the grow (`dome_grow`) and the sheet shift;
  - `dome_draws` draws two additive passes: the scrolled sheet in `Color`, then the specular table in
    `SpecularColor`, faded with the grow;
  - `DomeVisual::follow` reads `Sim::dome()` and keeps its own on/off clock. A dome first seen up turned on at
    tick 1, so the match-start grow plays. A lost feed with the shield fambaa standing shrinks it over 2 s. A dead
    shield fambaa takes it at once, as in the sim (OURS). Nothing is written back to the sim;
  - the sheet is uploaded with V clamped.
- `game/src/fx/shield.rs` and `fx.rs`: `Fx::submit_walk` appends the dome for each view's camera, beside the
  ordnance shells. Splitscreen therefore draws it per view, and a map without fambaas returns at once.
- PROVISIONAL constants, each with `trace:` or `measure:`:
  - `DOME_UV_UNIT` = 2048: the unpack scale of the texture words;
  - `DOME_DRAW_INSIDE` = false (review fix): the original has no inside test as read, but drawn from inside the
    shell blows the sky out to white (`in30`), and cp1, the defenders' home post and spawn, is 45.6 m from the
    shield fambaa, inside the dome. It stays off until the original's `dome_in30` frame is recaptured and compared.
    `DomeLook::inside` carries it, so the GPU test still draws the inside case;
  - `DOME_SPEC_POWER`: the droideka's value. Material kind 0xd was not read.
- `analysis/re-fambaa-shield.md` section 6.1: the reading above.

## Tests (filtered by name)

- `scripts/gpu_tests.sh --game-lib --include-ignored fambaa_dome` (`--test-threads=1`): 6 passed, 2 of them GPU:
  - `the_dome_draws_lavender_over_the_background_and_nothing_when_down`:
    - seen from 110 m, the dome adds (46, 18, 96) over the background. That is two faces of the sheet's
      (105, 44, 221) at alpha 55, as Cs x As;
    - with the shield down, and at tick 1 (not yet grown), the frame equals the background exactly.
  - `a_droideka_bubble_inside_the_dome_stacks_on_it`: from 30 m inside, with the inside draw turned on in the look,
    a droideka bubble adds over the dome, and the shell is drawn over the sky.
  - Review fix, unit: `a_dome_turned_back_on_grows_again_from_the_crown` (a feed lost, then back, before and after
    the shrink ends: the grow restarts from 0 while the sim's dome is fully up) and
    `the_dome_is_not_drawn_from_inside_by_default`.
  - Unit tests: the mesh against the reading (rows, crown, ellipsoid, U and V, ragged edge), the grow and shrink,
    following the sim (grow from tick 1, a late viewer, shrink on a lost feed, gone on the shield fambaa's death,
    the sim left unchanged), and the sheet shift.
- `cargo test -p game --lib -- fambaa_dome fx::shield nab1_library`: 8 passed, 2 ignored (the GPU pair above). With
  `--include-ignored fambaa_dome` through `scripts/gpu_tests.sh --game-lib`: 8 passed.
- `cargo clippy -p game --lib --tests`: no warning in the touched files. rustfmt clean.

## Acceptance

- **one_player_gate.py, no `--update`: every row matches.** bf1_hot1 702742aaa5212161, bf2_uta1
  bfeaeb0d24de8db7, bf2_spa1 064e247849c498f3, LAN soak 524ccf69f1e4a6ca.
- `bake_versions.py check --base main`: passes. There is no bake change.
- Captures (`--capture-frame`, `--walk-replay` of idle ticks, seed 3, bf1_nab1 GCW Conquest, 1280x720):
  - the shipped bake has no fambaas, so the captures used FAMB-1's overlaid bake;
  - the PNGs are game art and are kept outside the repo, in the session's scratch folder (`famb4/caps`);
  - `out110` (cam 106,-97,-77.8 yaw 90): a translucent purple shell over both fambaas, with a bright, near-white
    ragged rim at the ground;
  - `out75` (cam 71,-98,-68.8 yaw 90, pitch -5): the same view closer;
  - `in30` (cam 26,-102,-77.8 yaw 90, pitch 5), with the inside draw on: from inside, the sky behind the low shell
    goes to white. The shell's lower rows are the sheet's bright band at alpha 0.6-0.8, and they add about +180 to
    a sky pixel. `in30_off`, the same camera with the review fix's default (inside draw off): a normal sky;
  - `in30_cw900` and `in30_cw1800` (CW Conquest): no droideka came into view. The droideka-inside case is only
    the GPU test above (a 4x8 stand-in sheet, no map); the real stacking in-game was never looked at. With the
    inside draw off it does not arise until the inside draw is turned on;
  - `down110` (`OPENBF_DEV_FAMBAA_DESTROY_AT=600`, tick 900): no dome;
  - `out110_grow50` (tick 150): the top half shows, and its bright edge is coming down;
  - `split4` (4-view bench capture, 1920x1080): the dome is drawn in the two views that face it, each from its own
    eye.
- **Comparison with the original game: UNCHECKED.** The original's frames (`dome_out110`, `dome_out75`,
  `dome_in30`) are not on disk and were not recaptured tonight.
- **nab1 frame time, 4-view splitscreen, within 0.2 ms of FAMB-3: NOT MET as measured.**
  - First pass: main `d1f205055` (FAMB-3) against the branch, `OPENBF_BENCH_DETAIL`, 900 warm-up ticks,
    1920x1080, pinned to cores 0-7, 600 frames, three alternating runs each:
    - single view (cam aimed at the dome from 110 m): wall p50 medians 2.02 ms on main, 1.99 ms on the branch.
      Main-thread instructions 9.42 M to 9.79 M a frame;
    - 4 views: wall p50 3.66 / 3.87 / 3.69 ms on main and 4.70 / 3.81 / 4.56 ms on the branch (medians 3.69 and
      4.54). The first note put the gap down to a bimodal GPU wait; that reading was wrong and is withdrawn.
  - Review rerun (same bench, seven interleaved runs per build, load average 2-5 from other jobs): main, the
    branch with the inside draw on (the first build), and the branch with it off (the review fix):

    | build | wall p50 per run (ms) | median | build+submit, 4 views | instr / frame |
    |---|---|---|---|---|
    | main | 3.95 4.04 3.87 3.95 5.57 3.91 3.77 | 3.95 | 1.99 | 26.5 M |
    | inside on | 5.06 4.81 4.73 4.72 4.89 4.28 4.89 | 4.81 | 2.22 | 28.0 M |
    | inside off | 4.63 4.68 3.97 4.95 4.36 4.70 4.89 | 4.68 | 2.18 | 27.2 M |

  - There is no slow mode in either build: the gap is steady, +0.73 ms (inside off) and +0.86 ms (inside on) at
    the median. The inside draw is not its cause.
  - Where it goes: the bench waits for the GPU after each view (`split_frame`, `wait_idle`), and that wait grows
    by about 0.25 ms in every view, including the view about 290 m from the dome. The GPU timestamp sections move by
    only 0.01 ms (bolts+particles 0.014 to 0.022 ms). Build and submit grow by 0.19-0.23 ms over the 4 views. So
    most of the cost is GPU or driver time outside the timed passes, for example the upload of the two
    1728-vertex meshes per view. It is not traced.
  - The window does not wait after each view, so the bench may overstate the cost. That is not shown either.
  - Not done: the per-view allocations in `dome_draws` (the `world` Vec and two 1728-vertex lists per view) could
    be cached per frame. That is CPU-side, and the CPU share is the smaller part.

## Deviations

- The plan's first build had the dome growing from the ground ("the upper half of the ellipsoid ... with the grow /
  shrink"). As read, the mesh starts one row below the origin and never scales: the texture appears from the crown
  down.
- The plan took the droideka's blend for the dome. As read, it is Cs x As + Cd for both, from the dome's own record.
  The droideka's half-colour inside rule does not apply to this shape.
- The specular second pass, its column, and its fade with the grow are guesses (PROVISIONAL with `trace:`). They add
  little: a faint pink sheen near the fambaas.
- The "inside at 30 m with droidekas present" capture is a GPU test frame, not an in-game capture. No droideka came
  into the in-game view.
- The 4-view frame-time acceptance is not met: +0.73 ms at the wall median with the default (see above).
- `DOME_DRAW_INSIDE` defaults to false, against the reading (no inside test), until the original's inside frame
  is compared.
- A dome whose feed is lost and comes back (the pulse blocked for about 1.2 s, then clear) is fully up in the sim
  at once, while the viewer restarts the 10 s grow from the crown. PROVISIONAL: as read, `FUN_0037c390` restarts its
  clock on turn-on, but the path that turns an off dome back on is not traced.

## 2026-11-30: openbf's own shell look (OURS)

Playtest call: the additive sheet and specular passes washed out to white close up, at grazing angles and
looking at the sun through the dome. The dome now keeps the original's mesh, grow and scroll clock but is drawn by
the renderer's energy shell (`render::EnergyDome`, `energy_dome.rs` / `.wgsl`), one draw in a pass of its own
after the blend pass and before the particles:
- premultiplied tint (`Cs + Cd (1 - As)`): it can only move the scene toward its tint, never past it; a small
  emissive term is capped at 0.05;
- per-pixel Fresnel on the ellipsoid normal, opacity 0.04 face on up to a 0.42 cap at grazing angles; from
  outside the far wall counts half, from inside the one wall counts fully;
- soft contact: the scene depth is sampled (read-only depth attachment) and the shell fades in over 2.5 m;
- a drifting hexagon tiling (the original's U scroll as the drift), slowly pulsing lines and a few shimmering
  cells, faded out where cells get too small on screen; a soft grow front that fades as the dome completes.
  The tiling sits on one planar chart of the whole shell, built per vertex by the game (`chart_radius`): polar
  about the crown, growing along a meridian by `(rho / r) ^ 0.35` per metre of shell. From the crown to the
  ground ring, cell size and cell aspect each stay within 15 % (playtest call 2026-11-30: the first triplanar
  lattice stretched and skewed its cells near the ground ring and showed blend seams). An icosahedral
  geodesic tiling was tried and dropped: its continuous per-face map squeezes the 72-degree spherical corners
  to 60 degrees, giving cells 1.25 aspect around each pentagon, including the crown;
- colours from the record: body = `Color` x the sheet's mean colour, lifted toward lavender; rim =
  `SpecularColor` leaning cyan.
The look's numbers are the `DOME_*` constants in `viewer/fambaa_dome.rs`. Frame pricing (`OPENBF_FRAMEAB=base,no:dome`,
1920x1080): about 0.02-0.06 ms on a discrete GPU; on a small desktop iGPU 0.4 ms with the dome in view from outside and
0.9 ms with it filling the screen from inside (about 0.25 ms of that is the pass itself). With the one-chart
tiling: 0.3 ms outside and 0.7 ms inside on that iGPU (the triplanar lattice it replaced: 0.4 and 0.9).

## Left

- **Blocker for the playtest build that first ships the fambaa bake:**
  - the 4-view frame-time acceptance (+0.73 ms against a 0.2 ms bound): trace the per-view GPU wait, or measure on
    the window's own frame loop (the lockstep bench) to show the bench overstates it;
  - the inside look: recapture the original's `dome_in30` and compare before turning `DOME_DRAW_INSIDE` on. Two
    unread links feed it: the UV unit and whether the original's VU program culls back faces.
- The ground rim seen from just outside is still bright (`out110`); that waits for the same comparison.
- An in-game capture inside the dome with a droideka in view (a camera at a known droideka position, or a dev
  spawn), once the inside draw is on.
- Recapture the original game's frames (`nab1c_h` in PCSX2) and compare. Until then the look is unchecked.
- Read, when there is time:
  - the VU unpack scale for the texture words;
  - material kind 0xd's specular stage;
  - back-face culling in the original.
- The dome reaches players only once the maintainer's `rebake.sh side classes` puts the fambaa files in the shipped
  bake.
