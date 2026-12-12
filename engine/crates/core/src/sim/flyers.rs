//! Flyer/world integration. Flight equations are in vehicle::flyer; this
//! adapter supplies terrain/building rays without inventing a floor in space.

use super::Sim;
use crate::collision::{HullFilter, Layers};
use crate::fmath::FloatExt;
use crate::vehicle::flyer::{self, FlightPhase, FlyerEnvironment, LandingSurface};
use crate::vehicle::{SeatKind, VehicleHandle, VehicleKind};
use glam::Vec3;

const PILOT_REPAIR_MIN_HEALTH: f32 = 1400.0;

/// Mission inputs, separate from the soldier ceiling. Both bands default to
/// −200..200 on PS2; the mission's four Set*FlyHeight calls replace them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightLimits {
    pub player: [f32; 2],
    pub ai: [f32; 2],
}

impl Default for FlightLimits {
    fn default() -> Self {
        Self {
            player: [-200.0, 200.0],
            ai: [-200.0, 200.0],
        }
    }
}

impl Sim {
    pub fn flyer_region_coverage(&self, vehicle: &crate::vehicle::Vehicle) -> (bool, bool) {
        let sphere = self
            .blast_setup
            .get(vehicle.class as usize)
            .and_then(Option::as_ref);
        let center = sphere.map_or(vehicle.pos, |s| vehicle.pos + vehicle.rot * s.sphere_centre);
        let radius = sphere.map_or(0.0, |s| s.sphere_radius.fmax(0.0));
        self.landing_coverage(center, radius)
    }

    /// The environment a flyer or a guided rocket flies in: its flight band,
    /// landing-region coverage and ground contact.
    pub(super) fn flyer_environment(
        &self,
        human: bool,
        coverage: (bool, bool),
        ground: Option<LandingSurface>,
        player_aboard: bool,
        crash_random: [f32; 4],
    ) -> FlyerEnvironment {
        let [min_height, max_height] = if human {
            self.flight_limits.player
        } else {
            self.flight_limits.ai
        };
        let (in_landing_region, almost_inside_landing_region) = coverage;
        FlyerEnvironment {
            ground,
            min_height,
            max_height,
            in_landing_region,
            almost_inside_landing_region,
            require_landing_region: !self.landing_regions.is_empty(),
            player_aboard,
            crash_random,
        }
    }

    pub(super) fn landing_coverage(&self, center: Vec3, radius: f32) -> (bool, bool) {
        let mut touches = false;
        let mut inside = false;
        for region in &self.landing_regions {
            if region.contains(center) || (radius > 0.0 && region.touches_sphere(center, radius)) {
                touches = true;
                inside = region.almost_contains_sphere(center, radius);
            }
        }
        (touches, inside)
    }

    pub(crate) fn flyer_ground(
        &self,
        origin: Vec3,
        handle: VehicleHandle,
    ) -> Option<LandingSurface> {
        let mut surface = self.heightfield.as_ref().and_then(|hf| {
            let height = hf.height_at(origin.x, origin.z);
            ((0.0..=1024.0).contains(&(origin.y - height))
                && !self.collision.is_cut(Vec3::new(origin.x, height, origin.z)))
            .then(|| LandingSurface {
                height,
                normal: hf.normal_at(origin.x, origin.z).into(),
                can_land: true,
            })
        });
        if let Some(hit) = self.collision.ray_with(
            origin,
            Vec3::NEG_Y,
            1024.0,
            Layers::VEHICLE,
            HullFilter::except(Some(handle)),
        ) {
            let height = origin.y - hit.t;
            if surface.is_none_or(|s| height > s.height) {
                surface = Some(LandingSurface {
                    height,
                    normal: hit.normal,
                    can_land: true,
                });
            }
        }
        surface
    }

    pub(super) fn tick_flyers(&mut self, dt: f32) {
        self.fly_flyers(dt);
    }

    fn fly_flyers(&mut self, dt: f32) {
        for i in 0..self.vehicles.len() {
            let v = &self.vehicles[i];
            if !v.alive || v.kind != VehicleKind::Flyer || v.world_animated {
                continue;
            }
            let handle = VehicleHandle {
                index: i as u32,
                gen: v.gen,
            };
            if v.flyer.phase == FlightPhase::Crashed {
                let killer = v.flyer.damager;
                self.destroy_vehicle(handle, killer);
                continue;
            }
            // A bot-flown craft stuck in flight is destroyed in every mode,
            // as both PS2 fly agents kill a stuck craft (re-space-assault
            // §10); a ticket each rider, and its pad is freed.
            if v.flyer.ai.wedges >= crate::ai::flyer_drive::WEDGED_GIVEUP
                && v.flyer.phase != FlightPhase::Landed
            {
                self.destroy_vehicle(handle, None);
                continue;
            }
            self.vehicle_regen(i, dt);
            self.start_side_roll(i);
            let v = &self.vehicles[i];
            let crashing = v.flyer.phase == FlightPhase::Falling;
            let crash_random = if crashing {
                [
                    self.lcg.unit(),
                    self.lcg.unit(),
                    self.lcg.unit(),
                    self.lcg.unit(),
                ]
            } else {
                [0.0; 4]
            };
            let endurance = self.driver_medal(i, super::awards::ENDURANCE_MEDAL);
            let v = &self.vehicles[i];
            let player_aboard = v.seats.iter().any(|s| {
                s.occupant
                    .and_then(|o| self.unit(o))
                    .is_some_and(|u| u.is_human())
            });
            let Some(p) = self
                .flyer_params
                .get(v.class as usize)
                .and_then(Option::as_ref)
            else {
                continue;
            };
            let boosted;
            let p = if endurance {
                boosted = flyer::FlyerParams {
                    energy_auto_restore: super::awards::endurance_rate(p.energy_auto_restore),
                    ..p.clone()
                };
                &boosted
            } else {
                p
            };
            let from = v.pos;
            let env = self.flyer_environment(
                v.input.human,
                self.flyer_region_coverage(v),
                self.flyer_ground(from, handle),
                player_aboard,
                crash_random,
            );
            let row = super::flyer_contact::FlyerRow::of(p);
            // The BF2 spline follower runs in Flying only. Give a permitted
            // landing toggle to the flight state machine before it advances
            // the spline and consumes the button edge (B2 FUN_00202880).
            let landing_requested =
                v.input.jump && !v.flyer.jump_was_down && env.permits_bf2_landing();
            if p.bf2
                && !v.input.human
                && v.flyer.phase == FlightPhase::Flying
                && v.flyer.ai.curve.is_some()
                && !landing_requested
            {
                let time = self.tick as f32 * dt;
                let ground_map = self.ground_flyer_map;
                let p = p.clone();
                flyer::spline_step(&mut self.vehicles[i], &p, ground_map, time, dt);
                self.flyer_contact(i, handle, from, row);
                continue;
            }
            let watch_maneuver = v.input.human && v.flyer.active_maneuver().is_none();
            flyer::step(&mut self.vehicles[i], p, env, dt);
            let v = &self.vehicles[i];
            if watch_maneuver && v.flyer.active_maneuver().is_some() {
                if let Some(pilot) = v.pilot_seat().and_then(|seat| seat.occupant) {
                    self.apply_maneuver_evasion(pilot);
                }
            }
            self.flyer_contact(i, handle, from, row);
        }
    }

