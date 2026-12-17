//! Local steering probes under the route: wall sweeps ([`wall_ahead`],
//! [`way_ahead`]), edge `BARR` barriers ([`barrier_ahead`], BNDS), low
//! vehicle hulls (STFAL), steep floors ([`steep_ahead`], STHOP), safe floor
//! ([`floor_ahead`], STFAL) and [`rotate_xz`]. `avoid::pick` chooses the
//! heading from these probes; the sweep mechanism is OURS (see `ai.rs`).
//! Floor/hull evidence: `analysis/re-round-stalls.md` C1, C8.
//!
//! Opening doors (MOUTH2 / DOORS, `analysis/re-bf2-doors.md` 11): a leaf
//! whose door is opening ([`Sim::door_opening`]) is [`StopKind::Door`]
//! when nothing else blocks the way. Avoidance drops its obstacle commitment
//! and walks toward its point; the wall pass holds it until the leaf clears.
//! At the clip's end a leaf still in the way is a wall again. This is OURS
//! in mechanism (the PS2 has no sweep), reproducing its bots' wait at leaves.
//! A steep-floor ray can hit a rolled leaf: a steep face in an opening
//! leaf's box ([`Sim::opening_leaf_over`]) is excluded too, so it cannot
//! outrank the door answer. This exemption applies only while opening.
//!
//! Ramps are tested along their floor ([`ramp_clear`], OFFG). A short steep
//! band is passable when its own slope reaches a floor the stick can hold
//! within `SHORT_BAND_RISE`, with standing clearance throughout
//! ([`short_band`], SKIRT). This matches `Soldier::resolve_ground` carrying
//! a run up Kamino's pod skirt (`analysis/re-soldier-ground.md` 7).
//! TAT1's ramp and BF2 Geonosis's buttress cannot be stood on and stay walls.
//!
//! Measurements and remaining door/jamb cases are in the existing reports
//! under `engine/artifacts/loop/reports/`: `20261012_1729_card_MOUTH2.md`,
//! `20261012_2027_card_DOORS.md`, `20261015_1233_card_SKIRT.md`.
//! The walking tests in steer/tests.rs also cover the stuck-window side-step
//! and the soldier frame used to build the pad.

use super::{
    BARRIER_MARGIN, EDGE_LOOK, HULL_PUSH_MIN, LEDGE_MARGIN, PROBE_DIST, RAMP_MIN_RISE, RAMP_SAMPLE,
    RAMP_SAMPLE_RISE,
};
use crate::collision::Capsule;
use crate::fmath;
use crate::sim::Sim;
use glam::Vec3;

/// Rotate an XZ direction about +Y by `a` radians. Public because a
/// follower's standing point is drawn in its LEADER's frame
/// ([`crate::squad::stand_offset`]) and this is that rotation.
pub fn rotate_xz(v: Vec3, a: f32) -> Vec3 {
    let (sa, ca) = fmath::sin_cos(a);
    Vec3::new(v.x * ca + v.z * sa, 0.0, -v.x * sa + v.z * ca)
}

/// Card STFAL (`analysis/re-round-stalls.md` C1): is there a floor ONE
/// PROBE AHEAD along `dir` no lower than `low`? The ground query
/// ([`Sim::ground_under`]) at `u`'s feet moved [`PROBE_DIST`] along `dir`
/// and up by as much, and at the two points [`LEDGE_MARGIN`] either side of
/// it: the soldier stands on ONE ray under its feet, so a step that keeps
/// the feet a few cm inside a walkway's edge is one tick of drift from the
/// drop (KAM1 seed 1, unit 29: a slide along a wall 0.1 m from the edge, a
/// 4 cm drift, the sea).
///
/// OURS, like the sweep. On BF2 KAM1 the steering's own moves — the slide,
/// the fan, the 5 m side-step, off-line corner points and straight legs
/// across open air — carried units off 5–8 m walkways: 98.6 % of deaths
/// over 8 seeds were the sea under the decks, where the PS2's bots fall
/// 1.6 % of theirs (live RAM, 420 s). A step the steering commits has to
/// keep a floor under it.
pub(super) fn floor_ahead(sim: &Sim, u: &crate::unit::Unit, dir: Vec3, low: f32) -> bool {
    let d = Vec3::new(dir.x, 0.0, dir.z);
    // Asked from a probe's length ABOVE the feet: the ground query starts
    // its ray at feet + `STEP_HEIGHT`, so from the feet a ramp rising more
    // than that in a metre (BF2 DAG1's 35 deg hut ramps, GEO1's) has its
    // floor over the ray's start and reads as no floor at all.
    let at = u.soldier.pos + d * PROBE_DIST + Vec3::Y * PROBE_DIST;
    let side = Vec3::new(-d.z, 0.0, d.x) * LEDGE_MARGIN;
    [at, at + side, at - side]
        .into_iter()
        .all(|p| sim.ground_point_under(p, false) >= low)
}

