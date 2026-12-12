//! The map's edge for every unit (card BNDY, `analysis/re-boundary.md` T1, T2,
//! T3b; BF1 `FUN_00297e60`, BF2 `FUN_00350660`): each update every alive unit,
//! AI and human, on foot or seated, is tested. Outside, a countdown starts at
//! BF1 10 s / BF2 6.5 s and spends the update's `dt` in the same update; the
//! unit dies the update it goes below 0 (BF1 update 300, BF2 update 196,
//! counting the first outside update as 1, measured M2). Back inside it is
//! cleared, so the next excursion starts from the full time.
//!
//! - Outside: the unit's body point (`soldier.pos`; `Sim::carry_riders` has
//!   put a rider's at his vehicle's origin or his turret seat) is outside the
//!   2-D boundary; or he rides a BF2 flyer in flight under human input above
//!   or below the player's fly band (T3b, the flying state only).
//! - The kill: [`DeathCause::Boundary`], no killer, one ticket, no score. A
//!   rider whose vehicle is outside too takes the vehicle with him
//!   (`Sim::destroy_vehicle` with no killer: the rest of the crew die as
//!   `VehicleDestroyed`), as the PS2 kills every entity of the member still
//!   counted outside.
//! - Counted only through the fly band (his body point inside the 2-D
//!   shape), only the craft is counted outside on the PS2: the craft is
//!   destroyed and its crew, the pilot included, die as `VehicleDestroyed`.
//! - The `invincible` cheat spares a player (T1: the kill runs the
//!   invincibility test). His timer is then below 0, and the next update
//!   outside starts it again from the full time (T1: a timer below 0 is set
//!   to the full time), so the warning and the line restart with it, the
//!   line within its play interval. OURS, PROVISIONAL: his vehicle is then not destroyed
//!   either, and a bot whose countdown ends in a vehicle carrying a spared
//!   player dies alone and leaves the vehicle. The PS2's cheat test is per
//!   entity, on the entity's own controller (BF1 `FUN_001bbc98`
//!   B1:64159-64172), so a shared vehicle there is spared only when the
//!   spared player controls it (T8 [H]: which controllable a passenger's
//!   record holds and what a vehicle's controller query returns; trace:
//!   `FUN_00350660`'s kill loop with a bot gunner and a spared driver).
//! - OURS, PROVISIONAL: a rider of a world-animated vehicle (the Kamino
//!   gunships a world animation flies, `Sim::set_vehicle_world_pose`) is not
//!   tested, and neither is the vehicle: their paths leave the map (bf2_kam1
//!   `anim3` ends at (800, 850, -229)), and the flyer timer before card BNDY2
//!   skipped them. The PS2's boundary update has no such exception (T8: only
//!   the outside test and the fly-band flag); whether a member rides a
//!   scripted gunship out on bf2_kam1c is not traced. trace: the kam1c
//!   transports' animation with a rider aboard.
//! - Empty vehicles are not tested; a map with no shapes never counts down
//!   (only the fly band can). A flown remote droid keeps its own countdown
//!   (`Sim::tick_droids`, T2b).
//! - Native sides (tuskens, jawas, ewoks, gungans) are tested like any unit:
//!   BF2 starts every member of teams 1 to 7 (`FUN_0036d340` B2:366643-366648,
//!   `FUN_0036d9f8` B2:367082-367091) and nothing on the way to the boundary
//!   update tests the team (T7).
//! - A guided rocket the unit steers (`Sim::controlled_guided`, spent or not)
//!   is his third entity (T2b: the record's third slot holds the controllable
//!   he took over; for the rocket BF2 `FUN_00346480` hands control through
//!   `FUN_0024c560`, which writes it). It counts outside when its position is
//!   past the 2-D boundary, or, live and steered by a human, above or below
//!   the player's fly band [H: the rocket runs the flyer update that sets the
//!   band flag, not seen at runtime]. While he steers one whose class sets
//!   the short flag (`GuidedClass::short_boundary`), a BF2 countdown starts
//!   at 2.1667 s, whichever entity is outside (T2: the flag is read before
//!   the outside test); one already running keeps its time. When it runs
//!   out the rocket ends (`GuidedEnd::Destroyed`) if it is outside, and the
//!   unit dies only if his body or his vehicle is outside too.
//!   OURS: under BF1 rules (no BF1 guided rocket) the rocket's position is
//!   tested as BF1 tests the third slot, with BF1's 10 s (BF1 has no flag
//!   test). trace: none possible on BF1; revisit if BF1 rules drop award
//!   rockets.
//!   [H] the kill of a rocket and the 2.17 s are not runtime-confirmed
//!   (measure: a live trial steering an award rocket past the edge).

use super::{DeathCause, Sim};
use crate::guided::{GuidedEnd, GuidedRocket};
use crate::unit::{Controller, UnitHandle};
use crate::vehicle::flyer::FlightPhase;
use crate::vehicle::{Vehicle, VehicleKind};

impl Sim {
    /// Is `h` counting down outside the boundary: he himself, or the droid he
    /// flies? (The HUD's line and the commander's, `re-boundary.md` 5.)
    /// A spared player's timer below 0 reads as not leaving for that update,
    /// as the PS2's HUD hides at a timer below 0 (T4).
    pub fn is_leaving(&self, h: UnitHandle) -> bool {
        self.unit(h)
            .is_some_and(|u| u.leaving.is_some_and(|t| t >= 0.0))
            || self
                .controlled_droid(h)
                .is_some_and(|d| d.leaving.is_some())
    }

