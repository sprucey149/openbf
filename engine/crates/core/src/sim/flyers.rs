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
mod tests;