/// Card STFAL (C8): is the way ahead along `dir` shut, and by what (the
/// wall's normal)? The SWEEP of the stepped capsule first
/// ([`crate::collision::CollisionWorld::wall_sweep`]); when it is clear, the
/// wall pass's own answer against the vehicles' hulls at the probe's end
/// ([`crate::collision::CollisionWorld::push_out_soldier_hulls`], the FULL
/// capsule with the ledge rule) — a push back against `dir` of more than
/// [`HULL_PUSH_MIN`] is a wall too. Hulls only: MEASURED, the same test
/// against the map's own bodies cost BF2 GEO1 and TAN1 finishes (8 → 5 and
/// 8 → 6 of 8 seeds).
///
/// The sweep lifts its capsule by the step, so a low solid whose top is over
/// the step but under the lifted capsule's round bottom — the feet of BF1
/// KAS2's three parked AT-STs, 2 m ahead of the Empire spawn — reads clear,
/// while the pass pushes the unit back off it every tick (20 episodes, a
/// 20,520-tick stuck run at seed 5).
pub(super) fn wall_ahead(
    sim: &Sim,
    u: &crate::unit::Unit,
    cap: &Capsule,
    dir: Vec3,
) -> Option<Vec3> {
    stop_ahead(sim, u, cap, dir)
        .filter(|s| s.kind != StopKind::Door)
        .map(|s| s.normal)
}

/// Which of the steering's tests shut the way ahead ([`Stop`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    /// The sweep of the stepped capsule met a body (and no ramp carries the
    /// unit over it).
    Wall,
    /// A `BARR` barrier at an edge of the level (card BNDS).
    Barrier,
    /// A vehicle's hull at the probe's end (card STFAL).
    Hull,
    /// A floor too steep to climb (card STHOP) — never a face of a leaf of
    /// a door that is opening (card DOORS, [`Sim::opening_leaf_over`]).
    Steep,
    /// No floor one probe ahead (card STFAL) — [`way_ahead`] only.
    Drop,
    /// The sweep met a leaf of a door that is opening (card MOUTH2) and
    /// nothing else shuts the way: no wall ([`wall_ahead`] says open) — the
    /// avoidance walks on at the point and drops what it was going round.
    Door,
}

/// What shut the way ahead: [`wall_ahead`]'s answer with its reason, the
/// sweep's distance and the body it met. The steering reads the normal; the
/// rest is for a diagnostic ([`way_ahead`]).
#[derive(Clone, Copy)]
pub struct Stop<'a> {
    pub kind: StopKind,
    pub normal: Vec3,
    /// Metres to the body along the sweep ([`StopKind::Wall`]); the probe's
    /// length otherwise.
    pub dist: f32,
    /// The map body the sweep met ([`StopKind::Wall`] only).
    pub body: Option<&'a crate::collision::Body>,
}

pub(super) fn stop_ahead<'a>(
    sim: &'a Sim,
    u: &crate::unit::Unit,
    cap: &Capsule,
    dir: Vec3,
) -> Option<Stop<'a>> {
    let stop = |kind, normal| Stop {
        kind,
        normal,
        dist: PROBE_DIST,
        body: None,
    };
    // Card MOUTH2: a leaf of a door that is opening is no wall — the bot
    // walks on at its point and is through when the leaf has slid clear
    // ([`Sim::door_opening`]; the header has the measurement). It is the
    // answer only when none of the other tests shuts the way.
    let mut door = None;
    if let Some((t, n, body)) = sim.collision.wall_sweep_body(cap, dir, PROBE_DIST) {
        let met = |kind| Stop {
            kind,
            normal: n,
            dist: t,
            body: Some(body),
        };
        if sim.door_opening(body) {
            door = Some(met(StopKind::Door));
        // Card OFFG: the sweep is level, the floor may not be. Up a ramp the
        // capsule is asked again along the floor that will carry it.
        } else if !ramp_clear(sim, u, cap, dir) {
            return Some(met(StopKind::Wall));
        }
    }
    if let Some(n) = barrier_ahead(sim, u, dir) {
        return Some(stop(StopKind::Barrier, n));
    }
    let mut end = u.capsule();
    end.base += dir * PROBE_DIST;
    let push = sim.collision.push_out_soldier_hulls(&end);
    if push.dot(dir) < -HULL_PUSH_MIN {
        return Some(stop(StopKind::Hull, push.normalize()));
    }
    // Card DOORS: the steep-floor probe's ray comes down a probe's length
    // ahead, and at a door that is opening it can come down on the leaf
    // (the diagonal edge of BF2 Death Star's blast door is a face at n.y
    // 0.69 over the feet). A face found in the box of an opening leaf is
    // the leaf's, and the leaf is leaving: no steep floor.
    steep_ahead(sim, u, dir)
        .filter(|_| !sim.opening_leaf_over(u.soldier.pos + dir * PROBE_DIST))
        .map(|n| stop(StopKind::Steep, n))
        .or(door)
}