    fn start_side_roll(&mut self, i: usize) {
        let v = &mut self.vehicles[i];
        let Some(side) = v.flyer.ai.trick.take() else {
            return;
        };
        let Some(p) = self
            .flyer_params
            .get(v.class as usize)
            .and_then(Option::as_ref)
        else {
            return;
        };
        let was = v.flyer.in_roll;
        flyer::side_roll(&mut v.flyer, p, side);
        if !was && v.flyer.in_roll {
            if let Some(h) = v.seats.iter().find_map(|s| s.occupant) {
                self.apply_maneuver_evasion(h);
            }
        }
    }

    // The original invokes the controller's evasion response at the start
    // of a stunt (B2 FUN_00208e28, 120156–120159).
    fn apply_maneuver_evasion(&mut self, pilot: crate::unit::UnitHandle) {
        let floor = self
            .unit(pilot)
            .map_or(0.0, |u| self.enemy_skill_of(u.team).err_floor);
        if let Some(u) = self.units.get_mut(pilot.index as usize) {
            u.aim.trick(floor);
        }
    }

    /// The repair a second of a BF2 pilot-class rider driving vehicle slot
    /// `i`, a flyer of over 1400 maximum health (`re-space-assault.md`);
    /// None when the rule does not hold.
    fn pilot_skill_rate(&self, i: usize) -> Option<f32> {
        let v = &self.vehicles[i];
        let p = self
            .flyer_params
            .get(v.class as usize)
            .and_then(Option::as_ref)?;
        let piloted = v
            .seats
            .first()
            .filter(|s| s.kind == SeatKind::Pilot)
            .and_then(|s| s.occupant)
            .and_then(|o| self.unit(o))
            .is_some_and(|u| u.spec.consts.pilot_skill);
        (p.bf2 && v.kind == VehicleKind::Flyer && v.health.max > PILOT_REPAIR_MIN_HEALTH && piloted)
            .then_some(v.health.max * p.pilot_repair_scale)
    }

