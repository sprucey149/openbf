//! Authored damage regions: Mustafar's lava and steam, Felucia's and Polis
//! Massa's pools (BF2 only; no BF1 map authors one). A region named `damage...`
//! carries `key=value` pairs (BF2 `FUN_0035c8e0`), and every update each living
//! object inside takes `damagerate x dt` scaled by its health type, with no
//! attacker and no scale on a shield (`FUN_0035c578`, `analysis/re-jetpack.md` §16).
//! An object is inside when its bounding sphere touches the volume: measured live,
//! a falling soldier is first hit with his feet 0.43-0.67 m above a box's top.
use super::{soldier_blast_sphere, DeathCause, Sim};
use crate::region::Region;
use crate::vehicle::VehicleHandle;
use crate::weapon::DamageDesc;
use glam::Vec3;

/// One region's volume and its damage record. A scale it does not name is 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageRegion {
    pub region: Region,
    pub rate: f32,
    /// By [`crate::weapon::HealthType`]: person, animal, droid, vehicle and the
    /// three building states.
    pub scales: [f32; 7],
}

impl DamageRegion {
    /// `None` unless the name starts with `damage`. Keys match by their shortest
    /// unambiguous prefix, as the PS2's table lookup does; other tokens are skipped.
    pub fn parse(name: &str, region: Region) -> Option<Self> {
        const KEYS: [&str; 8] = [
            "damagerate",
            "personscale",
            "animalscale",
            "droidscale",
            "vehiclescale",
            "buildingscale",
            "buildingdeadscale",
            "buildingunbuiltscale",
        ];
        let name = name.to_ascii_lowercase();
        if !name.starts_with("damage") {
            return None;
        }
        let mut values = [0.0f32; 8];
        for token in name.split_whitespace().skip(1) {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            let mut hits = KEYS.iter().enumerate().filter(|(_, k)| k.starts_with(key));
            if let (Some((i, _)), None, Ok(v)) = (hits.next(), hits.next(), value.parse()) {
                values[i] = v;
            }
        }
        let mut scales = [0.0; 7];
        scales.copy_from_slice(&values[1..]);
        Some(Self {
            region,
            rate: values[0],
            scales,
        })
    }

    fn desc(&self) -> DamageDesc {
        DamageDesc {
            damage: self.rate * crate::TICK_DT,
            scales: self.scales,
            shield_scale: 0.0,
        }
    }
}

impl Sim {
    /// Whether region `dr` takes its damage from soldier `u` this update: he
    /// lives, is on foot, his bounding sphere touches it and no invincible
    /// cheat spares him.
    fn region_hurts(&self, dr: &DamageRegion, u: &crate::unit::Unit) -> bool {
        if !u.alive || u.mount.is_some() {
            return false;
        }
        let (lift, radius) = soldier_blast_sphere(u.soldier.stance);
        let centre = u.soldier.pos + Vec3::Y * lift;
        dr.region.touches_sphere(centre, radius) && !(u.is_player && self.cheats_of(u).invincible)
    }

    /// Whether some damage region takes damage from soldier `u` this update
    /// (read only: the voice's `DamageRegionSound` asks it).
    pub fn in_damage_region(&self, u: &crate::unit::Unit) -> bool {
        self.damage_regions
            .iter()
            .any(|dr| self.region_hurts(dr, u))
    }

    pub(super) fn tick_damage_regions(&mut self) {
        for r in 0..self.damage_regions.len() {
            let dr = self.damage_regions[r];
            let desc = dr.desc();
            for i in 0..self.units.len() {
                if !self.region_hurts(&dr, &self.units[i]) {
                    continue;
                }
                let h = self.handle(i);
                let u = &mut self.units[i];
                if u.health.take_damage(&desc, 1.0, false, 1.0) > 0.0 {
                    u.cloak.strength = 0.0;
                }
                if !u.health.alive() {
                    self.unit_killed_with_cause(h, None, DeathCause::DamageRegion);
                }
            }
            for i in 0..self.vehicles.len() {
                let v = &self.vehicles[i];
                let (centre, radius) = self.vehicle_blast_sphere(v);
                // A scale of 0 is no hit at all: no hit event every update.
                if v.alive
                    && dr.scales[v.health.health_type as usize] != 0.0
                    && dr.region.touches_sphere(centre, radius)
                {
                    let h = VehicleHandle {
                        index: i as u32,
                        gen: v.gen,
                    };
                    self.damage_vehicle(h, &desc, 1.0, None);
                }
            }
        }
    }
}