    /// BF2's fly band (`re-boundary.md` T3b): a human's BF2 craft in flight
    /// above `MaxPlayerFlyHeight` or below `MinPlayerFlyHeight` counts as
    /// outside, inside the 2-D shape or not. A craft on its pad never does.
    fn out_of_fly_band(&self, v: &Vehicle) -> bool {
        let [floor, ceiling] = self.flight_limits.player;
        v.kind == VehicleKind::Flyer
            && !v.world_animated
            && v.input.human
            && v.flyer.phase == FlightPhase::Flying
            && self
                .flyer_params
                .get(v.class as usize)
                .and_then(Option::as_ref)
                .is_some_and(|p| p.bf2)
            && (v.pos.y < floor || v.pos.y > ceiling)
    }

    /// Is vehicle `v` itself outside: its origin past the 2-D boundary, or
    /// out of the fly band?
    fn vehicle_outside(&self, v: &Vehicle) -> bool {
        self.boundary.outside(v.pos.x, v.pos.z) || self.out_of_fly_band(v)
    }

    /// Does the cheat spare unit `i` from the boundary's kill?
    fn boundary_spares(&self, i: usize) -> bool {
        let u = &self.units[i];
        u.is_player && self.cheats_of(u).invincible && DeathCause::Boundary.cheat_spares()
    }

    /// Is guided rocket `r` outside: past the 2-D boundary, or live under a
    /// human above or below the player's fly band (T3b, as a BF2 craft)?
    fn rocket_outside(&self, r: &GuidedRocket) -> bool {
        let [floor, ceiling] = self.flight_limits.player;
        let human = self
            .unit(r.owner)
            .is_some_and(|u| matches!(u.controller, Controller::Player { .. }));
        self.boundary.outside(r.pos.x, r.pos.z)
            || (r.live() && human && (r.pos.y < floor || r.pos.y > ceiling))
    }

    /// Step 3c: every unit's countdown, in index order, then the kills in
    /// index order. The timer is f32 at the fixed tick, the same arithmetic on
    /// every peer (lockstep LAN, splitscreen).
    pub(super) fn tick_boundary(&mut self, dt: f32) {
        let time = crate::boundary::leaving_time(self.ground_rules);
        let short = crate::boundary::rocket_leaving_time(self.ground_rules);
        let mut gone = Vec::new();
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if !u.alive {
                self.units[i].leaving = None;
                continue;
            }
            let ride = u.mount.and_then(|m| self.vehicle(m.vehicle));
            if ride.is_some_and(|v| v.world_animated) {
                self.units[i].leaving = None;
                continue;
            }
            let rocket = self.controlled_guided(self.handle(i));
            let band = ride.is_some_and(|v| self.out_of_fly_band(v));
            let outside = band
                || self.boundary.outside(u.soldier.pos.x, u.soldier.pos.z)
                || rocket.is_some_and(|r| self.rocket_outside(r));
            // T2: steering a rocket of the short class picks BF2's 2.17 s.
            let full = short
                .filter(|_| {
                    rocket
                        .and_then(|r| self.guided_class(r))
                        .is_some_and(|c| c.short_boundary)
                })
                .unwrap_or(time);
            // T1: no timer, or one below 0 (a spared player's), starts from
            // the full time; then this update's dt is spent.
            let left = outside.then(|| u.leaving.filter(|&t| t >= 0.0).unwrap_or(full) - dt);
            self.units[i].leaving = left;
            if left.is_some_and(|t| t < 0.0) && !self.boundary_spares(i) {
                gone.push(self.handle(i));
            }
        }
        for h in gone {
            self.leave_the_battlefield(h);
        }
    }

    /// Unit `h`'s countdown has run out: each of his entities still outside
    /// goes (T2). His steered rocket ends when it is outside. He dies, and his
    /// vehicle with him when it is outside too and carries no spared player.
    /// Counted only through his craft's fly band, only the craft goes, and he
    /// with its crew. Counted only through his rocket, he lives.
    fn leave_the_battlefield(&mut self, h: UnitHandle) {
        // Gone already: an earlier kill this update destroyed his vehicle.
        let Some(u) = self.unit(h) else {
            return;
        };
        let body_outside = self.boundary.outside(u.soldier.pos.x, u.soldier.pos.z);
        let mounted = u.mount.map(|m| m.vehicle);
        let vehicle_counted = mounted
            .and_then(|vh| self.vehicle(vh))
            .is_some_and(|v| self.vehicle_outside(v));
        let rocket = self
            .guided
            .iter()
            .position(|r| r.owner == h && r.pending_end.is_none() && self.rocket_outside(r));
        if let Some(k) = rocket {
            // Removed with its blast (a live one) by `Sim::tick_guided` later
            // this update.
            self.guided[k].pending_end = Some(GuidedEnd::Destroyed);
        }
        if !body_outside && !vehicle_counted {
            return;
        }
        let ride = mounted.filter(|&vh| {
            self.vehicle(vh)
                .is_some_and(|v| self.vehicle_outside(v) && !self.carries_spared(v))
        });
        if let (false, Some(vh)) = (body_outside, ride) {
            self.destroy_vehicle(vh, None);
            return;
        }
        self.kill_environment(h, DeathCause::Boundary);
        if let Some(vh) = ride {
            self.destroy_vehicle(vh, None);
        }
    }

    /// Does `v` carry a player the cheat spares?
    fn carries_spared(&self, v: &Vehicle) -> bool {
        v.seats
            .iter()
            .filter_map(|s| s.occupant)
            .any(|o| self.unit(o).is_some() && self.boundary_spares(o.index as usize))
    }
}

#[cfg(test)]
mod tests;
