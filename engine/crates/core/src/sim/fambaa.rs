//! BF1 Naboo Plains' Gungan fambaas (issue #174, card FAMB-2,
//! `analysis/plan/FAMBAA.md`, `analysis/re-fambaa-shield.md`): the shield
//! fambaa and the generator fambaa, two fixed buildings that stand, take
//! damage, die and leave.
//!
//! Each is a [`VehicleKind::Turret`] vehicle with ZERO seats, spawned once by
//! the game layer at install ([`Sim::add_fambaa`]) and never by a pad:
//! - its team is its owner's for the whole match (`team = home_team`,
//!   `neutral_when_empty` false), so nothing re-teams it, and with no
//!   `spawn_pad` the pads' follow, decay and respawn never reach it;
//! - its pool is `HealthType` building (damage x BuildingScale), and nothing
//!   gives health back: no cutter repair (OURS, decision 5), no rebuild (it
//!   is no [`super::BuildingTurret`]) and no regeneration (`vehicle_regen`
//!   takes only hovers, walkers and flyers);
//! - no bot boards it (no seat), fixes it (`ai::fix` skips the Turret kind)
//!   or targets it (it is left out of the auto-turret, self-pilot and
//!   pilot threat lists);
//! - its hull (the class's baked prims, `Sim::hull_parts`) is a standing
//!   vehicle's footprint for `ai::avoid` while it lives, and goes with it;
//! - at 0 health it takes the ordinary [`Sim::destroy_vehicle`] path, its
//!   class's `ExplosionName` as authored, and is gone for the match.
//!
//! The list is hashed only when it holds a fambaa, so every other map's
//! hash is unchanged.
//!
//! Card FAMB-3: the shield fambaa carries the dome ([`Sim::dome`]), a
//! (60, 30, 60) m ellipsoid at its origin (ShieldOffset 0) that only an
//! inward crossing meets ([`dome_entry`], `re-fambaa-shield.md` 3.5,
//! `FUN_0016e030`). The generator keeps it up (section 4), modelled at its
//! observable rule on the 30 Hz tick ([`Sim::tick_fambaa_shield`]):
//! - the shield weapon holds up to [`SHIELD_CLIPS`] clips; each shot (one
//!   every [`SHOT_TICKS`], RoundsPerClip 1) spends one and sets the shield
//!   to [`SHIELD_MAX`], and the dome is up while the shield is over 0;
//! - the shield drains [`SHIELD_MAX`] a second;
//! - every [`PULSE_TICKS`] the generator casts a [`PULSE_RANGE`] ray from its
//!   bind-pose `hp_fire` along its local -z (YawLimits 150-210 centred:
//!   yaw 180), past its own body; a first hit on the shield fambaa loads one
//!   clip. No team or type test (section 4): a body on the ray starves it.
//! - tick 0: shield 0 and off, both clips loaded, both clocks at 0, so the
//!   first shot comes on the first tick and the dome is up from tick 1;
//! - order within a tick: the drain, the pulse, the shot.
//!
//! With the generator dead the last clip goes and the dome is down about a
//! second later. With the shield fambaa dead the dome goes at once (OURS:
//! the RE leaves a 1 s decay or removal at the next update open; removal
//! is taken. trace: `FUN_00225520`'s weapon deactivate `FUN_0026dff8`).

use super::state::{Event, Sim};
use crate::collision::{HullFilter, Layers};
use crate::fmath::FloatExt;
use crate::unit::UnitHandle;
use crate::vehicle::{VehicleHandle, VehicleKind, VehicleSpec};
use crate::weapon::HealthType;
use glam::{Quat, Vec3};

/// The dome's half-axes (x, y, z), m: the shield weapon's `ShieldRadius
/// "60 30"` (radius, height), at the shield fambaa's origin.
pub const DOME_HALF: Vec3 = Vec3::new(60.0, 30.0, 60.0);
/// The shield weapon's `MaxShield` (and `-AddShield`): the shot's value and
/// the drain a second.
pub const SHIELD_MAX: f32 = 100_000.0;
/// The shield weapon's `WeaponAmmo 2`: the clips it can hold.
pub const SHIELD_CLIPS: u8 = 2;
/// Both weapons' `ShotDelay 0.1` s, in 30 Hz ticks: a shot and a pulse.
pub const SHOT_TICKS: u8 = 3;
/// The generator's pulse period (its `ShotDelay 0.1`), ticks.
pub const PULSE_TICKS: u8 = 3;
/// The generator's pulse ray (`LockOnRange 50`), m.
pub const PULSE_RANGE: f32 = 50.0;