/// A diagnostic, never called by the sim (the playtest black box, card
/// BLKB): what the steering's tests say about a step along `dir` for `u` —
/// the first of [`stop_ahead`]'s that shuts it, else a missing floor no lower
/// than `low` ([`floor_ahead`]), else `None`: the way is open.
pub fn way_ahead<'a>(sim: &'a Sim, u: &crate::unit::Unit, dir: Vec3, low: f32) -> Option<Stop<'a>> {
    let cap = u.capsule().stepped();
    stop_ahead(sim, u, &cap, dir).or_else(|| {
        (!floor_ahead(sim, u, dir, low)).then_some(Stop {
            kind: StopKind::Drop,
            normal: -dir,
            dist: PROBE_DIST,
            body: None,
        })
    })
}

/// Card OFFG: is the probe ahead along `dir` a RAMP the soldier walks up,
/// with nothing standing on it? The floor is sampled every [`RAMP_SAMPLE`]:
/// no sample more than [`RAMP_SAMPLE_RISE`] over the one before it (a 45
/// degree floor rises 0.25 m in 0.25 m; a crate's side is a step, not a
/// ramp) and [`RAMP_MIN_RISE`] or more in all. Then the stepped capsule is
/// swept over each sample's stretch from the height of the floor at its end,
/// so a rail or a wall standing on the slope is still met.
///
/// The wall sweep moves the stepped capsule LEVEL, [`STEP_HEIGHT`] over the
/// feet. A ramp steeper than about 23 degrees rises past that inside the
/// probe and its reach, so from the ramp's foot the sweep meets the slope
/// itself, or whatever stands at its top at kerb height, and calls a wall
/// what the soldier walks up. MEASURED on BF2 Kamino (main 8c34344, 8 seeds),
/// whose bridges end in 32 degree ramps (1.08 m up in 2 m): the sweep
/// answered a wall facing straight back 0.8 m ahead of a bot at the foot,
/// 752 of 985 walks at the bridge from hub 65 to hub 60 turned back there,
/// 12.7 % of all unit time went on legs given up before their hub, the 14
/// worst of them bridges; rounds took 23 minutes at 8.0 kills a minute
/// (PS2 17.3).
///
/// [`STEP_HEIGHT`]: crate::collision::STEP_HEIGHT
fn ramp_clear(sim: &Sim, u: &crate::unit::Unit, cap: &Capsule, dir: Vec3) -> bool {
    const STEPS: usize = (PROBE_DIST / RAMP_SAMPLE) as usize;
    let d = Vec3::new(dir.x, 0.0, dir.z);
    let feet = u.soldier.pos;
    let mut rise = [0.0f32; STEPS];
    let mut y = feet.y;
    for (k, r) in rise.iter_mut().enumerate() {
        let p = feet + d * (RAMP_SAMPLE * (k + 1) as f32);
        let Some(f) = sim.ground_point_hit_under(Vec3::new(p.x, y, p.z), false) else {
            return false;
        };
        if f - y > RAMP_SAMPLE_RISE {
            return false;
        }
        y = f;
        *r = f - feet.y;
    }
    if y - feet.y < RAMP_MIN_RISE {
        return false;
    }
    rise.iter().enumerate().all(|(k, r)| {
        let mut c = *cap;
        c.base += d * (RAMP_SAMPLE * k as f32) + Vec3::Y * *r;
        sim.collision.wall_sweep(&c, dir, RAMP_SAMPLE).is_none()
    })
}

