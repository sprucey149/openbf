# AIM-193: bots aim at the new body points (issue #193) - 2026-11-29

Branch `claude/aim-193`.

## What changed
- `core::unit::BoltPrims::aim_points` (unit/body.rs) gives (body, head) in the world, worked out from the prims
  `BoltPrims::hit` tests: the hit posture from `Posture::of` (so it follows the get-down and get-up clips), the
  size from the model's `StanceBody` (or `CollisionRootScale`), and the rider's pose when seated.
  - Body: the stance capsule's old middle (0.95 / 0.8 / 0.275 m) by hit posture, times the body's scale, at the
    feet's point. If that point is not inside the torso or body prim (Yoda standing: in his head), the torso
    centre is used instead. A seated rider gets his drawn torso.
  - Head: the head prim's centre. This is used only for the issue #182 "only the head shows" case.
- `Sim::aim_points(&Unit)` (sim/hero_bodies.rs) gets the unit's live prims, including a seated rider's pose. A
  droideka is aimed at its centre, or at its nearest sphere if the centre is outside all of them. Its head point
  is halfway up its highest sphere, so the issue #182 second sight ray still reaches a droideka whose middle is
  behind low cover (it went to the capsule top before; it now lies on a sphere). The spheres are walked without
  a per-call allocation, since this runs in every scan sight test. The one-player gate rows did not move. A rider with
  no body to hit keeps the old capsule points.
- Call sites: `gunner_foot::seen_aim_sighted` (aim point on foot and from seats), the grenade/lob error base, the
  vehicle gunner's on-target centre (`ai/gunner.rs`), and `perception::sight_point` (the sight ray shared by the
  aim, the trigger's wall test and the scan).
- Accuracy, spread, error radius, skill and difficulty are unchanged. Only the point moved.

## The original
BF1's soldier target point is slot +0x5c, the table at 0x586350: feet + 1.4 / 0.6 / 0.2 by posture
(`re-soldier-ai.md` 18.5). I checked this against the original game: BF2 also
takes a per-class, per-stance target-point offset in the soldier's frame (PC 0x004f2cc0). The PS2 table values
for BF2 are not confirmed here. BF2's error vector never points below the aim point (17.2 step 4). I tried 1.4 m
first: a Normal bot's hit rate on a still trooper at 8 m fell from over 0.5 to 0.36
(`aim_error_scales_misses_with_range`). That is a difficulty retune, not an aim fix. **Deviation:** the
trooper-sized body point keeps the old capsule middle, and only posture and size move it. This is written down
at `unit::body::aim_height`.

## Tests
- New in core `unit::tests` (3 tests):
  - `a_bots_aim_points_lie_inside_the_hit_area_in_every_posture_and_size` checks 11 size classes (trooper, Vader,
    BF1 Ewok, Jawa, Yoda, Wookiee, MagnaGuard, battle droid, list scale 0.6 / 1.0 / 1.15) x 3 postures x 3 yaws.
    The body point must be inside the torso or body prim and not the head; the head point must be inside the
    head; a level shot from each of 8 sides must land.
  - `a_bots_body_point_is_the_posture_point_at_the_bodys_size`: a trooper's point is unchanged, a Jawa's is
    scaled, and the old 0.275 m is over a prone Jawa.
  - `a_bots_aim_follows_the_prone_changes_and_the_old_aim_missed`: every frame of the 4 prone changes, 60 frames
    each, for all 11 classes. The old aim missed a trooper during his get-up frames.
- New in core `ai::gunner_foot::tests` (1 test): `a_bot_hits_prone_and_getting_up_targets_on_their_hit_area`. A
  Normal bot fires at a still dummy 8 m away, seed 5, 1800 ticks, about 100 shots each:

  | target | old aim (hits / shots) | new aim |
  |---|---|---|
  | prone Jawa | 24 / 100 (0.24) | 27 / 100 (0.27) |
  | prone trooper | 75 / 100 | 75 / 100 (same point) |
  | trooper 0.5 s into get-up (still lying) | 0 / 100 | 99 / 100 |
  | Jawa 0.5 s into get-up | 0 / 100 | 95 / 100 |

  I measured the old column by switching `Sim::aim_points` back to the capsule points through a temporary
  environment switch, then restored the file.
- Updated 2 existing tests in `gunner_foot/tests.rs` (`aim_offset` and the BF1 error test) so their offsets
  are measured from the new body point.
- Filters: core `ai::` 690 passed (2 ignored), `perception` 37, `droideka` 91, `unit::` 19, `hero_bodies` 4,
  `combat` 34, `lag_comp` 12, all ok.
- game `suite -- aim_hits`: 4 tests fail with "bf1_yav2: no open lane of N m near a post". They fail the same
  way with the old aim restored, so the cause is the local bake (lane search), not this change.

## Gate
`one_player_gate.py` was re-pinned with `--update`. This sim change is deliberate:
- bf1_hot1 moves from tick 810 and bf2_uta1 from tick 780.
- bf2_spa1, the deaths and spawns (5 / 5 each) and the LAN soak did not move. The soak passed: 1559 ticks, 4312
  hash checks, static digest 524ccf69f1e4a6ca, no mismatch or desync.
- A rerun after the re-pin matches every row. The reason is recorded in the script's re-pin header.

## Left
- The proxy hand (`ai::proxy::hand`) still aims at the capsule centre plus its own offset. It copies a player's
  aim and was calibrated that way, so I did not touch it.
- Fat rays (`Sim::fat_point`) and the human acquisition point (`Unit::aim_point`) still use the stance table.
  Neither is a bot aim.
- The prone Jawa's hit rate is still low, because the box is small against the error radius. That is a
  difficulty question for #171, not an aim-point one.