/// The dome's state (card FAMB-3): kept by [`Sim::tick_fambaa_shield`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FambaaShield {
    /// Shield points, 0 ..= [`SHIELD_MAX`].
    pub points: f32,
    /// The dome is up.
    pub on: bool,
    /// Clips loaded in the shield weapon, 0 ..= [`SHIELD_CLIPS`].
    pub clips: u8,
    /// Ticks until the shield weapon may shoot again.
    pub shot_wait: u8,
    /// Ticks until the generator's next pulse.
    pub pulse_wait: u8,
}

/// The up dome as the ordnance meets it ([`Sim::dome`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dome {
    /// The shield fambaa that carries it ([`crate::projectile::Target::Dome`]).
    pub fambaa: VehicleHandle,
    pub centre: Vec3,
    pub half: Vec3,
}

impl Dome {
    /// Where the segment `from + dir t`, `0 <= t <= max_t`, crosses into the
    /// dome ([`dome_entry`]).
    pub fn entry(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<f32> {
        dome_entry(from, dir, max_t, self.centre, self.half)
    }

    /// Is `p` inside (or on) the dome?
    pub fn contains(&self, p: Vec3) -> bool {
        let q = (p - self.centre) / self.half;
        q.length_squared() <= 1.0
    }

    /// Does the straight line `from -> to` enter the dome from outside?
    pub fn blocks(&self, from: Vec3, to: Vec3) -> bool {
        let d = to - from;
        let len = d.length();
        len > 0.0 && self.entry(from, d / len, len).is_some()
    }

    /// The outward normal of the dome's surface at `p` (on it).
    pub fn normal(&self, p: Vec3) -> Vec3 {
        let q = p - self.centre;
        let h2 = self.half * self.half;
        (q / h2).normalize_or(Vec3::Y)
    }
}

/// The one-way dome test (`re-fambaa-shield.md` 3.5, `FUN_0016e030`): the
/// `t` at which the segment `from + dir t` (`dir` a unit vector,
/// `0 <= t <= max_t`) crosses INTO the ellipsoid of half-axes `half` at
/// `centre`; `None` for a segment that starts inside (or on it), that
/// misses it, or that would cross only past `max_t`. A tangent graze counts.
/// Plain IEEE arithmetic and `sqrt` only (`crate::fmath`'s rule).
pub fn dome_entry(from: Vec3, dir: Vec3, max_t: f32, centre: Vec3, half: Vec3) -> Option<f32> {
    let p = (from - centre) / half;
    let d = dir / half;
    let c = p.length_squared() - 1.0;
    if c <= 0.0 {
        return None;
    }
    let a = d.length_squared();
    let b = p.dot(d);
    if a <= 0.0 || b >= 0.0 {
        return None;
    }
    let disc = b * b - a * c;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t >= 0.0 && t <= max_t).then_some(t)
}

/// Which of the two buildings it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FambaaRole {
    /// `nab_bldg_fambaa_shield`: carries the dome (FAMB-3).
    Shield = 0,
    /// `nab_bldg_fambaa_generator`: feeds the shield fambaa (FAMB-3).
    Generator = 1,
}

/// One fambaa: what it is, how it was spawned, and when it died.
#[derive(Clone, Debug)]
pub struct Fambaa {
    pub role: FambaaRole,
    /// Its spawn: the pad's position and turn, its class and owner.
    pub spec: VehicleSpec,
    /// Its vehicle (dead once destroyed; never reused for it).
    pub handle: VehicleHandle,
    /// The tick it was destroyed, `None` while it stands. The viewer's
    /// death clip runs from it.
    pub died: Option<u64>,
    /// The generator's pulse ray in its own frame: the bind-pose `hp_fire`
    /// and the unit direction it casts along ([`Sim::set_fambaa_pulse`]).
    /// `None`: no pulse (a shield fambaa, or a generator whose rig is
    /// unknown).
    pub pulse: Option<(Vec3, Vec3)>,
}