/// Card BNDS: does one probe ahead along `dir` take the unit into a `BARR`
/// barrier that is an EDGE of the playable level — the step goes in at the
/// barrier (grown by [`BARRIER_MARGIN`]), and the ground [`EDGE_LOOK`] on
/// along `dir` is off the level (`Sim::level_at`) or is not there at all?
/// Then the barrier is a wall, with the normal of the side the unit is on.
///
/// The disc bounds the AI's walkable areas with barriers (BF2 Kamino rings
/// every platform's rim rail and lines every bridge with them) and the PS2's
/// walk step never crosses one: `FUN_00250fc8` tests every step and re-aims
/// at the barrier's corner (RE_LOG "Barriers are the PS2's Obstacles"). The
/// port tested only the LEG when it was planned, and its slide, fan and 5 m
/// side-step then carried units over Kamino's rails (26 % of unit-seconds
/// off the graph, 48 lives of 20 s or more off it in four 10-minute rounds).
///
/// OURS (PROVISIONAL), the edge test: most barriers stand where there is a
/// wall anyway, or across a doorway a leg walks through, and taking EVERY
/// barrier as a wall cost BF2 Hoth and both Tatooines most of their rounds
/// (8 seeds: 8/8 → 0/8, 8/8 → 3/8, 8/8 → 2/8) — the port's corner walk is
/// planned once per leg, not re-aimed per step like the PS2's. A barrier
/// with the level's floor on its far side is left to the wall sweep; one
/// with a hull, a drop or the sea behind it is a rim. A unit coming BACK
/// over a rim has the deck ahead of it, so nothing stops it.
fn barrier_ahead(sim: &Sim, u: &crate::unit::Unit, dir: Vec3) -> Option<Vec3> {
    let g = sim.nav.as_ref()?;
    if g.barriers.is_empty() {
        return None;
    }
    let ty = super::route::mover(sim, u).ty;
    let a = glam::Vec2::new(u.soldier.pos.x, u.soldier.pos.z);
    let step = glam::Vec2::new(dir.x, dir.z);
    let b = a + step * PROBE_DIST;
    let reach = PROBE_DIST + BARRIER_MARGIN;
    let mut edge: Option<bool> = None;
    for bar in &g.barriers {
        if !bar.enabled || !bar.stops(ty) {
            continue;
        }
        let d = a - bar.centre;
        // Coarse reject: the PS2 keeps the same bound at +0x8c.
        let far = bar.bound_radius() + reach;
        if d.length_squared() > far * far {
            continue;
        }
        if !bar.crosses_r(a, b, BARRIER_MARGIN) {
            continue;
        }
        // The side of the rectangle the unit stands on; a step along the
        // barrier or out of it is not a step in.
        let (x, y) = (d.dot(bar.axes[0]), d.dot(bar.axes[1]));
        let n = if bar.half.x - x.abs() < bar.half.y - y.abs() {
            bar.axes[0] * x.signum()
        } else {
            bar.axes[1] * y.signum()
        };
        if step.dot(n) > -1e-3 {
            continue;
        }
        // What lies past it, asked once per direction.
        let off = *edge.get_or_insert_with(|| {
            // Asked from as far over the feet as it is ahead of them: ground
            // that RISES past the barrier is still ground (BF2 Geonosis's
            // dunes read as no floor from a metre up, and every barrier on a
            // slope became a wall — 7/8 rounds → 3/8).
            let q = u.soldier.pos + Vec3::new(dir.x, 0.0, dir.z) * EDGE_LOOK;
            sim.ground_point_hit_under(q + Vec3::Y * EDGE_LOOK, false)
                .is_none_or(|f| sim.level_at(Vec3::new(q.x, f, q.z)).is_off())
        });
        if off {
            return Some(Vec3::new(n.x, 0.0, n.y));
        }
        return None;
    }
    None
}