/// A death region a mission script switches on and off on a timer (BF2
/// DEA1's 1-flag trash compactor, card GCTF): off until `first` s after
/// `start`, then on for `on` s and off for `off` s, repeating. While on it is
/// one of [`Sim::death_regions`]. Its state follows the tick alone, so every
/// peer switches it on the same tick; an INPUT, not hashed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedDeathRegion {
    pub region: Region,
    pub start: u64,
    pub first: u32,
    pub on: u32,
    pub off: u32,
    /// Whether it is in [`Sim::death_regions`] now.
    pub active: bool,
}

impl TimedDeathRegion {
    pub fn new(region: Region, start: u64, first: u32, on: u32, off: u32) -> Self {
        Self {
            region,
            start,
            first,
            on,
            off,
            active: false,
        }
    }

    /// Whether it is switched on at `tick`.
    pub fn on_at(&self, tick: u64) -> bool {
        let hz = u64::from(crate::TICK_HZ);
        let first = self.start + u64::from(self.first) * hz;
        let (on, cycle) = (
            u64::from(self.on) * hz,
            u64::from(self.on + self.off) * hz,
        );
        tick >= first && cycle > 0 && (tick - first) % cycle < on
    }
}

impl Sim {
    /// Add (`on`) or remove a death region mid-round: the one path for a
    /// world event's AddDeathRegion / RemoveRegion (issue #202) and a timed
    /// region's switch (card GCTF). Any real change sets
    /// `death_regions_changed`, so the live list is hashed from then on.
    pub fn switch_death_region(&mut self, region: Region, on: bool) {
        let had = self.death_regions.contains(&region);
        if on && !had {
            self.death_regions.push(region);
        } else if !on && had {
            self.death_regions.retain(|d| *d != region);
        }
        self.death_regions_changed |= on != had;
    }

    /// Switch the timed death regions for this tick (before the death region
    /// test).
    pub(super) fn tick_timed_death_regions(&mut self) {
        for k in 0..self.timed_death_regions.len() {
            let t = self.timed_death_regions[k];
            let want = t.on_at(self.tick);
            if want == t.active {
                continue;
            }
            self.switch_death_region(t.region, want);
            self.timed_death_regions[k].active = want;
        }
    }
}

#[cfg(test)]
mod tests {

    /// DEA1's trash compactor: off for 7 s, then on 5 s and off 15 s,
    /// repeating; it kills while on and not while off (card GCTF).
    #[test]
    fn a_timed_death_region_switches_on_its_timer() {
        let hz = u64::from(crate::TICK_HZ);
        let t = TimedDeathRegion::new(Region::sphere(Vec3::ZERO, 2.0), 100, 7, 5, 15);
        assert!(!t.on_at(100 + 7 * hz - 1));
        assert!(t.on_at(100 + 7 * hz));
        assert!(t.on_at(100 + 12 * hz - 1));
        assert!(!t.on_at(100 + 12 * hz));
        assert!(t.on_at(100 + 27 * hz));
        let mut sim = Sim::empty(1);
        sim.timed_death_regions.push(t);
        sim.tick = 100 + 6 * hz;
        sim.tick_timed_death_regions();
        assert!(!sim.death_regions_changed, "no switch, no hashed regions");
        sim.tick = 100 + 8 * hz;
        sim.tick_timed_death_regions();
        assert_eq!(sim.death_regions.len(), 1);
        sim.tick_timed_death_regions();
        assert_eq!(sim.death_regions.len(), 1, "switched once");
        sim.tick = 100 + 13 * hz;
        sim.tick_timed_death_regions();
        assert!(sim.death_regions.is_empty());
    }

