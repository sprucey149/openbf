//! Destroyable posts (issue #202): a command post whose building has finite
//! MaxHealth and no capture region (BF1/BF2 Hoth's shield generator, BF1
//! Endor's bunker panel, BF1 Geonosis' techno unions and forward centre).
//!
//! While the building stands the post is its owner's and cannot be captured:
//! it spawns its owner, counts in the bleed total and its owner's share, and
//! counts for domination (D1). When the building dies the post is killed, in
//! the original's order (B1 `FUN_00298310` -> `FUN_0029cc00`, B2
//! `FUN_00351208` -> `FUN_00354e10`; PC 0x00476270 / 0x0047b020): the
//! building's own death (wreck, blast) has already run, then the post is
//! unscheduled ([`CommandPost::killed`]), its Lost event is raised with the
//! owner's team ([`Event::PostDestroyed`], which the game layer turns into the
//! killer's award), and its `KillRegion` kills everything inside with no
//! killer (B1 `FUN_002af108`, B1:239503). The post keeps its team.
//!
//! A rebuild to full health (the fusion cutter's `repair_station`, or a
//! scripted respawn) revives the post (D2, [`Event::PostRebuilt`]). trace:
//! where the PS2 revives a post when its building reaches full health (BF2
//! `FUN_003512a8` -> `FUN_001e3c38` -> `FUN_00355648`; not reached in either
//! PS2 game's runtime yet).
//!
//! Nothing here adds hashed state: `CommandPost::killed` is already hashed
//! only when set, and the post-to-station link is setup-only.

use super::state::{Event, Sim};
use crate::cp::CommandPost;
use crate::region::Region;
use crate::sim::DeathCause;
use crate::unit::UnitHandle;

/// The most objects one `KillRegion` kills (the PS2's 64-entry gather, as
/// the stations' [`super::stations::GATHER_MAX`]).
pub const KILL_REGION_MAX: usize = 64;

impl Sim {
    /// Link destroyable post `cp` to the station that is its building
    /// (setup, after the stations are installed). A building that is already
    /// a wreck leaves the post killed. Returns false when either index is out
    /// of range.
    pub fn link_destroyable_post(&mut self, cp: usize, station: u16) -> bool {
        let Some(destroyed) = self.stations.get(usize::from(station)).map(|s| s.destroyed) else {
            return false;
        };
        let Some(post) = self.cps.get_mut(cp) else {
            return false;
        };
        post.station = Some(station);
        if destroyed {
            post.killed = true;
        }
        true
    }

    /// The live post whose building is `station`, if any.
    fn post_of_station(&self, station: u16) -> Option<usize> {
        self.cps
            .iter()
            .position(|c: &CommandPost| c.destroyable && c.station == Some(station))
    }

    /// Station `station`'s building just died (called from the one station
    /// death path, whatever killed it): kill its destroyable post, if it has
    /// one that is alive.
    pub(super) fn post_station_died(&mut self, station: u16, killer: Option<UnitHandle>) {
        let Some(ci) = self.post_of_station(station) else {
            return;
        };
        if self.cps[ci].killed {
            return;
        }
        self.cps[ci].killed = true;
        let owner = self.cps[ci].owner;
        self.events.push(Event::PostDestroyed {
            cp: ci as u32,
            owner,
            killer,
        });
        if let Some(region) = self.cps[ci].kill_region {
            self.apply_kill_region(&region);
        }
    }

    /// Station `station`'s building is whole again: revive its killed
    /// destroyable post.
    pub(super) fn post_station_rebuilt(&mut self, station: u16, by: Option<UnitHandle>) {
        let Some(ci) = self.post_of_station(station) else {
            return;
        };
        if !self.cps[ci].killed {
            return;
        }
        self.cps[ci].killed = false;
        self.events.push(Event::PostRebuilt { cp: ci as u32, by });
    }

    /// Kill everything inside `region` with no killer (D5): soldiers on foot
    /// first, then vehicles (their riders die with them), each in handle
    /// order, at most [`KILL_REGION_MAX`] in all. Every death costs its team
    /// one ticket through the ordinary death paths.
    fn apply_kill_region(&mut self, region: &Region) {
        let mut left = KILL_REGION_MAX;
        let soldiers: Vec<UnitHandle> = (0..self.units.len())
            .filter(|&i| {
                let u = &self.units[i];
                u.alive && u.mount.is_none() && region.contains(u.soldier.pos)
            })
            .map(|i| self.handle(i))
            .take(left)
            .collect();
        left -= soldiers.len();
        for h in soldiers {
            self.kill_environment(h, DeathCause::DeathRegion);
        }
        let vehicles: Vec<_> = self
            .alive_vehicles()
            .filter(|(_, v)| region.contains(v.pos))
            .map(|(h, _)| h)
            .take(left)
            .collect();
        for h in vehicles {
            self.destroy_vehicle(h, None);
        }
    }
}

#[cfg(test)]
mod tests;