/// Card STHOP: is the floor one probe ahead along `dir` a face the soldier's
/// ground rules will not let him climb — above his feet, rising along `dir`
/// and steeper than the game's control limit
/// ([`crate::soldier::GroundRules::climb_min_ny`])? Then it is a wall for the
/// steering, with the face's horizontal normal.
///
/// The PS2 takes a contact with n.y <= 0.6 as a wall and gives the stick no
/// hold on a floor under n.y 0.7 (BF1 0.75) — analysis/re-soldier-ground.md
/// §1.1, §1.3. The port's wall pass and its sweep call a face a wall only
/// under n.y 0.5 (`WALKABLE_MIN_NY`), and before STHOP the ground clamp
/// walked a soldier up anything flatter. MEASURED with the PS2's rules and no
/// probe: bots pressed on such faces for the rest of a round (TAT1's 55 deg
/// ramp at (-137, 95), 3 of 8 seeds without an outcome; GEO1's buttress at
/// (-72, 268), 2 of 8).
fn steep_ahead(sim: &Sim, u: &crate::unit::Unit, dir: Vec3) -> Option<Vec3> {
    let d = Vec3::new(dir.x, 0.0, dir.z);
    let at = u.soldier.pos + d * PROBE_DIST + Vec3::Y * PROBE_DIST;
    let steep = |(y, n): (f32, Vec3)| {
        let h = Vec3::new(n.x, 0.0, n.z);
        (y > u.soldier.pos.y && n.y < sim.ground_rules.climb_min_ny() && h.dot(d) < 0.0)
            .then(|| h.normalize())
    };
    // ONE ray first (card OBST2): the point is a probe's length over the
    // feet, so the foot's ring of eight more rays ran on every pick over a
    // level floor — 15 % of the whole simulation. The ring is asked only of
    // a face the point itself calls steep: a kerb's bevel has a top the ring
    // finds (card RAIL), and that is no wall.
    steep(sim.ground_point_under_n(at, at.y))?;
    steep(sim.ground_under_n(at, false, at.y)).filter(|&h| !short_band(sim, u, dir, h))
}

/// How high a band [`short_band`] lets the steering walk at: the soldier's
/// body takes 1.5 m of a 48 degree face from a run-up, the PS2's 1.49-1.50
/// (re-soldier-ground.md §7.1), and the test's 0.2 m samples read a band's
/// top up to 0.1 m high. PROVISIONAL (ours, sized on BF2 Kamino's pod skirt).
const SHORT_BAND_RISE: f32 = 1.6;
/// [`short_band`]'s march up the face: samples this far apart, this many
/// (2.4 m: a 1.6 m band at the steepest floor, 53 degrees, is 1.2 m deep).
const SHORT_BAND_STEP: f32 = 0.2;
const SHORT_BAND_SAMPLES: u32 = 12;
/// A floor this far over the feet is the band's top, not the floor before
/// it; a sample this far under the last one is a drop (a ridge).
const SHORT_BAND_SLACK: f32 = 0.3;

/// The band a soldier's run carries him over (card SKIRT; re-soldier-ground.md
/// §7): the steep face [`steep_ahead`] met, of horizontal normal `h`, is no
/// wall when, marching up the face's OWN slope from the probe's point, every
/// floor is one the body stands on (over [`crate::soldier::FLOOR_MIN_NY`]: the soldier keeps
/// his contact and climbs on his momentum) and a floor the stick holds on
/// begins within [`SHORT_BAND_RISE`] over the feet. Up the face's slope, not
/// along `dir`: a bot walking at a point on BF2 Kamino's pod skirt meets the
/// band at a slant, and along its own way the band never ends. A face the
/// soldier cannot stand on (TAT1's ramp at (-137, 95), n.y 0.57; BF2
/// Geonosis's buttress, 0.53) or a ridge that drops away behind its top
/// stays a wall.
fn short_band(sim: &Sim, u: &crate::unit::Unit, dir: Vec3, h: Vec3) -> bool {
    let feet = u.soldier.pos;
    let up = -Vec3::new(h.x, 0.0, h.z).normalize_or_zero();
    let start = feet + Vec3::new(dir.x, 0.0, dir.z) * PROBE_DIST;
    let from_y = feet.y + SHORT_BAND_RISE + 0.5;
    let mut last = f32::NEG_INFINITY;
    for k in 0..=SHORT_BAND_SAMPLES {
        let q = start + up * (k as f32 * SHORT_BAND_STEP);
        let (y, n) = sim.ground_point_under_n(Vec3::new(q.x, from_y, q.z), from_y);
        if y < last - SHORT_BAND_SLACK {
            return false; // a drop: a ridge, not a band with a floor on top
        }
        if n.y >= sim.ground_rules.climb_min_ny() {
            if y > feet.y + SHORT_BAND_SLACK {
                // the band's top, halfway between its last sample and the floor's first
                let top = if last.is_finite() {
                    0.5 * (last + y)
                } else {
                    y
                };
                return top <= feet.y + SHORT_BAND_RISE;
            }
        } else if n.y <= crate::soldier::FLOOR_MIN_NY || y > feet.y + SHORT_BAND_RISE {
            return false;
        }
        last = y;
    }
    false
}

#[cfg(test)]
mod tests;