    /// A timed switch goes through the hashed death-region path: once the
    /// compactor has switched, the live region list is part of the hash, so
    /// two peers that disagree on it desync at once (card GCTF, issue #202).
    #[test]
    fn a_timed_death_region_switch_is_hashed() {
        let hz = u64::from(crate::TICK_HZ);
        let t = TimedDeathRegion::new(Region::sphere(Vec3::ZERO, 2.0), 0, 1, 5, 15);
        let mut sim = Sim::empty(1);
        sim.timed_death_regions.push(t);
        // Before any switch the list is no part of the hash (rounds with no
        // toggle hash as before).
        let mut probe = sim.clone();
        probe.death_regions.push(Region::sphere(Vec3::ONE, 1.0));
        assert_eq!(probe.hash(), sim.hash(), "unswitched regions unhashed");
        sim.tick = 2 * hz;
        sim.tick_timed_death_regions();
        assert!(sim.death_regions_changed, "the switch marks the list live");
        let mut probe = sim.clone();
        probe.death_regions.clear();
        assert_ne!(probe.hash(), sim.hash(), "switched-on region hashed");
        sim.tick = 7 * hz;
        sim.tick_timed_death_regions();
        let mut probe = sim.clone();
        probe.death_regions.push(t.region);
        assert_ne!(probe.hash(), sim.hash(), "switched-off region hashed");
    }
    use super::*;
    use crate::heightfield::Heightfield;
    use crate::sim::{Event, PadState};
    use crate::unit::UnitSpec;

    fn zone() -> Region {
        Region::sphere(Vec3::ZERO, 5.0)
    }

