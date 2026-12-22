//! `[ours]` Aim assist for a pilot on mouse and keyboard. The original has
//! none in any flyer; a mouse turns the nose at a capped rate, so holding it on
//! the lead point of a crossing fighter is far harder than on a stick's
//! homing camera. The nose is never moved: a shot that would pass close by the
//! lead point is bent onto it, and any other flies straight.

use super::input::AimTarget;
use super::lock_on::LockTarget;
use super::state::Sim;
use crate::collision::lead_point;
use crate::fmath;
use crate::unit::{Controller, UnitHandle};
use crate::vehicle::VehicleHandle;
use crate::weapon::WeaponClass;
use glam::{Quat, Vec3};

/// OURS, PROVISIONAL: how far off the crosshair (degrees, at Aim Assist
/// Intensity 1) a lead point may lie for a shot to be bent onto it.
/// measure: mouse play in a space battle and over Hoth: hits come easier, and
/// a shot at empty space still flies straight.
pub const FLYER_ASSIST_DEG: f32 = 1.5;

/// The Intensity setting's most, for this cone: past it shots visibly swerve.
const MAX_INTENSITY: f32 = 2.0;

/// The turn from `from` onto the nearby `to` (unit vectors), in plain
/// arithmetic: every machine has to get the same bits.
pub(super) fn turn_onto(from: Vec3, to: Vec3) -> Quat {
    let c = from.cross(to);
    Quat::from_xyzw(c.x, c.y, c.z, 1.0 + from.dot(to)).normalize()
}

impl Sim {
    /// The direction pilot `h`'s shot of class `c` leaves `own` in, from
    /// `origin` with the nose along `fwd`: at the lead point nearest the
    /// crosshair inside the cone, or `None` for the nose's own line. Rounds
    /// that steer, drop or tow are left alone.
    pub(super) fn flyer_shot_assist(
        &self,
        own: VehicleHandle,
        h: UnitHandle,
        c: &WeaponClass,
        (origin, fwd): (Vec3, Vec3),
    ) -> Option<Vec3> {
        let u = self.unit(h)?;
        let Controller::Player { slot } = u.controller else {
            return None;
        };
        let profile = self.assist_profile(usize::from(slot));
        let o = &c.ordnance;
        if !profile.armed
            || o.missile.is_some()
            || o.tow.is_some()
            || o.beam.is_some()
            || c.guided.is_some()
            || o.gravity != 0.0
        {
            return None;
        }
        let cone = (FLYER_ASSIST_DEG * profile.intensity.clamp(0.0, MAX_INTENSITY)).to_radians();
        let reach = c.round_reach();
        let mut best: Option<(f32, Vec3)> = None;
        for t in self.lock_candidates(own, h) {
            // Vehicles and soldiers: a building or a ship's part is no small
            // moving mark.
            let LockTarget::Aim(aim @ (AimTarget::Unit(_) | AimTarget::Vehicle(_))) = t else {
                continue;
            };
            let Some(m) = self.aim_candidate(aim).filter(|m| {
                m.building.is_none() && m.team.is_some_and(|o| self.hostile(u.team, o))
            }) else {
                continue;
            };
            let Some(lead) = lead_point(m.aim - origin, m.vel, o.velocity) else {
                continue;
            };
            let dir = lead.normalize_or_zero();
            let off = fmath::atan2(dir.cross(fwd).length(), dir.dot(fwd));
            if off >= best.map_or(cone, |b| b.0) || lead.length() > reach {
                continue;
            }
            if self
                .lock_probe(t)
                .is_some_and(|p| self.lock_clear(&p, own, None, origin))
            {
                best = Some((off, dir));
            }
        }
        best.map(|(_, dir)| dir)
    }
}

#[cfg(test)]
mod tests;