impl Fambaa {
    /// The pose it stands (and died) at.
    pub fn rot(&self) -> Quat {
        crate::vehicle::hover::quat_y(-self.spec.yaw)
    }
}

impl Sim {
    /// Stand a fambaa: `spec` at its pad, owned by `spec.home_team`. Whatever
    /// the class's seat ring, it gets none, and it is never neutral, never a
    /// pad's and a building (HealthType building).
    pub fn add_fambaa(&mut self, role: FambaaRole, mut spec: VehicleSpec) -> VehicleHandle {
        spec.kind = VehicleKind::Turret;
        spec.seats.clear();
        spec.neutral_when_empty = false;
        spec.spawn_pad = None;
        spec.health_type = HealthType::Building;
        spec.max_health = spec.max_health.fmax(0.0);
        let h = self.spawn_vehicle(&spec);
        self.fambaas.push(Fambaa {
            role,
            spec,
            handle: h,
            died: None,
            pulse: None,
        });
        if role == FambaaRole::Shield {
            // Tick 0: the shield 0 and off, both clips loaded, both clocks 0.
            self.fambaa_shield = FambaaShield {
                clips: SHIELD_CLIPS,
                ..FambaaShield::default()
            };
        }
        h
    }

    /// The generator `h`'s pulse ray in its own frame: from `origin` (its
    /// bind-pose `hp_fire`) along `dir`.
    pub fn set_fambaa_pulse(&mut self, h: VehicleHandle, origin: Vec3, dir: Vec3) {
        if let Some(f) = self.fambaas.iter_mut().find(|f| f.handle == h) {
            f.pulse = Some((origin, dir.normalize_or_zero()));
        }
    }

    /// The live fambaa of `role`, if it stands.
    fn standing_fambaa(&self, role: FambaaRole) -> Option<&Fambaa> {
        self.fambaas
            .iter()
            .find(|f| f.role == role && f.died.is_none() && self.vehicle(f.handle).is_some())
    }

    /// The dome while it is up: `None` on every map without a shield
    /// fambaa, with it down or with the shield fambaa dead (it goes at once).
    pub fn dome(&self) -> Option<Dome> {
        if self.fambaas.is_empty() || !self.fambaa_shield.on {
            return None;
        }
        let f = self.standing_fambaa(FambaaRole::Shield)?;
        Some(Dome {
            fambaa: f.handle,
            centre: f.spec.pos,
            half: DOME_HALF,
        })
    }

    /// The generator's pulse ray in the world, `(origin, dir)`, while it
    /// stands.
    pub fn fambaa_pulse_ray(&self) -> Option<(VehicleHandle, Vec3, Vec3)> {
        let f = self.standing_fambaa(FambaaRole::Generator)?;
        let (origin, dir) = f.pulse?;
        let v = self.vehicle(f.handle)?;
        Some((f.handle, v.pos + v.rot * origin, v.rot * dir))
    }

