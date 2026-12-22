//! Steps 1a and 1b of [`Sim::step`]: each bot's think on the think threads,
//! its write-back in unit order, and the seat check on the pads it made.
//! The per-tick lists the step reuses are in [`TickScratch`].

use super::super::input::PadState;
use super::super::state::{Call, DeathCause, Event, Sim};
use crate::ai;
use crate::soldier::GroundRules;
use crate::unit::Controller;
use glam::Vec3;

/// One bot's think result: (index, generation, seat, state, pad, counts).
pub(in crate::sim) type AiUpdate = (
    usize,
    u32,
    Option<crate::vehicle::Mount>,
    ai::AiState,
    PadState,
    ai::NavTick,
);

/// A bot a predicted step replays: (index, generation, seat).
type Replayed = (usize, u32, Option<crate::vehicle::Mount>);

/// The lists [`Sim::step`] fills every tick, kept between ticks so their
/// storage is reused. Derived scratch, never hashed; nothing reads what a
/// list holds between steps.
#[derive(Clone, Default)]
pub(in crate::sim) struct TickScratch {
    /// Each bot's think result, from the thinks to the seat check.
    pub(in crate::sim) ai_updates: Vec<AiUpdate>,
    /// The units whose think runs this tick, by index.
    pub(in crate::sim) jobs: Vec<usize>,
    /// Each unit's pad for this tick, by index.
    pub(in crate::sim) unit_pads: Vec<PadState>,
    /// The separation pass's footprints.
    pub(in crate::sim) prints: super::footprints::Footprints,
}