    /// One tick of vehicle slot `i`'s self-repair while it is driven: by a
    /// BF2 pilot in a big flyer, or by a holder of the Technician award
    /// (medal 3) in any hover, walker or flyer, at its class's
    /// `PilotSkillRepairScale` of maximum health a second. One count, not
    /// two: the PS2 adds the rate once when either holds (B2 `FUN_002f5478`
    /// 283804, 283897; `FUN_00269410`). Never while a flyer falls.
    /// `[ours]` The PS2 counts the rider when he boards; this asks every
    /// tick, so a cheat toggled in a seat applies at once.
    pub(super) fn vehicle_regen(&mut self, i: usize, dt: f32) {
        let v = &self.vehicles[i];
        if !v.alive
            || !matches!(
                v.kind,
                VehicleKind::Hover | VehicleKind::Walker | VehicleKind::Flyer
            )
            || v.health.cur <= 0.0
            || v.health.cur >= v.health.max
            || (v.kind == VehicleKind::Flyer && v.flyer.phase == FlightPhase::Falling)
        {
            return;
        }
        let rate = match self.pilot_skill_rate(i) {
            Some(rate) => rate,
            None if self.driver_medal(i, super::awards::TECHNICIAN_MEDAL) => {
                let scale = self
                    .repair_scale
                    .get(v.class as usize)
                    .copied()
                    .unwrap_or(super::awards::DEFAULT_REPAIR_SCALE);
                v.health.max * scale
            }
            None => return,
        };
        let health = &mut self.vehicles[i].health;
        health.cur = (health.cur + rate * dt).fmin(health.max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{buttons, Event, PadState};
    use crate::unit::UnitSpec;
    use crate::vehicle::flyer::FlyerParams;
    use crate::vehicle::{SeatKind, VehicleSpec};
    use crate::weapon::HealthType;

    fn world() -> (Sim, VehicleHandle) {
        world_with(UnitSpec::player)
    }

    fn world_with(pilot: fn(u8, Vec3) -> UnitSpec) -> (Sim, VehicleHandle) {
        let mut sim = Sim::empty(42);
        sim.heightfield = Some(crate::sim::tests::flat_ground());
        sim.flyer_params = vec![Some(FlyerParams {
            landed_height: 1.0,
            takeoff_height: 2.5,
            takeoff_time: 1.0,
            acceleration: 30.0,
            min_speed: 20.0,
            mid_speed: 50.0,
            max_speed: 82.0,
            ..FlyerParams::default()
        })];
        let pos = Vec3::new(0.0, 1.0, 0.0);
        let h = sim.spawn_vehicle(&VehicleSpec {
            kind: VehicleKind::Flyer,
            class: 0,
            home_team: Some(0),
            neutral_when_empty: true,
            spawn_pad: None,
            pos,
            yaw: 0.0,
            max_health: 1000.0,
            health_type: HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        });
        let pilot = sim.spawn(&pilot(0, pos)).unwrap();
        assert!(sim.seat_unit(pilot, h, 0));
        (sim, h)
    }

    #[test]
    fn a_bot_spline_yields_to_an_eligible_landing_request() {
        use crate::region::Region;

        for eligible in [false, true] {
            let (mut sim, h) = world_with(UnitSpec::trooper);
            sim.flyer_params[0].as_mut().unwrap().bf2 = true;
            let pos = Vec3::new(0.0, 10.0, 0.0);
            let region_center = if eligible { pos } else { pos + 50.0 * Vec3::X };
            sim.landing_regions
                .push(Region::sphere(region_center, 15.0));
            let craft = sim.vehicle_mut(h).unwrap();
            craft.pos = pos;
            craft.flyer.phase = FlightPhase::Flying;
            craft.flyer.ai.curve = Some([pos - Vec3::Z, pos, pos + Vec3::Z, pos + 2.0 * Vec3::Z]);
            craft.input.jump = true;

            sim.tick_flyers(crate::TICK_DT);

            let expected = if eligible {
                FlightPhase::Landing
            } else {
                FlightPhase::Flying
            };
            assert_eq!(
                sim.vehicle(h).unwrap().flyer.phase,
                expected,
                "eligible={eligible}"
            );
        }
    }

    /// The energy award (Endurance) refills the flyer its holder pilots at
    /// 1.5 x; a bot pilot gets nothing.
    #[test]
    fn the_energy_regen_award_refills_the_pilots_flyer_1_5x() {
        let gain = |on: bool, bot: bool| {
            let (mut s, h) = world_with(if bot {
                UnitSpec::trooper
            } else {
                UnitSpec::player
            });
            if let Some(p) = s.flyer_params[0].as_mut() {
                p.bf2 = true;
                p.energy_auto_restore = 10.0;
            }
            s.cheats.energy_award = on;
            let f = &mut s.vehicle_mut(h).unwrap().flyer;
            f.initialized = true;
            f.energy = 10.0;
            for _ in 0..15 {
                s.tick_flyers(crate::TICK_DT);
            }
            s.vehicle(h).unwrap().flyer.energy - 10.0
        };
        let plain = gain(false, false);
        assert!((plain - 5.0).abs() < 0.01, "{plain}");
        assert!((gain(true, false) - 7.5).abs() < 0.01);
        assert!((gain(true, true) - 5.0).abs() < 0.01, "a bot");
    }

    #[test]
    fn player_pad_takes_off_and_replays_through_the_normal_tick() {
        let (mut a, h) = world();
        let (mut b, _) = world();
        for t in 0..300 {
            let pad = PadState {
                buttons: if t < 90 { buttons::JUMP } else { 0 },
                ly: if t > 150 { i16::MAX } else { 0 },
                ..PadState::default()
            };
            a.step(&[pad]);
            b.step(&[pad]);
            assert_eq!(a.hash(), b.hash(), "tick {t}");
        }
        let v = a.vehicle(h).unwrap();
        assert_eq!(v.flyer.phase, FlightPhase::Flying);
        assert!(v.pos.y > 3.5 && v.pos.z > 100.0);
        assert!((v.vel.length() - 82.0).abs() < 0.01);
        let pilot = v.seats[0].occupant.unwrap();
        assert_eq!(a.unit(pilot).unwrap().soldier.pos, v.pos);
    }

    fn stunt_world() -> (Sim, VehicleHandle) {
        let (mut sim, h) = world();
        sim.heightfield = None;
        let p = sim.flyer_params[0].as_mut().unwrap();
        p.bf2 = true;
        p.trick_roll_speed = 6.0;
        p.trick_flip_speed = 4.0;
        p.trick_side_strafe = 25.0;
        p.energy_auto_restore = 0.0;
        p.velocity_filter = 8.0;
        let v = sim.vehicle_mut(h).unwrap();
        v.pos = Vec3::Y * 75.0;
        v.vel = Vec3::Z * 50.0;
        v.flyer.phase = FlightPhase::Flying;
        v.flyer.lift = 1.0;
        v.flyer.initialized = true;
        (sim, h)
    }

    #[test]
    fn player_maneuver_rolls_to_either_side_through_normal_pads() {
        for (side, button) in [(-1.0, buttons::ROLL_STANCE), (1.0, buttons::FLYER_TRICK)] {
            let (mut sim, h) = stunt_world();
            let idle = PadState::default();
            sim.step(&[PadState {
                buttons: button,
                ..idle
            }]);
            sim.step(&[PadState {
                rx: PadState::quantize(side),
                ..idle
            }]);
            let v = sim.vehicle(h).unwrap();
            assert_eq!(v.flyer.energy, 85.0);
            assert!(v.flyer.in_roll);
            assert_eq!(v.flyer.side_roll, Vec3::X * side);
            for _ in 0..120 {
                sim.step(&[idle]);
            }
            let v = sim.vehicle(h).unwrap();
            assert!(!v.flyer.in_roll);
            assert_eq!(v.flyer.energy, 85.0);
            assert!(v.pos.x * side < -10.0, "{:?}", v.pos);
            assert!((flyer::untilted(v) * Vec3::Z).dot(Vec3::Z) > 0.99);
        }
    }

    #[test]
    fn player_maneuver_reversal_replays_and_exits_in_opposite_heading() {
        for inputs in [
            vec![PadState {
                buttons: buttons::FLYER_REVERSE,
                ..PadState::default()
            }],
            vec![
                PadState {
                    buttons: buttons::ROLL_STANCE,
                    ..PadState::default()
                },
                PadState::default(),
                PadState {
                    buttons: buttons::ROLL_STANCE,
                    ..PadState::default()
                },
                PadState {
                    rx: i16::MAX,
                    ..PadState::default()
                },
            ],
        ] {
            let (mut a, h) = stunt_world();
            let (mut b, _) = stunt_world();
            for pad in inputs
                .into_iter()
                .chain(std::iter::repeat_n(PadState::default(), 180))
            {
                a.step(&[pad]);
                b.step(&[pad]);
                assert_eq!(a.hash(), b.hash(), "tick {}", a.tick);
            }
            let v = a.vehicle(h).unwrap();
            assert_eq!(v.flyer.energy, 50.0);
            assert!((flyer::untilted(v) * Vec3::Z).dot(Vec3::NEG_Z) > 0.99);
            assert!(v.vel.z < -45.0 && (v.rot * Vec3::Y).y > 0.9, "{v:?}");
        }
    }

    #[test]
    fn player_maneuvers_respect_landing_coverage_and_disabled_classes() {
        let stunt = PadState {
            buttons: buttons::ROLL_STANCE,
            rx: i16::MAX,
            ..PadState::default()
        };
        let reverse = PadState {
            buttons: buttons::FLYER_REVERSE,
            ..PadState::default()
        };
        for pad in [stunt, reverse] {
            for (reason, energy) in [
                ("landing coverage", 100.0),
                ("BF1 airframe", 100.0),
                ("stunts disabled", 100.0),
                ("energy depleted", 0.0),
            ] {
                let (mut sim, h) = stunt_world();
                let params = sim.flyer_params[0].as_mut().unwrap();
                match reason {
                    "landing coverage" => sim
                        .landing_regions
                        .push(crate::region::Region::sphere(Vec3::Y * 75.0, 50.0)),
                    "BF1 airframe" => params.bf2 = false,
                    "stunts disabled" => params.trick_drain = 0.0,
                    _ => {
                        let state = &mut sim.vehicle_mut(h).unwrap().flyer;
                        state.drained = true;
                        state.energy = energy;
                    }
                }
                sim.step(&[pad]);
                let f = &sim.vehicle(h).unwrap().flyer;
                assert_eq!(f.energy, energy, "{reason}");
                assert!(!f.in_roll, "{reason}");
            }
        }
    }

    /// BF1 Bespin's kill floor is 24 m under its decks and its mission lets a
    /// pilot fly to y -200. He flies under it and lives; the craft he leaves
    /// there is falling, and the floor takes it.
    #[test]
    fn a_crewed_flyer_flies_under_the_kill_floor_and_an_empty_one_does_not() {
        let (mut sim, h) = world();
        sim.kill_floor = Some(50.0);
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        let v = sim.vehicle_mut(h).unwrap();
        v.pos.y = 30.0;
        v.flyer.phase = FlightPhase::Flying;
        for _ in 0..10 {
            sim.step(&[PadState::default()]);
        }
        assert!(sim.vehicle(h).is_some(), "the crewed craft is flying");
        assert!(sim.unit(pilot).is_some_and(|u| u.alive), "its pilot lives");
        sim.unseat_unit(pilot);
        sim.step(&[PadState::default()]);
        assert!(sim.vehicle(h).is_none(), "the empty craft is falling");
        assert!(sim.unit(pilot).is_none_or(|u| !u.alive), "and he is out");
    }

    /// A gunner left alone is not flying the craft: with no ground under it (BF1
    /// Bespin) it falls until the floor takes it, or its pad makes no other.
    #[test]
    fn a_craft_with_only_a_gunner_falls_to_the_kill_floor() {
        let (mut sim, h) = world();
        sim.heightfield = None;
        sim.kill_floor = Some(50.0);
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.unseat_unit(pilot);
        let v = sim.vehicle_mut(h).unwrap();
        v.seats.push(crate::vehicle::Seat {
            kind: crate::vehicle::SeatKind::Gunner(0),
            occupant: None,
        });
        v.pos.y = 30.0;
        v.flyer.phase = FlightPhase::Flying;
        let gunner = sim
            .spawn(&UnitSpec::trooper(0, Vec3::new(0.0, 30.0, 0.0)))
            .unwrap();
        assert!(sim.seat_unit(gunner, h, 1));
        for _ in 0..30 {
            sim.step(&[PadState::default()]);
        }
        assert!(sim.vehicle(h).is_none(), "nobody is flying it");
    }

    fn bf2_world(has_chunks: bool) -> (Sim, VehicleHandle) {
        let (mut sim, h) = world();
        let p = sim.flyer_params[0].as_mut().unwrap();
        p.bf2 = true;
        p.has_chunks = has_chunks;
        p.trick_roll_speed = 6.0;
        p.level_filter = 1.5;
        let v = sim.vehicle_mut(h).unwrap();
        v.pos = Vec3::new(0.0, 80.0, 0.0);
        v.vel = Vec3::new(0.0, 0.0, 50.0);
        v.flyer.lift = 1.0;
        v.flyer.initialized = true;
        v.flyer.phase = FlightPhase::Flying;
        (sim, h)
    }

    fn lethal() -> crate::weapon::DamageDesc {
        crate::vehicle::collision_desc(1.0e6)
    }

    #[test]
    fn a_bf2_ship_out_of_hull_tumbles_then_blows_up_and_pays_its_killer() {
        let (mut sim, h) = bf2_world(true);
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        let killer = sim
            .spawn(&UnitSpec::trooper(1, Vec3::new(50.0, 1.0, 0.0)))
            .unwrap();
        sim.damage_vehicle(h, &lethal(), 1.0, Some((killer, 1)));
        let v = sim.vehicle(h).expect("it does not vanish at zero hull");
        assert_eq!(v.flyer.phase, FlightPhase::Falling);
        assert!(!v.health.alive());
        assert!(
            (0.2..2.2).contains(&v.flyer.crash_timer),
            "{}",
            v.flyer.crash_timer
        );
        assert!(
            sim.unit(pilot).is_some_and(|u| u.alive),
            "aboard until the end"
        );
        let forward = v.rot * Vec3::Z;
        let mut spun = 0.0f32;
        let mut seen = None;
        for t in 0..(3 * crate::TICK_HZ) {
            sim.step(&[PadState::default()]);
            for e in &sim.events {
                if let Event::VehicleDestroyed {
                    vehicle, killer, ..
                } = e
                {
                    assert_eq!(*vehicle, h);
                    seen = Some((t, *killer));
                }
            }
            if let Some(v) = sim.vehicle(h) {
                spun = spun.max(1.0 - (v.rot * Vec3::Z).dot(forward));
            }
            if seen.is_some() {
                break;
            }
        }
        let (t, paid) = seen.expect("it blows up on its timer");
        assert!(t as f32 * crate::TICK_DT <= 2.3, "{t}");
        assert_eq!(paid, Some(killer));
        assert!(spun > 0.0, "it tumbles");
        assert!(
            sim.unit(pilot).is_none_or(|u| !u.alive),
            "the crew goes with it"
        );
    }

    /// The stuck kill runs with no space mode installed (a Conquest round):
    /// a craft wedged too often in flight is destroyed and its pilot costs
    /// a ticket; a parked one is left alone.
    #[test]
    fn a_wedged_ship_in_flight_dies_in_any_mode_and_a_parked_one_does_not() {
        use crate::ai::flyer_drive::WEDGED_GIVEUP;
        let (mut sim, h) = bf2_world(true);
        assert!(!sim.space_round());
        sim.vehicle_mut(h).unwrap().flyer.ai.wedges = WEDGED_GIVEUP;
        let tickets = sim.battle.teams[0].tickets();
        sim.step(&[PadState::default()]);
        assert!(sim.vehicle(h).is_none(), "destroyed");
        assert_eq!(sim.battle.teams[0].tickets(), tickets - 1);

        let (mut sim, h) = bf2_world(true);
        let v = sim.vehicle_mut(h).unwrap();
        v.flyer.phase = FlightPhase::Landed;
        v.flyer.ai.wedges = WEDGED_GIVEUP;
        sim.step(&[PadState::default()]);
        assert!(sim.vehicle(h).is_some(), "parked");
    }

    #[test]
    fn a_bf2_ship_without_chunks_waits_for_contact() {
        let (mut sim, h) = bf2_world(false);
        sim.damage_vehicle(h, &lethal(), 1.0, None);
        assert_eq!(sim.vehicle(h).unwrap().flyer.crash_timer, 600.0);
    }

    #[test]
    fn a_landed_bf2_ship_blows_up_where_it_stands() {
        let (mut sim, h) = bf2_world(true);
        sim.vehicle_mut(h).unwrap().flyer.phase = FlightPhase::Landed;
        sim.damage_vehicle(h, &lethal(), 1.0, None);
        assert!(sim.vehicle(h).is_none());
    }

    #[test]
    fn a_bf2_ship_left_empty_blows_up_half_a_second_later() {
        let (mut sim, h) = bf2_world(true);
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.unseat_unit(pilot);
        sim.step(&[PadState::default()]);
        let v = sim.vehicle(h).unwrap();
        assert_eq!(v.flyer.phase, FlightPhase::Falling);
        assert!(!v.health.alive());
        for _ in 0..(crate::TICK_HZ * 3 / 4) {
            sim.step(&[PadState::default()]);
        }
        assert!(sim.vehicle(h).is_none());
    }

    #[test]
    fn never_crash_keeps_an_empty_bf2_ship_flying() {
        let (mut sim, h) = bf2_world(true);
        sim.flyer_params[0]
            .as_mut()
            .unwrap()
            .never_crash_when_unpiloted = true;
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.unseat_unit(pilot);
        for _ in 0..crate::TICK_HZ {
            sim.step(&[PadState::default()]);
        }
        let v = sim.vehicle(h).unwrap();
        assert!(v.health.alive());
        assert_eq!(v.flyer.phase, FlightPhase::Flying);
    }

    #[test]
    fn a_crashing_ship_keeps_rolling_past_the_wrap() {
        let (mut sim, h) = bf2_world(true);
        sim.damage_vehicle(h, &lethal(), 1.0, None);
        sim.vehicle_mut(h).unwrap().flyer.crash_timer = 100.0;
        let mut wrapped = false;
        let mut last = 0.0f32;
        for _ in 0..(2 * crate::TICK_HZ) {
            sim.step(&[PadState::default()]);
            let Some(v) = sim.vehicle(h) else {
                break;
            };
            wrapped |= (v.flyer.crash_roll - last).abs() > std::f32::consts::PI;
            last = v.flyer.crash_roll;
            assert!(v.flyer.crash_roll.abs() <= std::f32::consts::PI);
        }
        assert!(wrapped, "6 rad/s turns past pi inside two seconds");
    }

    /// 12 m up at cruise with its pilot gone: the long shallow glide a craft
    /// makes after its pilot leaves.
    fn abandoned() -> (Sim, VehicleHandle) {
        let (mut sim, h) = world();
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.unseat_unit(pilot);
        let v = sim.vehicle_mut(h).unwrap();
        v.pos = Vec3::new(0.0, 12.0, 0.0);
        v.flyer.phase = FlightPhase::Falling;
        v.vel = Vec3::new(0.0, 0.0, 50.0);
        (sim, h)
    }

    #[test]
    fn an_empty_craft_is_destroyed_where_it_comes_down() {
        let (mut sim, h) = abandoned();
        for _ in 0..(60 * crate::TICK_HZ) {
            sim.step(&[PadState::default()]);
            match sim.vehicle(h).filter(|v| v.alive) {
                Some(v) => assert!(v.pos.y >= 0.0, "tick {}: {:?}", sim.tick, v.pos),
                None => return,
            }
        }
        panic!("still falling after a minute");
    }

    #[test]
    fn a_shallow_flying_descent_stays_over_the_terrain() {
        let (mut sim, h) = world();
        for t in 0..150 {
            sim.step(&[PadState {
                buttons: if t == 0 { buttons::JUMP } else { 0 },
                ..PadState::default()
            }]);
        }
        let v = sim.vehicle_mut(h).unwrap();
        assert_eq!(v.flyer.phase, FlightPhase::Flying);
        // 1 degree down, a hand above the ground: 2.7 m a tick, 5 cm down.
        v.rot = crate::vehicle::hover::quat_x(0.0175);
        v.pos = Vec3::new(0.0, 0.25, 0.0);
        v.vel = v.rot * Vec3::Z * 82.0;
        for _ in 0..30 {
            sim.step(&[PadState::default()]);
            let v = sim.vehicle(h).unwrap();
            assert!(v.pos.y >= 0.0, "tick {}: {:?}", sim.tick, v.pos);
        }
    }

    fn over_the_line(bf2: bool) -> (Sim, VehicleHandle) {
        let (mut sim, h) = world();
        sim.flyer_params[0].as_mut().unwrap().bf2 = bf2;
        sim.ground_rules = if bf2 {
            crate::soldier::GroundRules::Bf2
        } else {
            crate::soldier::GroundRules::Bf1
        };
        sim.boundary
            .add_shape(&[[-50.0, -50.0], [-50.0, 50.0], [50.0, 50.0], [50.0, -50.0]]);
        sim.vehicle_mut(h).unwrap().pos.x = 80.0;
        (sim, h)
    }

    /// The pilot's own countdown (`Sim::tick_boundary`).
    fn left(sim: &Sim, h: VehicleHandle) -> Option<f32> {
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.unit(pilot).and_then(|u| u.leaving)
    }

    /// The whole countdown from outside: BF1 10 s, BF2 6.5 s; the pilot dies of it and
    /// his craft, outside too, goes with him. The PS2 took 300 and 196 updates
    /// (`re-boundary.md` M2).
    #[test]
    fn a_flyer_outside_the_boundary_is_destroyed_at_the_games_time() {
        for (bf2, updates) in [(false, 300), (true, 196)] {
            let (mut sim, h) = over_the_line(bf2);
            let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
            for t in 1..updates {
                sim.step(&[PadState::default()]);
                assert!(sim.vehicle(h).is_some(), "bf2 {bf2} update {t}");
                assert!(sim.is_leaving(pilot), "bf2 {bf2} update {t}");
            }
            sim.step(&[PadState::default()]);
            assert!(sim.vehicle(h).is_none(), "bf2 {bf2}");
            assert!(sim.unit(pilot).is_none());
            assert!(sim.events.iter().any(|e| matches!(e,
                crate::sim::Event::EnvDeath { unit, cause: crate::sim::DeathCause::Boundary }
                    if *unit == pilot)));
        }
    }

    #[test]
    fn coming_back_inside_starts_the_next_countdown_from_full() {
        let (mut sim, h) = over_the_line(true);
        for _ in 0..90 {
            sim.step(&[PadState::default()]);
        }
        assert!(left(&sim, h).unwrap() < 4.0);
        sim.vehicle_mut(h).unwrap().pos.x = 0.0;
        sim.step(&[PadState::default()]);
        assert_eq!(left(&sim, h), None);
        sim.vehicle_mut(h).unwrap().pos.x = 80.0;
        sim.step(&[PadState::default()]);
        assert!(left(&sim, h).unwrap() > 6.4);
    }

    /// The countdown is the crew member's: a pilot who jumps out outside keeps
    /// counting down on foot and dies on time, and the empty craft is not tested.
    #[test]
    fn a_flyer_jump_out_keeps_the_countdown_on_the_unit() {
        let (mut sim, h) = over_the_line(true);
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        for _ in 0..60 {
            sim.step(&[PadState::default()]);
        }
        let before = sim.unit(pilot).unwrap().leaving.unwrap();
        sim.unseat_unit(pilot);
        sim.unit_mut(pilot).unwrap().soldier.pos = Vec3::new(80.0, 0.0, 0.0);
        sim.step(&[PadState::default()]);
        let after = sim.unit(pilot).unwrap().leaving.unwrap();
        assert!(after < before, "{before} -> {after}: not restarted");
        for _ in 61..195 {
            sim.step(&[PadState::default()]);
            assert!(sim.unit(pilot).is_some(), "tick {}", sim.tick);
        }
        sim.step(&[PadState::default()]);
        assert!(sim.unit(pilot).is_none(), "on foot, on time");
        assert!(sim.vehicle(h).is_some(), "the empty craft stays");
    }

    #[test]
    fn the_cheat_spares_a_human_and_his_craft() {
        let (mut sim, h) = over_the_line(true);
        sim.cheats.invincible = true;
        for _ in 0..300 {
            sim.step(&[PadState::default()]);
        }
        assert!(sim.vehicle(h).is_some());
        assert!(left(&sim, h).is_some());
    }

    /// BF2's height band counts as outside for a human's craft in flight, inside the
    /// 2-D shape.
    #[test]
    fn bf2s_ceiling_counts_a_humans_craft_as_outside() {
        for (bf2, counted) in [(true, true), (false, false)] {
            let (mut sim, h) = over_the_line(bf2);
            sim.flight_limits.player = [-200.0, 20.0];
            let v = sim.vehicle_mut(h).unwrap();
            v.pos = Vec3::new(0.0, 40.0, 0.0);
            v.flyer.phase = FlightPhase::Flying;
            sim.step(&[PadState::default()]);
            assert_eq!(left(&sim, h).is_some(), counted, "bf2 {bf2}");
        }
    }

    /// Counted only through the fly band (the pilot's body point inside the 2-D
    /// shape), only the craft is counted outside on the PS2: the craft is destroyed
    /// and the pilot dies with it as a vehicle death, not as a boundary one.
    #[test]
    fn a_fly_band_countdown_destroys_the_craft_and_its_pilot_with_it() {
        let (mut sim, h) = over_the_line(true);
        sim.flight_limits.player = [-200.0, 20.0];
        let v = sim.vehicle_mut(h).unwrap();
        v.pos = Vec3::new(0.0, 40.0, 0.0);
        v.flyer.phase = FlightPhase::Flying;
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.step(&[PadState::default()]);
        assert!(sim.is_leaving(pilot));
        sim.unit_mut(pilot).unwrap().leaving = Some(0.01);
        sim.step(&[PadState::default()]);
        assert!(sim.vehicle(h).is_none(), "the craft goes");
        assert!(sim.unit(pilot).is_none(), "and its pilot");
        let cause = sim.events.iter().find_map(|e| match e {
            crate::sim::Event::EnvDeath { unit, cause } if *unit == pilot => Some(*cause),
            _ => None,
        });
        assert_eq!(cause, Some(crate::sim::DeathCause::VehicleDestroyed));
    }

    /// OURS: a world animation flies the Kamino gunships off the map; their riders
    /// are not tested.
    #[test]
    fn a_rider_of_a_world_animated_craft_is_not_tested() {
        let (mut sim, h) = over_the_line(true);
        sim.vehicle_mut(h).unwrap().world_animated = true;
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        for t in 0..300 {
            sim.step(&[PadState::default()]);
            assert_eq!(left(&sim, h), None, "tick {t}");
        }
        assert!(sim.vehicle(h).is_some());
        assert!(sim.unit(pilot).is_some());
    }

    /// bf2_uta1's gunships park at y 83 under a 29.5 ceiling. The PS2 sets its height
    /// flag in the flying state's case only (B2:118249, B2:118385), so boarding one is
    /// not a countdown: a human who sits in it on the pad keeps his craft.
    #[test]
    fn a_craft_parked_over_bf2s_ceiling_is_not_counting_down() {
        let (mut sim, h) = over_the_line(true);
        sim.flight_limits.player = [-200.0, 29.5];
        sim.vehicle_mut(h).unwrap().pos = Vec3::new(0.0, 83.0, 0.0);
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        for t in 0..300 {
            sim.step(&[PadState::default()]);
            assert_eq!(left(&sim, h), None, "tick {t}");
            assert!(!sim.is_leaving(pilot), "tick {t}");
        }
        assert_eq!(sim.vehicle(h).unwrap().flyer.phase, FlightPhase::Landed);
    }

    #[test]
    fn a_mission_with_its_floor_over_its_ceiling_does_not_panic() {
        let (mut sim, h) = world();
        sim.flyer_params[0].as_mut().unwrap().bf2 = true;
        sim.flight_limits.player = [120.0, 40.0];
        for t in 0..150 {
            sim.step(&[PadState {
                buttons: if t == 0 { buttons::JUMP } else { 0 },
                ..PadState::default()
            }]);
        }
        assert!(sim.vehicle(h).unwrap().pos.y <= 40.2);
    }

    #[test]
    fn bf2_canenter_refuses_a_flyer_in_flight_only() {
        for (rules, phase, open) in [
            (crate::soldier::GroundRules::Bf2, FlightPhase::Flying, false),
            (crate::soldier::GroundRules::Bf2, FlightPhase::Landed, true),
            (crate::soldier::GroundRules::Bf1, FlightPhase::Flying, true),
        ] {
            let (mut sim, h) = world();
            let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
            sim.unseat_unit(pilot);
            let other = sim
                .spawn(&UnitSpec::player(0, Vec3::new(1.0, 1.0, 0.0)))
                .unwrap();
            sim.seat_setup = vec![Some(crate::vehicle::SeatSetup {
                radius: 3.0,
                boardable: vec![true],
                body_active: vec![true],
                exit_drop: 15.0,
                ai_size: 0x20,
                guns: Vec::new(),
            })];
            sim.ground_rules = rules;
            sim.vehicle_mut(h).unwrap().flyer.phase = phase;
            assert_eq!(
                sim.enter_seat(other, h).is_some(),
                open,
                "{rules:?} {phase:?}"
            );
        }
    }

    #[test]
    fn mouse_pitch_and_unseating_reach_the_flight_state() {
        let (mut sim, h) = world();
        for t in 0..180 {
            sim.step(&[PadState {
                buttons: if t == 0 { buttons::JUMP } else { 0 },
                ..PadState::default()
            }]);
        }
        let before = sim.vehicle(h).unwrap().rot;
        sim.step(&[PadState {
            my: PadState::quantize_look(0.03),
            ..PadState::default()
        }]);
        let v = sim.vehicle(h).unwrap();
        assert!(v.input.pitch.abs() > 0.9);
        assert!(v.rot.angle_between(before) > 0.0001);
        let pilot = v.seats[0].occupant.unwrap();
        sim.unseat_unit(pilot);
        sim.step(&[PadState::default()]);
        let v = sim.vehicle(h).unwrap();
        assert_eq!(v.flyer.phase, FlightPhase::Falling);
        assert_eq!(v.input, crate::vehicle::hover::HoverInput::default());
    }
    /// A craft whose model starts over its origin (BF1's TIE bomber, -0.0115) lifts
    /// off and touches down again, and so does one under the sweep's 1 cm (the TIE
    /// fighter's 0.006). Before this the first never rose and neither could land.
    #[test]
    fn a_craft_with_almost_no_landed_height_takes_off_and_lands() {
        for landed in [-0.0115, 0.006] {
            let (mut sim, h) = world();
            sim.flyer_params[0].as_mut().unwrap().landed_height = landed;
            let v = sim.vehicle_mut(h).unwrap();
            v.pos.y = crate::vehicle::flyer::rest_height(landed);
            v.flyer.phase = FlightPhase::Landed;
            sim.step(&[PadState::default()]);
            sim.step(&[PadState {
                buttons: buttons::JUMP,
                ..PadState::default()
            }]);
            for _ in 0..120 {
                sim.step(&[PadState::default()]);
            }
            let v = sim.vehicle(h).unwrap();
            assert_eq!(v.flyer.phase, FlightPhase::Flying, "landed {landed}");
            assert!(v.pos.y > 2.0, "landed {landed}: y {}", v.pos.y);
            sim.step(&[PadState {
                buttons: buttons::JUMP,
                ..PadState::default()
            }]);
            for _ in 0..1800 {
                sim.step(&[PadState::default()]);
                if sim.vehicle(h).unwrap().flyer.phase == FlightPhase::Landed {
                    break;
                }
            }
            let v = sim.vehicle(h).unwrap();
            assert_eq!(
                v.flyer.phase,
                FlightPhase::Landed,
                "landed {landed} at {:?}",
                v.pos
            );
        }
    }

    fn repair_world(max: f32, skill: bool) -> (Sim, usize) {
        let (mut sim, h) = world();
        sim.flyer_params[0].as_mut().unwrap().bf2 = true;
        sim.flyer_params[0].as_mut().unwrap().pilot_repair_scale = 0.005;
        let pilot = sim.vehicle(h).unwrap().seats[0].occupant.unwrap();
        sim.unit_mut(pilot).unwrap().spec.consts.pilot_skill = skill;
        let v = sim.vehicle_mut(h).unwrap();
        v.health.max = max;
        v.health.cur = max / 2.0;
        (sim, h.index as usize)
    }

    #[test]
    fn a_pilot_mends_a_big_ship_at_the_class_rate() {
        let (mut sim, i) = repair_world(2000.0, true);
        sim.vehicle_regen(i, 1.0);
        assert_eq!(sim.vehicles[i].health.cur, 1010.0);
    }

    #[test]
    fn a_soldier_or_a_small_ship_gets_no_pilot_repair() {
        let (mut sim, i) = repair_world(2000.0, false);
        sim.vehicle_regen(i, 1.0);
        assert_eq!(sim.vehicles[i].health.cur, 1000.0);
        let (mut sim, i) = repair_world(PILOT_REPAIR_MIN_HEALTH, true);
        sim.vehicle_regen(i, 1.0);
        assert_eq!(sim.vehicles[i].health.cur, PILOT_REPAIR_MIN_HEALTH / 2.0);
    }

    /// The vehicle award (Technician) in a flyer: 0.5 % a second, and with
    /// a BF2 pilot in a big ship one count, not two (the PS2 adds the rate
    /// once when either rule holds).
    #[test]
    fn the_vehicle_regen_award_and_the_pilot_rule_do_not_stack() {
        let (mut sim, i) = repair_world(2000.0, false);
        sim.cheats.vehicle_award = true;
        sim.vehicle_regen(i, 1.0);
        assert_eq!(sim.vehicles[i].health.cur, 1010.0, "the award alone");
        let (mut sim, i) = repair_world(2000.0, true);
        sim.cheats.vehicle_award = true;
        sim.vehicle_regen(i, 1.0);
        assert_eq!(sim.vehicles[i].health.cur, 1010.0, "both: one count");
        // A falling ship mends nothing.
        let (mut sim, i) = repair_world(2000.0, false);
        sim.cheats.vehicle_award = true;
        sim.vehicles[i].flyer.phase = FlightPhase::Falling;
        sim.vehicle_regen(i, 1.0);
        assert_eq!(sim.vehicles[i].health.cur, 1000.0);
    }
}
