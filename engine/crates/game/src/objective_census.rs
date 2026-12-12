//! Issue #202, a diagnostic: what happened at each destroyable post of a round, read
//! off the sim only (it writes nothing back, so a round hashes the same with or without
//! it). Used by the timed headless battle and by `examples/round_to_outcome`
//! (`OBJ_CENSUS=1`).
//!
//! Per post: each fall (tick, the killer's team and seat) and rebuild (tick, the
//! rebuilder's team), the deaths its `KillRegion` caused, the building's health lost
//! by who did it (on foot, a walker's, a hover's, a flyer's or a turret's seat; split
//! evenly between the hits of one tick), and, sampled once a second while it stands,
//! how many of its owner's units are near it (within [`NEAR`] of its centre), how many
//! of them stand in its kill region, and how many enemies are near.

use core::sim::{DeathCause, Event, Sim};
use core::vehicle::VehicleKind;

/// "Near" a post, metres (flat).
pub const NEAR: f32 = 40.0;

/// Who did a station's damage: on foot, or a seat of a vehicle of this kind.
const SEATS: [&str; 6] = ["foot", "walker", "hover", "flyer", "turret", "none"];

fn seat_of(sim: &Sim, u: Option<core::unit::UnitHandle>) -> usize {
    let Some(u) = u.and_then(|h| sim.units.get(h.index as usize)) else {
        return 5;
    };
    match u.mount.and_then(|m| sim.vehicle(m.vehicle)).map(|v| v.kind) {
        None => 0,
        Some(VehicleKind::Walker) => 1,
        Some(VehicleKind::Hover) => 2,
        Some(VehicleKind::Flyer) => 3,
        Some(_) => 4,
    }
}

#[derive(Debug, Clone, Default)]
struct Post {
    cp: usize,
    station: u16,
    /// (tick, killer's team, killer's seat).
    falls: Vec<(u64, Option<u8>, usize)>,
    /// (tick, rebuilder's team).
    rebuilds: Vec<(u64, Option<u8>)>,
    region_deaths: u32,
    /// Health lost, by the attacker's team relation (0 the owner's enemy, 1 anyone
    /// else) and seat.
    damage: [[f32; 6]; 2],
    health: f32,
    samples: u32,
    defenders: u32,
    in_region: u32,
    attackers: u32,
}

/// One round's census of its destroyable posts.
#[derive(Debug, Clone, Default)]
pub struct ObjectiveCensus {
    posts: Vec<Post>,
}

impl ObjectiveCensus {
    /// The census of `sim`'s linked destroyable posts (none: an empty census).
    pub fn start(sim: &Sim) -> Self {
        let posts = sim
            .cps
            .iter()
            .enumerate()
            .filter(|(_, c)| c.destroyable)
            .filter_map(|(cp, c)| {
                let station = c.station?;
                Some(Post {
                    cp,
                    station,
                    health: sim.stations.get(usize::from(station))?.health.cur,
                    ..Post::default()
                })
            })
            .collect();
        ObjectiveCensus { posts }
    }

    pub fn is_empty(&self) -> bool {
        self.posts.is_empty()
    }

    /// One stepped tick.
    pub fn observe(&mut self, sim: &Sim) {
        if self.posts.is_empty() {
            return;
        }
        let team_of = |h: Option<core::unit::UnitHandle>| {
            h.and_then(|h| sim.units.get(h.index as usize))
                .map(|u| u.team)
        };
        for p in &mut self.posts {
            let cp = &sim.cps[p.cp];
            let owner = cp.owner;
            let hits: Vec<Option<core::unit::UnitHandle>> = sim
                .events
                .iter()
                .filter_map(|e| match *e {
                    Event::StationDamaged { station, attacker } if station == p.station => {
                        Some(attacker)
                    }
                    _ => None,
                })
                .collect();
            let now = sim
                .stations
                .get(usize::from(p.station))
                .map_or(0.0, |s| s.health.cur);
            let lost = p.health - now;
            if lost > 0.0 && !hits.is_empty() {
                let share = lost / hits.len() as f32;
                for a in &hits {
                    let enemy = match (team_of(*a), owner) {
                        (Some(t), Some(o)) => sim.hostile(t, o),
                        _ => false,
                    };
                    p.damage[usize::from(!enemy)][seat_of(sim, *a)] += share;
                }
            }
            p.health = now;
            for e in &sim.events {
                match *e {
                    Event::PostDestroyed { cp, killer, .. } if cp as usize == p.cp => {
                        p.falls.push((sim.tick, team_of(killer), seat_of(sim, killer)));
                        // The region's deaths are this same tick's.
                        p.region_deaths += sim
                            .events
                            .iter()
                            .filter(|e| {
                                matches!(
                                    e,
                                    Event::EnvDeath {
                                        cause: DeathCause::DeathRegion,
                                        ..
                                    }
                                )
                            })
                            .count() as u32;
                    }
                    Event::PostRebuilt { cp, by } if cp as usize == p.cp => {
                        p.rebuilds.push((sim.tick, team_of(by)));
                    }
                    _ => {}
                }
            }
            if !sim.tick.is_multiple_of(u64::from(core::TICK_HZ)) || cp.killed {
                continue;
            }
            let centre = cp.def.capture.center;
            p.samples += 1;
            for (_, u) in sim.alive_units() {
                let pos = u.soldier.pos;
                if core::nav::xz_dist(pos, centre) > NEAR {
                    continue;
                }
                if Some(u.team) == owner {
                    p.defenders += 1;
                    if cp.kill_region.is_some_and(|r| r.contains(pos)) {
                        p.in_region += 1;
                    }
                } else if owner.is_some_and(|o| sim.hostile(u.team, o)) {
                    p.attackers += 1;
                }
            }
        }
    }

    /// One line per post, for a log: `objective <map> s<seed> <post> ...`.
    pub fn report(&self, sim: &Sim, label: &str) -> Vec<String> {
        let hz = core::TICK_HZ as f32;
        self.posts
            .iter()
            .map(|p| {
                let name = &sim.cps[p.cp].def.name;
                let falls: Vec<String> = p
                    .falls
                    .iter()
                    .map(|(t, team, seat)| {
                        format!(
                            "{:.1}s/t{}/{}",
                            *t as f32 / hz,
                            team.map_or("-".into(), |t| t.to_string()),
                            SEATS[*seat]
                        )
                    })
                    .collect();
                let rebuilds: Vec<String> = p
                    .rebuilds
                    .iter()
                    .map(|(t, team)| {
                        format!(
                            "{:.1}s/t{}",
                            *t as f32 / hz,
                            team.map_or("-".into(), |t| t.to_string())
                        )
                    })
                    .collect();
                let dmg = |k: usize| {
                    SEATS
                        .iter()
                        .zip(p.damage[k])
                        .filter(|(_, d)| *d > 0.0)
                        .map(|(s, d)| format!("{s}:{d:.0}"))
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let mean = |n: u32| n as f32 / p.samples.max(1) as f32;
                format!(
                    "objective {label} {name} owner {} falls [{}] rebuilds [{}] region_deaths {} \
                     enemy_damage [{}] other_damage [{}] near_samples {} defenders {:.2} \
                     in_kill_region {:.2} attackers {:.2}",
                    sim.cps[p.cp]
                        .owner
                        .map_or("-".into(), |o| o.to_string()),
                    falls.join(" "),
                    rebuilds.join(" "),
                    p.region_deaths,
                    dmg(0),
                    dmg(1),
                    p.samples,
                    mean(p.defenders),
                    mean(p.in_region),
                    mean(p.attackers),
                )
            })
            .collect()
    }
}