impl Sim {
    /// Steps 1a and 1b: the aim blocks, then each bot's think and its
    /// write-back into `unit_pads` (or, predicted, its last pad replayed).
    /// Returns the bots a predicted step replayed, for the seat check.
    pub(super) fn think_pass(
        &mut self,
        unit_pads: &mut [PadState],
        predicted: bool,
        ai_t0: Option<std::time::Instant>,
    ) -> Vec<Replayed> {
        // 1a. Every BF2 unit's own aim-error block (card CLSE2), before the
        //     think that reads it.
        self.aim_blocks();
        let mut ai_updates = std::mem::take(&mut self.scratch.ai_updates);
        ai_updates.clear();
        // Issue #168: the bots a predicted step replays (index, generation,
        // seat), for the seat check below; `ai_updates` serves a real step.
        let mut replayed: Vec<Replayed> = Vec::new();
        if predicted {
            self.ai_pads.resize(self.units.len(), PadState::default());
            for (i, u) in self.units.iter().enumerate() {
                if u.alive && u.controller == Controller::Ai {
                    unit_pads[i] = self.ai_pads[i];
                    replayed.push((i, u.gen, u.mount));
                }
            }
        } else {
            // 1a''. Card TEAM: the team board's roles, before the thinks.
            crate::ai::team::board(self);
            // 1a'''. Card TOKN: the human players' hit tokens, before the thinks.
            crate::ai::tokn::deal(self);
            // Card TEAM: the unit grid answers "who is near" for the thinks, which
            // read a sim no one moves until the write-back.
            self.unit_grid.build(&self.units);
            // The bot that took longest, and the rays it cast (the slow-frame log).
            let mut worst_think: Option<crate::sim::UnitCost> = None;
            let space = self.space_round();
            // Issue #168 (§8b): the thinks run on `think_threads` threads in
            // fixed partitions (`think_pool`); each reads only this unmoved
            // sim, and the results come back in unit-index order, so the
            // write-back below is the serial pass's for any thread count.
            let mut jobs = std::mem::take(&mut self.scratch.jobs);
            jobs.clear();
            jobs.extend((0..self.units.len()).filter(|&i| {
                let u = &self.units[i];
                u.alive && u.controller == Controller::Ai
            }));
            let threads = super::super::think_pool::threads_for(self.think_threads, jobs.len());
            // The thinks read the DTEAM rows about a thousand times a tick
            // on a large map; held for the pass (`with_team_rows_cached`).
            self.with_team_rows_cached(|sim| {
                let think = |&i: &usize| {
                    let u = &sim.units[i];
                    let mut st = u.ai;
                    let think_t0 = std::time::Instant::now();
                    let queries_before = crate::collision::cost::queries();
                    let (p, mut nt) = ai::think(sim, sim.handle(i), &mut st);
                    let elapsed = think_t0.elapsed();
                    // Bot census: the call's wall time (a measurement of the
                    // machine, read only by `think_hist` below).
                    nt.think_ns = u32::try_from(elapsed.as_nanos()).unwrap_or(u32::MAX);
                    let cost = crate::sim::UnitCost {
                        unit: i as u32,
                        ms: elapsed.as_secs_f32() * 1000.0,
                        ray_queries: crate::collision::cost::queries() - queries_before,
                    };
                    ((i, u.gen, u.mount, st, p, nt), cost)
                };
                // Straight into the write-back list, in job order.
                super::super::think_pool::run(&jobs, threads, think, |(update, cost)| {
                    if worst_think.is_none_or(|w| cost.ms > w.ms) {
                        worst_think = Some(cost);
                    }
                    ai_updates.push(update);
                });
            });
            self.scratch.jobs = jobs;
            self.unit_grid.clear();
            let live_ai_elapsed = ai_t0.map(|t| t.elapsed()).unwrap_or_default();
            self.ai_wall_ms = live_ai_elapsed.as_secs_f32() * 1000.0;
            self.tick_cost.worst_think = worst_think;
            let mut recycled: Vec<(usize, DeathCause)> = Vec::new();
            // Card UNSN: the bots moved on unseen this tick, and where to.
            let mut relocated: Vec<(usize, Vec3)> = Vec::new();
            // Card TPOS: positions taken this tick, granted in unit-index order.
            let mut granted: Vec<glam::Vec3> = Vec::new();
            // WGCAL/WGOUT/WGNXT: wait-start, first and later post departures.
            // Sources publish in unit order after every write-back.
            // Publish only after every scratch AiState has been written back, so
            // neither index ordering can erase a receiver's pending target.
            let mut wait_calls = Vec::new();
            // Bot census: the humans each team has and the rows teams 0..3
            // play, for its groups (below).
            let (census_humans, census_rows) = if space {
                ([0; 2], [self.difficulty; 4])
            } else {
                (
                    self.humans_per_team(),
                    [0u8, 1, 2, 3].map(|t| self.difficulty_of(t)),
                )
            };
            // By reference: each AiState is copied once, into its unit.
            for &mut (i, _, mount, ref mut st, p, ref nt) in ai_updates.iter_mut() {
                // Bot census (diagnostic OUTPUT, not hashed): think cost always,
                // the target and lever counts on ground rounds, by the unit's
                // row and whether a hostile team has a human.
                let proxy = self.units[i].proxy_human.is_some();
                self.think_hist.add(nt, proxy);
                if !space {
                    let team = self.units[i].team;
                    let vs_human = (0..2u8)
                        .any(|t| census_humans[usize::from(t)] > 0 && self.hostile(team, t));
                    let row = census_rows
                        .get(usize::from(team))
                        .copied()
                        .unwrap_or_else(|| self.difficulty_of(team));
                    self.bot_census
                        .add(row, vs_human, proxy, mount.is_none(), nt);
                }
                if self.ground_rules == GroundRules::Bf1 {
                    if let Some(w) = st.ride.and_then(|r| r.pickup) {
                        let previous = self.units[i].ai.ride.and_then(|r| r.pickup);
                        if w.started == Some(self.tick)
                            && previous.is_some_and(|old| {
                                old.vehicle == w.vehicle
                                    && old.seated == w.seated
                                    && old.started.is_none()
                            })
                        {
                            wait_calls.push((self.handle(i), w.vehicle, w.seated));
                        }
                        if w.post_departure == Some(self.tick)
                            && previous.is_some_and(|old| {
                                old.vehicle == w.vehicle
                                    && old.seated == w.seated
                                    && old.post_departure != w.post_departure
                            })
                        {
                            wait_calls.push((self.handle(i), w.vehicle, w.seated));
                        }
                        if w.departed
                            && previous.is_some_and(|old| {
                                old.vehicle == w.vehicle && old.seated == w.seated && !old.departed
                            })
                        {
                            wait_calls.push((self.handle(i), w.vehicle, w.seated));
                        }
                    }
                }
                ai::tactic::grant(&self.positions, self.tick, st, &mut granted);
                self.nav_stats.cover_ticks += u64::from(st.role.post.is_some());
                self.nav_stats.flank_ticks += u64::from(st.flank.route.is_some());
                self.nav_stats.overwatch_ticks +=
                    u64::from(st.behaviour == ai::Behaviour::Overwatch);
                self.units[i].ai = *st;
                // Card BNDS: a bot off the level with no way back is given up
                // here, in the write-back's fixed order — and (card RCYC) one
                // on it that made no net progress.
                if nt.recycle != 0 {
                    recycled.push((i, DeathCause::Lost));
                } else if nt.stalled != 0 {
                    recycled.push((i, DeathCause::Stalled));
                    self.nav_stats.flank_stalled +=
                        u64::from(self.units[i].ai.flank.route.is_some());
                } else if let Some(b) = nt.relocate {
                    relocated.push((i, Vec3::from_array(b.map(f32::from_bits))));
                }
                if self.units[i].mount.is_some() {
                    self.nav_stats.ai_drive_ticks += 1;
                }
                unit_pads[i] = p;
                // Issue #168: kept for `step_predicted` (not hashed: the next
                // think replaces it).
                if self.ai_pads.len() <= i {
                    self.ai_pads.resize(i + 1, PadState::default());
                }
                self.ai_pads[i] = p;
                self.nav_stats.bfs_fallbacks += u64::from(nt.bfs);
                self.nav_stats.straight_fallbacks += u64::from(nt.straight);
                self.nav_stats.flank_legs += u64::from(nt.flank);
                self.nav_stats.stuck_max = self.nav_stats.stuck_max.max(nt.stuck_run);
                // Card ARCM: a closing counts against the arc for the team.
                if let Some(a) = nt.closed_arc {
                    self.nav_stats.arcs_closed += 1;
                    let team = self.units[i].team;
                    if self.note_arc_closed(team, a, i as u32) {
                        self.nav_stats.arcs_shunned += 1;
                    }
                }
                self.nav_stats.shun_round += u64::from(nt.shun_round);
                self.nav_stats.tokn_aimed_off += u64::from(nt.tokn_off);
                self.nav_stats.shun_kept += u64::from(nt.shun_kept);
                for w in ai::why::fail_codes(nt) {
                    if let Some(n) = w.fail_index().and_then(|i| self.nav_stats.fails.get_mut(i)) {
                        *n += 1;
                    }
                }
                self.nav_stats.detoured_legs += u64::from(nt.detoured);
                self.nav_stats.blocked_ticks += u64::from(nt.blocked);
                self.nav_stats.level_rejected += u64::from(nt.level_rejected);
                self.nav_stats.level_unrouted += u64::from(nt.level_unrouted);
                self.nav_stats.sweep_hits += u64::from(nt.sweep_hits);
                self.nav_stats.unroutable_objectives += u64::from(nt.unroutable);
                self.nav_stats.unreachable_dwell_max =
                    self.nav_stats.unreachable_dwell_max.max(nt.dwell);
                self.nav_stats.contacts_max = self.nav_stats.contacts_max.max(nt.contacts);
                self.nav_stats.heard_contacts += u64::from(nt.heard);
                self.nav_stats.told_contacts += u64::from(nt.told);
                self.nav_stats.line_held += u64::from(nt.line_held);
                self.nav_stats.wall_held += u64::from(nt.wall_held);
                self.nav_stats.dome_held += u64::from(nt.dome_held);
                self.nav_stats.tpos_queries += u64::from(nt.tpos_query != 0);
                self.nav_stats.tpos_ceiling += u64::from(nt.tpos_query == 2);
                for (b, n) in self.nav_stats.tpos_ev.iter_mut().take(16).enumerate() {
                    *n += u64::from(nt.tpos_ev >> b & 1);
                }
                for (n, f) in self.nav_stats.tpos_funnel.iter_mut().zip(nt.tpos_funnel) {
                    *n += u64::from(f);
                }
                self.nav_stats.tpos_flips += u64::from(nt.tpos_hyst & ai::tactic::HY_FLIP != 0);
                self.nav_stats.tpos_kept += u64::from(nt.tpos_hyst & ai::tactic::HY_KEPT != 0);
                // Card HYST: the early thinks, and what they changed (the WHY
                // log's row of this tick, if the think wrote one).
                if nt.wake != 0 {
                    for (b, n) in self.nav_stats.wakes.iter_mut().enumerate() {
                        *n += u64::from(nt.wake >> b & 1);
                    }
                    if let Some(r) = self.units[i]
                        .ai
                        .why
                        .last()
                        .filter(|r| r.tick == self.tick && !r.failed)
                    {
                        if let Some(n) = self.nav_stats.wake_why.get_mut(r.why as usize) {
                            *n += 1;
                        }
                    }
                }
                self.nav_stats.tpos_ev[16] += u64::from(
                    nt.tpos_query == 2 && nt.tpos_ev & crate::ai::tactic::EV_PICK_COVERED == 0,
                );
                // Card UCALL: the think's combat calls; on BF2 only the
                // tracker's take, BF2's AcquiredTarget line (card UVO2,
                // `FUN_002cde30` B2:255580).
                if nt.acquired != 0 {
                    self.events.push(Event::Call {
                        unit: self.handle(i),
                        call: Call::Acquired,
                    });
                }
                if self.ground_rules != crate::soldier::GroundRules::Bf2 {
                    let unit = self.handle(i);
                    if nt.heard_turn != 0 {
                        self.events.push(Event::Call {
                            unit,
                            call: Call::Heard,
                        });
                    }
                    // Card UTALK: the trooper's "follow me" (issued with chance
                    // 0.3) as it sets out, "move out" as it arrives.
                    let issued = match nt.trooper {
                        crate::ai::NavTick::SET_OUT => {
                            let draw = crate::ai::unit_unit(
                                unit.index,
                                self.tick,
                                0,
                                crate::ai::SALT_FOLLOW,
                            );
                            (draw < super::super::state::FOLLOW_CHANCE).then_some(Call::Follow)
                        }
                        crate::ai::NavTick::ARRIVED => Some(Call::MoveOut),
                        _ => None,
                    };
                    if let Some(call) = issued.filter(|_| self.units[i].mount.is_none()) {
                        self.events.push(Event::Call { unit, call });
                    }
                }
                if let Some(n) = self.nav_stats.man_codes.get_mut(usize::from(nt.man)) {
                    *n += u64::from(nt.man != 0);
                }
                match nt.claim {
                    crate::ai::NavTick::CLAIM_NEW => self.nav_stats.ai_claims += 1,
                    crate::ai::NavTick::CLAIM_GIVEUP => self.nav_stats.ai_claim_giveups += 1,
                    crate::ai::NavTick::CLAIM_LOST => self.nav_stats.ai_claim_lost += 1,
                    _ => {}
                }
                // `think` takes `&Sim`, so a unit whose order is over — a follower
                // or a holder whose leader is gone, or has been beyond LEAVE_DIST
                // for LEAVE_TICKS of thinks — reports it and the ORDER IS ENDED HERE, inside
                // `Sim::step`'s fixed order, like every other write-back, so a
                // release is replay-exact.
                if nt.released != 0 {
                    self.units[i].command = None;
                    self.units[i].ai.cmd = None;
                    self.nav_stats.releases += 1;
                }
            }
            for (i, cause) in recycled {
                let h = self.handle(i);
                self.kill_environment(h, cause);
            }
            self.relocate_unseen(relocated);
            for (pilot, vehicle, seated) in wait_calls {
                // Recycled units and stale seating tenures cannot issue a call.
                if self.unit(pilot).is_some_and(|u| {
                    u.alive
                        && u.controller == Controller::Ai
                        && u.mount.is_some_and(|m| m.vehicle == vehicle && m.seat == 0)
                        && u.ai
                            .ride
                            .and_then(|r| r.pickup)
                            .is_some_and(|w| w.vehicle == vehicle && w.seated == seated)
                }) && self.vehicle(vehicle).is_some_and(|v| {
                    matches!(
                        v.kind,
                        crate::vehicle::VehicleKind::Hover | crate::vehicle::VehicleKind::Walker
                    ) && v.seats.first().is_some_and(|s| s.occupant == Some(pilot))
                }) {
                    self.need_gunner_call(pilot, vehicle);
                }
            }
        }

        // The write-backs stay for the seat check (`drop_reseated_pads`).
        self.scratch.ai_updates = ai_updates;
        replayed
    }

    /// The seat check after the use pass: a bot that boarded, left or
    /// changed seat since its think gets no pad this tick.
    pub(super) fn drop_reseated_pads(
        &mut self,
        unit_pads: &mut [PadState],
        replayed: Vec<Replayed>,
    ) {
        // A pad belongs to the controller/seat that computed it. Boarding
        // happens after the thinks: a foot cloak/repair press must not become
        // a new seat's gun trigger (nor its movement become driving input).
        // Same-seat updates still reach the weapon's ordinary carry state.
        let mut ai_updates = std::mem::take(&mut self.scratch.ai_updates);
        let seated = ai_updates
            .iter()
            .map(|&(i, gen, mount, _, _, _)| (i, gen, mount))
            .chain(replayed);
        for (i, gen, mount) in seated {
            let u = &self.units[i];
            if u.gen != gen || u.controller != Controller::Ai || u.mount != mount {
                unit_pads[i] = PadState::default();
            }
        }
        ai_updates.clear();
        self.scratch.ai_updates = ai_updates;
    }
}