    #[test]
    fn a_region_name_gives_its_rate_and_scales() {
        let d = DamageRegion::parse(
            "damageregion damagerate=900 personscale=100 animalscale=2 droidscale=3 vehiclescale=4",
            zone(),
        )
        .unwrap();
        assert_eq!(d.rate, 900.0);
        assert_eq!(d.scales, [100.0, 2.0, 3.0, 4.0, 0.0, 0.0, 0.0]);
        // The shortest prefix that names one key is enough; `building` alone is
        // three keys, and is not taken.
        let d = DamageRegion::parse("Damage da=20 p=1 building=7 junk", zone()).unwrap();
        assert_eq!(d.rate, 20.0);
        assert_eq!(d.scales, [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(DamageRegion::parse("deathregion damagerate=9", zone()).is_none());
    }

    fn ground(s: &mut Sim) {
        s.heightfield = Some(Heightfield {
            size: 2,
            unit: 400.0,
            offset_x: 200.0,
            offset_z: 200.0,
            heights: vec![0.0; 4],
        });
    }

    #[test]
    fn inside_a_region_a_soldier_loses_rate_by_scale_per_second_and_dies_unattributed() {
        let mut s = Sim::empty(1);
        ground(&mut s);
        s.damage_regions =
            vec![DamageRegion::parse("damage damagerate=1 personscale=50", zone()).unwrap()];
        let spec = |x: f32| UnitSpec::trooper(0, Vec3::new(x, 0.0, 0.0));
        let inside = s.spawn(&spec(0.0)).unwrap();
        let outside = s.spawn(&spec(50.0)).unwrap();
        let start = s.unit(inside).unwrap().health.cur;
        for _ in 0..crate::TICK_HZ {
            s.step(&[PadState::default(), PadState::default()]);
        }
        let lost = start - s.unit(inside).unwrap().health.cur;
        assert!((lost - 50.0).abs() < 0.01, "50 per second, took {lost}");
        assert_eq!(s.unit(outside).unwrap().health.cur, start);
        s.damage_regions[0].rate = 100_000.0;
        s.step(&[PadState::default(), PadState::default()]);
        assert!(s.unit(inside).is_none(), "dead");
        assert!(s.events.iter().any(|e| matches!(
            e,
            Event::EnvDeath {
                cause: DeathCause::DamageRegion,
                ..
            }
        )));
        assert_eq!(s.unit(outside).unwrap().health.cur, start);
    }

    #[test]
    fn the_invincible_cheat_and_an_unnamed_scale_spare_a_soldier() {
        let mut s = Sim::empty(1);
        ground(&mut s);
        s.damage_regions =
            vec![DamageRegion::parse("damage damagerate=100 droidscale=1", zone()).unwrap()];
        let h = s.spawn(&UnitSpec::trooper(0, Vec3::ZERO)).unwrap();
        let start = s.unit(h).unwrap().health.cur;
        s.step(&[PadState::default()]);
        assert_eq!(s.unit(h).unwrap().health.cur, start, "no person scale");

        let mut s = Sim::empty(1);
        ground(&mut s);
        s.damage_regions =
            vec![DamageRegion::parse("damage damagerate=100 personscale=1", zone()).unwrap()];
        s.cheats.invincible = true;
        let h = s.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        s.step(&[PadState::default()]);
        assert_eq!(s.unit(h).unwrap().health.cur, s.unit(h).unwrap().health.max);
        assert!(!s.in_damage_region(s.unit(h).unwrap()), "spared: no choke");
    }

    #[test]
    fn the_voice_asks_who_the_region_hurts_and_reads_nothing_else() {
        let mut s = Sim::empty(1);
        ground(&mut s);
        s.damage_regions =
            vec![DamageRegion::parse("damage damagerate=1 personscale=5", zone()).unwrap()];
        let spec = |x: f32| UnitSpec::trooper(0, Vec3::new(x, 0.0, 0.0));
        let inside = s.spawn(&spec(0.0)).unwrap();
        let outside = s.spawn(&spec(50.0)).unwrap();
        let hash = s.hash();
        assert!(s.in_damage_region(s.unit(inside).unwrap()));
        assert!(!s.in_damage_region(s.unit(outside).unwrap()));
        assert_eq!(s.hash(), hash);
        let start = s.unit(inside).unwrap().health.cur;
        s.step(&[PadState::default(), PadState::default()]);
        assert!(
            s.unit(inside).unwrap().health.cur < start,
            "the same soldier is hurt"
        );
    }

    #[test]
    fn a_soldiers_sphere_touches_a_box_below_his_feet_as_on_the_ps2() {
        // BF2 Mustafar's steam box, top y 75.51; live, the first hit came with the
        // feet 0.43-0.67 m over it.
        let boxy = Region::from_rows(
            "box",
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [0.0, 71.067, 0.0],
            [2.646, 4.446, 2.733],
        )
        .unwrap();
        let (lift, radius) = soldier_blast_sphere(crate::soldier::Stance::Stand);
        let at = |feet: f32| boxy.touches_sphere(Vec3::new(0.0, feet + lift, 0.0), radius);
        assert!(at(75.513 + 0.43));
        assert!(!at(75.513 + 0.47));
        assert!(boxy.touches_sphere(Vec3::new(2.646 + 1.0, 71.0, 0.0), 1.1));
        assert!(!boxy.touches_sphere(Vec3::new(2.646 + 1.0, 71.0, 0.0), 0.9));
    }

    #[test]
    fn a_vehicle_takes_its_scale_and_a_zero_scale_is_no_hit() {
        let mut s = Sim::empty(1);
        ground(&mut s);
        let h = s.spawn_vehicle(&crate::vehicle::VehicleSpec {
            kind: crate::vehicle::VehicleKind::Hover,
            class: 0,
            home_team: None,
            neutral_when_empty: true,
            spawn_pad: None,
            pos: Vec3::ZERO,
            yaw: 0.0,
            max_health: 100.0,
            health_type: crate::weapon::HealthType::Vehicle,
            seats: vec![crate::vehicle::SeatKind::Pilot],
        });
        let start = s.vehicle(h).unwrap().health.cur;
        s.damage_regions =
            vec![DamageRegion::parse("damage damagerate=30 personscale=1", zone()).unwrap()];
        s.step(&[]);
        assert_eq!(s.vehicle(h).unwrap().health.cur, start);
        assert!(!s
            .events
            .iter()
            .any(|e| matches!(e, Event::VehicleHit { .. })));
        s.damage_regions =
            vec![DamageRegion::parse("damage damagerate=30 vehiclescale=2", zone()).unwrap()];
        s.step(&[]);
        assert!((start - s.vehicle(h).unwrap().health.cur - 2.0).abs() < 0.01);
    }
}