    /// What the generator's pulse first meets ([`PULSE_RANGE`], its own body
    /// passed): the hulls and the map's bodies an aim ray sees (the
    /// ORDNANCE subset) and the soldiers on foot. `Some(None)`: a map body
    /// or a soldier; `None`: nothing (or no generator).
    pub fn fambaa_pulse_hit(&self) -> Option<Option<VehicleHandle>> {
        let (gen, from, dir) = self.fambaa_pulse_ray()?;
        let mut best: Option<(f32, Option<VehicleHandle>)> = None;
        if let Some(r) = self.collision.ray_past_owners(
            from,
            dir,
            PULSE_RANGE,
            Layers::ORDNANCE,
            HullFilter::All,
            [None; 2],
            |v| v == gen,
        ) {
            best = Some((r.t, r.owner));
        }
        let reach = best.map_or(PULSE_RANGE, |b| b.0);
        for (_, u) in self.alive_units().filter(|(_, u)| u.mount.is_none()) {
            if let Some((t, _)) = u.bolt_prims().hit(from, dir, reach) {
                if best.is_none_or(|b| t < b.0) {
                    best = Some((t, None));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The dome's tick (card FAMB-3, before the bolts fly): the drain, the
    /// generator's pulse, then the shield weapon's shot. Nothing on a map
    /// without fambaas.
    pub(super) fn tick_fambaa_shield(&mut self, dt: f32) {
        if self.fambaas.is_empty() {
            return;
        }
        let Some(shield) = self.standing_fambaa(FambaaRole::Shield).map(|f| f.handle) else {
            self.fambaa_shield.points = 0.0;
            self.fambaa_shield.on = false;
            return;
        };
        // The drain (a residue under one point is none: 30 drains of a
        // 30th leave a rounding crumb).
        let s = &mut self.fambaa_shield;
        s.points = (s.points - SHIELD_MAX * dt).fmax(0.0);
        if s.points < 1.0 {
            s.points = 0.0;
            s.on = false;
        }
        // The pulse.
        if self.fambaa_pulse_ray().is_some() {
            if self.fambaa_shield.pulse_wait == 0 {
                self.fambaa_shield.pulse_wait = PULSE_TICKS;
                if self.fambaa_pulse_hit() == Some(Some(shield)) {
                    let s = &mut self.fambaa_shield;
                    s.clips = (s.clips + 1).min(SHIELD_CLIPS);
                }
            }
            let s = &mut self.fambaa_shield;
            s.pulse_wait = s.pulse_wait.saturating_sub(1);
        }
        // The shot.
        let s = &mut self.fambaa_shield;
        if s.shot_wait == 0 && s.clips > 0 {
            s.clips -= 1;
            s.points = SHIELD_MAX;
            s.on = true;
            s.shot_wait = SHOT_TICKS;
        }
        s.shot_wait = s.shot_wait.saturating_sub(1);
    }

    /// A direct hit on the dome: shield points only. The dome is down once
    /// they reach 0, until the next shot.
    pub(super) fn damage_dome(&mut self, shooter: Option<UnitHandle>, damage: f32) {
        let Some(d) = self.dome() else {
            return;
        };
        let s = &mut self.fambaa_shield;
        let before = s.points;
        s.points = (s.points - damage.fmax(0.0)).fmax(0.0);
        if s.points <= 0.0 {
            s.on = false;
        }
        let (dealt, left) = (before - s.points, s.points);
        self.events.push(Event::DomeHit {
            shooter,
            fambaa: d.fambaa,
            damage: dealt,
            shield_left: left,
        });
    }

    /// The fambaa `h` is or was, standing or destroyed.
    pub fn fambaa(&self, h: VehicleHandle) -> Option<&Fambaa> {
        self.fambaas.iter().find(|f| f.handle == h)
    }

    /// Is `h` a fambaa (standing or destroyed)?
    pub fn is_fambaa(&self, h: VehicleHandle) -> bool {
        self.fambaa(h).is_some()
    }

    /// `h` was just destroyed: a fambaa records the tick.
    pub(super) fn fambaa_destroyed(&mut self, h: VehicleHandle) {
        let tick = self.tick;
        if let Some(f) = self.fambaas.iter_mut().find(|f| f.handle == h) {
            f.died.get_or_insert(tick);
        }
    }

    /// Feed the fambaas into the sim hash: nothing at all without one.
    pub(super) fn hash_fambaas(&self, eat: &mut impl FnMut(&[u8])) {
        if self.fambaas.is_empty() {
            return;
        }
        eat(b"FAMB");
        eat(&(self.fambaas.len() as u32).to_le_bytes());
        for f in &self.fambaas {
            eat(&[f.role as u8]);
            eat(&f.handle.index.to_le_bytes());
            eat(&f.handle.gen.to_le_bytes());
            eat(&f.died.unwrap_or(u64::MAX).to_le_bytes());
        }
        let s = &self.fambaa_shield;
        eat(&s.points.hash_bits().to_le_bytes());
        eat(&[u8::from(s.on), s.clips, s.shot_wait, s.pulse_wait]);
    }
}

#[cfg(test)]
pub(super) mod dome_tests;
#[cfg(test)]
mod tests;
