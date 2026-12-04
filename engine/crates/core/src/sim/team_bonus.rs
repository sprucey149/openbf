//! Galactic Conquest data-driven team bonuses (`analysis/plan/GALACTIC_CONQUEST.md` §4.7).
//!
//! All effect sizes are integer per-mille or seconds supplied from data (no
//! per-game special rules, no `HashMap`, no wall clock). When no team bonus is
//! active ([`TeamBonuses::is_empty`]), [`Sim::hash`] writes zero bytes so every
//! non-GC round and replay hash pin stays bit-identical.

use std::collections::BTreeMap;

use super::state::Sim;
use crate::fmath::FloatExt;
use crate::projectile::Shooter;
use crate::unit::{Unit, UnitHandle};
use crate::vehicle::{Vehicle, VehicleKind};
use crate::weapon::{ShotSpec, WeaponState, SPARE_INFINITE};
use glam::Vec3;

pub const DEFAULT_ENERGY_BOOST_PERMILLE: u32 = 3000;
pub const DEFAULT_SUPPLIES_PERMILLE: u32 = 2000;
pub const DEFAULT_GARRISON_THRESHOLD_PERMILLE: u32 = 200;
pub const DEFAULT_GARRISON_GRANT_PERMILLE: u32 = 200;
pub const DEFAULT_BACTA_REGEN_PERMILLE_PER_SEC: u32 = 10;
pub const DEFAULT_COMBAT_SHIELDING_PERMILLE: u32 = 1250;
pub const DEFAULT_SABOTAGE_PERMILLE: u32 = 250;
pub const DEFAULT_LEADER_UNLOCK_SECS: u32 = 120;
/// Automated defense-grid turret range (metres) around each held command post.
pub const AUTOTURRET_RANGE: f32 = 45.0;
/// Automated defense-grid turret refire interval (seconds) per held command post.
pub const AUTOTURRET_REFIRE_SECS: f32 = 0.5;
/// Automated defense-grid turret muzzle elevation above a command post origin.
pub const AUTOTURRET_MUZZLE_Y: f32 = 2.2;

/// The ten engine team bonus kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum TeamBonusKind {
    EnergyBoost = 0,
    Supplies = 1,
    Garrison = 2,
    BactaTanks = 3,
    CombatShielding = 4,
    Sabotage = 5,
    AdvancedBlasters = 6,
    Leader = 7,
    SensorArray = 8,
    Autoturrets = 9,
}

impl TeamBonusKind {
    pub const fn id(self) -> &'static str {
        match self {
            Self::EnergyBoost => "energy_boost",
            Self::Supplies => "supplies",
            Self::Garrison => "garrison",
            Self::BactaTanks => "bacta_tanks",
            Self::CombatShielding => "combat_shielding",
            Self::Sabotage => "sabotage",
            Self::AdvancedBlasters => "advanced_blasters",
            Self::Leader => "leader",
            Self::SensorArray => "sensor_array",
            Self::Autoturrets => "autoturrets",
        }
    }
}

/// One active team bonus together with its data-driven integer parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamBonusConfig {
    /// Multiplies positive stamina refill rates by `stamina_regen_permille / 1000`.
    EnergyBoost { stamina_regen_permille: u32 },
    /// Multiplies reserve ammo on soldier spawn by `clip_mult_permille / 1000`.
    Supplies { clip_mult_permille: u32 },
    /// Once per team per battle: when reinforcements fall to or below
    /// `threshold_permille / 1000` of starting max, add `grant_permille / 1000`
    /// of starting max.
    Garrison {
        threshold_permille: u32,
        grant_permille: u32,
    },
    /// Regenerates `regen_permille_per_sec / 1000` of max health per second on alive soldiers.
    BactaTanks { regen_permille_per_sec: u32 },
    /// Scales soldier max and spawn health by `max_health_permille / 1000`.
    CombatShielding { max_health_permille: u32 },
    /// Enemy vehicles spawn at `enemy_vehicle_health_permille / 1000` of max health.
    Sabotage { enemy_vehicle_health_permille: u32 },
    /// Enables `OrdnanceClass::team_bonus_scale` (`BonusAmplification`) on hits.
    AdvancedBlasters,
    /// When metagame hero gating is active, enables heroes for this team after `unlock_secs`.
    Leader { unlock_secs: u32 },
    /// Reveals enemies on the minimap/HUD (`Sim::team_has_sensor_array`).
    SensorArray,
    /// Activates automated defense-grid turrets at each command post held by the team.
    Autoturrets,
}

fn param_u32(params: &BTreeMap<String, i64>, keys: &[&str], default: u32) -> u32 {
    for &key in keys {
        if let Some(&v) = params.get(key) {
            return v.clamp(0, i64::from(u32::MAX)) as u32;
        }
    }
    default
}

impl TeamBonusConfig {
    pub const fn kind(self) -> TeamBonusKind {
        match self {
            Self::EnergyBoost { .. } => TeamBonusKind::EnergyBoost,
            Self::Supplies { .. } => TeamBonusKind::Supplies,
            Self::Garrison { .. } => TeamBonusKind::Garrison,
            Self::BactaTanks { .. } => TeamBonusKind::BactaTanks,
            Self::CombatShielding { .. } => TeamBonusKind::CombatShielding,
            Self::Sabotage { .. } => TeamBonusKind::Sabotage,
            Self::AdvancedBlasters => TeamBonusKind::AdvancedBlasters,
            Self::Leader { .. } => TeamBonusKind::Leader,
            Self::SensorArray => TeamBonusKind::SensorArray,
            Self::Autoturrets => TeamBonusKind::Autoturrets,
        }
    }

    /// Construct from a data bonus id and its integer parameter map (e.g.
    /// `manifest::galactic::BonusDef::params`), without `core` depending on `manifest`.
    pub fn from_id_and_params(id: &str, params: &BTreeMap<String, i64>) -> Option<Self> {
        match id {
            "energy_boost" => Some(Self::EnergyBoost {
                stamina_regen_permille: param_u32(
                    params,
                    &["stamina_regen_permille"],
                    DEFAULT_ENERGY_BOOST_PERMILLE,
                ),
            }),
            "supplies" => Some(Self::Supplies {
                clip_mult_permille: param_u32(
                    params,
                    &["clips_permille", "clip_mult_permille"],
                    DEFAULT_SUPPLIES_PERMILLE,
                ),
            }),
            "garrison" => Some(Self::Garrison {
                threshold_permille: param_u32(
                    params,
                    &["threshold_permille"],
                    DEFAULT_GARRISON_THRESHOLD_PERMILLE,
                ),
                grant_permille: param_u32(
                    params,
                    &["refill_permille", "grant_permille"],
                    DEFAULT_GARRISON_GRANT_PERMILLE,
                ),
            }),
            "bacta_tanks" => Some(Self::BactaTanks {
                regen_permille_per_sec: param_u32(
                    params,
                    &["health_regen_permille_per_s", "regen_permille_per_sec"],
                    DEFAULT_BACTA_REGEN_PERMILLE_PER_SEC,
                ),
            }),
            "combat_shielding" => Some(Self::CombatShielding {
                max_health_permille: param_u32(
                    params,
                    &["spawn_health_permille", "max_health_permille"],
                    DEFAULT_COMBAT_SHIELDING_PERMILLE,
                ),
            }),
            "sabotage" => Some(Self::Sabotage {
                enemy_vehicle_health_permille: param_u32(
                    params,
                    &[
                        "enemy_vehicle_spawn_health_permille",
                        "enemy_vehicle_health_permille",
                    ],
                    DEFAULT_SABOTAGE_PERMILLE,
                ),
            }),
            "advanced_blasters" => Some(Self::AdvancedBlasters),
            "leader" => Some(Self::Leader {
                unlock_secs: param_u32(
                    params,
                    &["first_hero_after_s", "unlock_secs"],
                    DEFAULT_LEADER_UNLOCK_SECS,
                ),
            }),
            "sensor_array" => Some(Self::SensorArray),
            "autoturrets" => Some(Self::Autoturrets),
            _ => None,
        }
    }

    pub(crate) fn hash_into(self, eat: &mut impl FnMut(&[u8])) {
        eat(&[self.kind() as u8]);
        match self {
            Self::EnergyBoost {
                stamina_regen_permille,
            } => eat(&stamina_regen_permille.to_le_bytes()),
            Self::Supplies { clip_mult_permille } => eat(&clip_mult_permille.to_le_bytes()),
            Self::Garrison {
                threshold_permille,
                grant_permille,
            } => {
                eat(&threshold_permille.to_le_bytes());
                eat(&grant_permille.to_le_bytes());
            }
            Self::BactaTanks {
                regen_permille_per_sec,
            } => eat(&regen_permille_per_sec.to_le_bytes()),
            Self::CombatShielding {
                max_health_permille,
            } => eat(&max_health_permille.to_le_bytes()),
            Self::Sabotage {
                enemy_vehicle_health_permille,
            } => eat(&enemy_vehicle_health_permille.to_le_bytes()),
            Self::Leader { unlock_secs } => eat(&unlock_secs.to_le_bytes()),
            Self::AdvancedBlasters | Self::SensorArray | Self::Autoturrets => {}
        }
    }
}

/// Active team bonuses and per-battle runtime latches for both teams.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TeamBonuses {
    teams: [Vec<TeamBonusConfig>; 2],
    /// Starting max reinforcements latched for Garrison per team.
    garrison_initial: [Option<f32>; 2],
    /// Whether Garrison has already fired for each team this battle.
    garrison_fired: [bool; 2],
    /// Per-CP defense-grid refire cooldowns (populated only when `Autoturrets` is active).
    autoturret_cooldown: Vec<f32>,
}

impl TeamBonuses {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.teams[0].is_empty() && self.teams[1].is_empty()
    }

    /// Activate `config` for `team` (0 or 1). Replaces any existing config of the
    /// same [`TeamBonusKind`] on that team, keeping deterministic kind order.
    pub fn activate(&mut self, team: u8, config: TeamBonusConfig) {
        let Some(slot) = self.teams.get_mut(usize::from(team)) else {
            return;
        };
        let kind = config.kind();
        if let Some(existing) = slot.iter_mut().find(|c| c.kind() == kind) {
            *existing = config;
        } else {
            slot.push(config);
            slot.sort_by_key(|c| c.kind());
        }
    }

    /// Record the starting max reinforcements for `team`'s Garrison check.
    /// Optional: if unset, the first tick latches `battle.teams[team].reinforcements`.
    pub fn set_garrison_initial(&mut self, team: u8, initial: f32) {
        if let Some(slot) = self.garrison_initial.get_mut(usize::from(team)) {
            *slot = Some(initial);
        }
    }

    pub fn active_for(&self, team: u8) -> &[TeamBonusConfig] {
        self.teams
            .get(usize::from(team))
            .map_or(&[], Vec::as_slice)
    }

    pub fn has(&self, team: u8, kind: TeamBonusKind) -> bool {
        self.active_for(team).iter().any(|c| c.kind() == kind)
    }

    pub fn stamina_regen_scale(&self, team: u8) -> Option<f32> {
        self.active_for(team).iter().find_map(|c| match *c {
            TeamBonusConfig::EnergyBoost {
                stamina_regen_permille,
            } => Some(stamina_regen_permille as f32 / 1000.0),
            _ => None,
        })
    }

    pub fn supplies_permille(&self, team: u8) -> Option<u32> {
        self.active_for(team).iter().find_map(|c| match *c {
            TeamBonusConfig::Supplies { clip_mult_permille } => Some(clip_mult_permille),
            _ => None,
        })
    }

    pub fn garrison_params(&self, team: u8) -> Option<(u32, u32)> {
        self.active_for(team).iter().find_map(|c| match *c {
            TeamBonusConfig::Garrison {
                threshold_permille,
                grant_permille,
            } => Some((threshold_permille, grant_permille)),
            _ => None,
        })
    }

    pub fn bacta_regen_permille_per_sec(&self, team: u8) -> Option<u32> {
        self.active_for(team).iter().find_map(|c| match *c {
            TeamBonusConfig::BactaTanks {
                regen_permille_per_sec,
            } => Some(regen_permille_per_sec),
            _ => None,
        })
    }

    pub fn combat_shielding_permille(&self, team: u8) -> Option<u32> {
        self.active_for(team).iter().find_map(|c| match *c {
            TeamBonusConfig::CombatShielding {
                max_health_permille,
            } => Some(max_health_permille),
            _ => None,
        })
    }

    /// If the opposing team of `vehicle_team` has Sabotage, returns the spawned
    /// vehicle health permille.
    pub fn sabotage_permille_against(&self, vehicle_team: u8) -> Option<u32> {
        if vehicle_team >= 2 {
            return None;
        }
        let enemy = 1 - vehicle_team;
        self.active_for(enemy).iter().find_map(|c| match *c {
            TeamBonusConfig::Sabotage {
                enemy_vehicle_health_permille,
            } => Some(enemy_vehicle_health_permille),
            _ => None,
        })
    }

    pub fn has_advanced_blasters(&self, team: u8) -> bool {
        self.has(team, TeamBonusKind::AdvancedBlasters)
    }

    pub fn leader_unlock_secs(&self, team: u8) -> Option<u32> {
        self.active_for(team).iter().find_map(|c| match *c {
            TeamBonusConfig::Leader { unlock_secs } => Some(unlock_secs),
            _ => None,
        })
    }

    pub fn has_sensor_array(&self, team: u8) -> bool {
        self.has(team, TeamBonusKind::SensorArray)
    }

    pub fn has_autoturrets(&self, team: u8) -> bool {
        self.has(team, TeamBonusKind::Autoturrets)
    }

    pub fn garrison_fired(&self, team: u8) -> bool {
        self.garrison_fired
            .get(usize::from(team))
            .copied()
            .unwrap_or(false)
    }

    pub(crate) fn hash_into(&self, eat: &mut impl FnMut(&[u8])) {
        for (team, list) in self.teams.iter().enumerate() {
            eat(&(list.len() as u32).to_le_bytes());
            for &cfg in list {
                cfg.hash_into(eat);
            }
            eat(&[u8::from(self.garrison_fired[team])]);
            match self.garrison_initial[team] {
                Some(v) => {
                    eat(&[1]);
                    eat(&v.hash_bits().to_le_bytes());
                }
                None => eat(&[0]),
            }
        }
        if !self.autoturret_cooldown.is_empty() {
            eat(&(self.autoturret_cooldown.len() as u32).to_le_bytes());
            for &cd in &self.autoturret_cooldown {
                eat(&cd.hash_bits().to_le_bytes());
            }
        }
    }
}

fn scale_weapon_reserve(w: &mut WeaponState, permille: u32) {
    if w.spare == SPARE_INFINITE {
        return;
    }
    let scaled = (u64::from(w.spare) * u64::from(permille)) / 1000;
    w.spare = scaled.min(u64::from(SPARE_INFINITE - 1)) as u32;
    w.issued = w.clip.saturating_add(w.spare).min(SPARE_INFINITE - 1);
}

impl Sim {
    /// Whether `team` has the Sensor Array bonus active (for minimap/HUD).
    pub fn team_has_sensor_array(&self, team: u8) -> bool {
        self.team_bonuses.has_sensor_array(team)
    }

    /// Apply spawn-time soldier team bonuses (`combat_shielding`, `supplies`).
    pub(crate) fn apply_soldier_spawn_bonuses(&self, unit: &mut Unit) {
        if self.team_bonuses.is_empty() {
            return;
        }
        if let Some(permille) = self.team_bonuses.combat_shielding_permille(unit.team) {
            let scale = permille as f32 / 1000.0;
            unit.health.max *= scale;
            unit.health.cur *= scale;
        }
        if let Some(permille) = self.team_bonuses.supplies_permille(unit.team) {
            scale_weapon_reserve(&mut unit.weapon, permille);
            for held in &mut unit.held {
                scale_weapon_reserve(&mut held.state, permille);
            }
        }
    }

    /// Apply spawn-time vehicle team bonuses (`sabotage`).
    pub(crate) fn apply_vehicle_spawn_bonuses(&self, vehicle: &mut Vehicle) {
        if self.team_bonuses.is_empty() || vehicle.kind == VehicleKind::Turret {
            return;
        }
        let Some(owner_team) = vehicle.team.or(vehicle.home_team) else {
            return;
        };
        if let Some(permille) = self.team_bonuses.sabotage_permille_against(owner_team) {
            let scale = permille as f32 / 1000.0;
            let floor = vehicle.health.max.fmin(1.0);
            vehicle.health.cur = (vehicle.health.max * scale).fmin(vehicle.health.max).fmax(floor);
        }
    }

    /// Per-tick team bonus effects (`bacta_tanks` regen and `garrison` top-up).
    pub(crate) fn tick_team_bonuses(&mut self, dt: f32) {
        if self.team_bonuses.is_empty() {
            return;
        }
        // Bacta Tanks: regenerate alive soldiers' health.
        for u in &mut self.units {
            if !u.alive {
                continue;
            }
            if let Some(permille_per_sec) = self.team_bonuses.bacta_regen_permille_per_sec(u.team)
            {
                if permille_per_sec > 0 && u.health.cur < u.health.max {
                    let heal = u.health.max * (permille_per_sec as f32 / 1000.0) * dt;
                    u.health.cur = (u.health.cur + heal).fmin(u.health.max);
                }
            }
        }
        // Garrison: one-shot reinforcement top-up when at or below threshold.
        if self.outcome.is_none() {
            for team in 0..2usize {
                let Some((threshold_permille, grant_permille)) =
                    self.team_bonuses.garrison_params(team as u8)
                else {
                    continue;
                };
                if self.team_bonuses.garrison_fired[team] {
                    continue;
                }
                let cur = self.battle.teams[team].reinforcements;
                let initial = *self.team_bonuses.garrison_initial[team].get_or_insert(cur);
                if initial <= 0.0 {
                    continue;
                }
                let threshold = initial * (threshold_permille as f32 / 1000.0);
                if cur <= threshold {
                    let grant = initial * (grant_permille as f32 / 1000.0);
                    self.battle.teams[team].reinforcements += grant;
                    self.team_bonuses.garrison_fired[team] = true;
                }
            }
        }
        // Autoturrets: automated defense-grid fire from held command posts.
        if (self.team_bonuses.has_autoturrets(0) || self.team_bonuses.has_autoturrets(1))
            && !self.cps.is_empty()
            && !self.weapon_classes.is_empty()
        {
            self.tick_autoturrets_bonus(dt);
        }
    }

    fn tick_autoturrets_bonus(&mut self, dt: f32) {
        let cp_count = self.cps.len();
        if self.team_bonuses.autoturret_cooldown.len() != cp_count {
            self.team_bonuses.autoturret_cooldown.resize(cp_count, 0.0);
        }
        let mut pending: Vec<(u8, Vec3, Vec3)> = Vec::new();
        for cp_idx in 0..cp_count {
            let cd = (self.team_bonuses.autoturret_cooldown[cp_idx] - dt).fmax(0.0);
            self.team_bonuses.autoturret_cooldown[cp_idx] = cd;
            let cp = &self.cps[cp_idx];
            if cp.killed {
                continue;
            }
            let Some(owner) = cp.owner else {
                continue;
            };
            if !self.team_bonuses.has_autoturrets(owner) || cd > 0.0 {
                continue;
            }
            let muzzle = cp.def.pos + Vec3::Y * AUTOTURRET_MUZZLE_Y;
            let mut best: Option<(f32, usize, Vec3)> = None;
            for (u_idx, u) in self.units.iter().enumerate() {
                if !u.alive || u.mount.is_some() || !u.cloak.visible() {
                    continue;
                }
                if !self.hostile(owner, u.team) {
                    continue;
                }
                let target_pos = u.capsule().center();
                let dist = target_pos.distance(muzzle);
                if dist > AUTOTURRET_RANGE || dist <= 1e-3 {
                    continue;
                }
                if best.is_some_and(|(bd, bi, _)| {
                    dist.total_cmp(&bd).then_with(|| u_idx.cmp(&bi)).is_ge()
                }) {
                    continue;
                }
                if crate::perception::los(self, muzzle, target_pos) {
                    best = Some((dist, u_idx, target_pos));
                }
            }
            if let Some((_, _, target_pos)) = best {
                let dir = (target_pos - muzzle).normalize_or_zero();
                if dir.length_squared() > 0.5 {
                    self.team_bonuses.autoturret_cooldown[cp_idx] = AUTOTURRET_REFIRE_SECS;
                    pending.push((owner, muzzle, dir));
                }
            }
        }
        const SENTINEL_OWNER: UnitHandle = UnitHandle {
            index: u32::MAX,
            gen: 0,
        };
        let shot = [ShotSpec {
            tilt: (0.0, 0.0),
            charge: 0.0,
            stage: 0,
            pitch_spread: 0.0,
            yaw_spread: 0.0,
        }];
        for (owner, muzzle, fwd) in pending {
            let up_ref = if fwd.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
            let right = fwd.cross(up_ref).normalize_or_zero();
            let up = right.cross(fwd).normalize_or_zero();
            let who = Shooter {
                owner: SENTINEL_OWNER,
                team: owner,
                weapon_class: 0,
                is_player: false,
            };
            self.free_shots(who, muzzle, (fwd, right, up), &shot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battle::Battle;
    use crate::sim::heroes::{HeroRules, HeroUnlock, Heroes};
    use crate::sim::tests::{duel, fire, flat_ground, hits};
    use crate::sim::PadState;
    use crate::unit::{UnitClass, UnitSpec};
    use crate::vehicle::{SeatKind, VehicleKind, VehicleSpec};
    use crate::weapon::WeaponClass;
    use crate::TICK_HZ;
    use glam::Vec3;

    #[test]
    fn from_id_and_params_parses_all_ten_bonuses_and_rejects_unknown() {
        let empty = BTreeMap::new();
        for id in [
            "energy_boost",
            "supplies",
            "garrison",
            "bacta_tanks",
            "combat_shielding",
            "sabotage",
            "advanced_blasters",
            "leader",
            "sensor_array",
            "autoturrets",
        ] {
            let cfg = TeamBonusConfig::from_id_and_params(id, &empty)
                .unwrap_or_else(|| panic!("expected known bonus id {id}"));
            assert_eq!(cfg.kind().id(), id);
        }
        assert!(TeamBonusConfig::from_id_and_params("nonexistent", &empty).is_none());
    }

    #[test]
    fn energy_boost_triples_stamina_refill() {
        let make = |boosted: bool| {
            let mut s = Sim::empty(1);
            s.heightfield = Some(flat_ground());
            if boosted {
                s.team_bonuses.activate(
                    0,
                    TeamBonusConfig::EnergyBoost {
                        stamina_regen_permille: DEFAULT_ENERGY_BOOST_PERMILLE,
                    },
                );
            }
            let h = s.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
            s.unit_mut(h).unwrap().soldier.energy = 10.0;
            (s, h)
        };
        let (mut base, hb) = make(false);
        let (mut boost, ho) = make(true);
        let pad = [PadState::default()];
        for _ in 0..TICK_HZ {
            base.step(&pad);
            boost.step(&pad);
        }
        let base_gain = base.unit(hb).unwrap().soldier.energy - 10.0;
        let boost_gain = boost.unit(ho).unwrap().soldier.energy - 10.0;
        assert!(base_gain > 0.0);
        assert!(
            (boost_gain - base_gain * 3.0).abs() < 1e-3,
            "expected 3x stamina gain, got base={base_gain} boost={boost_gain}"
        );
    }

    #[test]
    fn supplies_doubles_reserve_ammo_on_spawn() {
        let mut base = Sim::empty(2);
        base.heightfield = Some(flat_ground());
        let hb = base.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let base_spare = base.unit(hb).unwrap().weapon.spare;
        assert!(base_spare > 0 && base_spare != SPARE_INFINITE);

        let mut boosted = Sim::empty(2);
        boosted.heightfield = Some(flat_ground());
        boosted.team_bonuses.activate(
            0,
            TeamBonusConfig::Supplies {
                clip_mult_permille: DEFAULT_SUPPLIES_PERMILLE,
            },
        );
        let ho = boosted.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let boosted_spare = boosted.unit(ho).unwrap().weapon.spare;
        assert_eq!(boosted_spare, base_spare * 2);
        assert_eq!(
            boosted.unit(ho).unwrap().weapon.issued,
            boosted.unit(ho).unwrap().weapon.clip + boosted_spare
        );
    }

    #[test]
    fn garrison_tops_up_reinforcements_once_at_threshold() {
        let mut s = Sim::empty(3);
        s.battle = Battle::new([100, 100]);
        s.team_bonuses.activate(
            0,
            TeamBonusConfig::Garrison {
                threshold_permille: 200,
                grant_permille: 200,
            },
        );
        // First tick latches initial 100 and does not fire above 20.
        s.step(&[]);
        assert!(!s.team_bonuses.garrison_fired(0));
        assert_eq!(s.battle.teams[0].reinforcements, 100.0);

        // Drop to 20 (== 20% of 100): fires once and adds +20 -> 40.
        s.battle.teams[0].reinforcements = 20.0;
        s.step(&[]);
        assert!(s.team_bonuses.garrison_fired(0));
        assert!((s.battle.teams[0].reinforcements - 40.0).abs() < 1e-4);

        // Drop back to 10: must NOT fire a second time.
        s.battle.teams[0].reinforcements = 10.0;
        s.step(&[]);
        assert!((s.battle.teams[0].reinforcements - 10.0).abs() < 1e-4);
    }

    #[test]
    fn bacta_tanks_regenerates_alive_soldier_health() {
        let mut s = Sim::empty(4);
        s.heightfield = Some(flat_ground());
        s.team_bonuses.activate(
            0,
            TeamBonusConfig::BactaTanks {
                regen_permille_per_sec: 10,
            },
        );
        let h = s.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let max = s.unit(h).unwrap().health.max;
        s.unit_mut(h).unwrap().health.cur = max * 0.5;
        let pad = [PadState::default()];
        for _ in 0..TICK_HZ {
            s.step(&pad);
        }
        let expected = max * 0.5 + max * 0.01;
        let cur = s.unit(h).unwrap().health.cur;
        assert!(
            (cur - expected).abs() < 1e-3,
            "expected {expected}, got {cur}"
        );
    }

    #[test]
    fn combat_shielding_boosts_spawn_and_max_health() {
        let mut base = Sim::empty(5);
        base.heightfield = Some(flat_ground());
        let hb = base.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let base_max = base.unit(hb).unwrap().health.max;

        let mut shielded = Sim::empty(5);
        shielded.heightfield = Some(flat_ground());
        shielded.team_bonuses.activate(
            0,
            TeamBonusConfig::CombatShielding {
                max_health_permille: 1250,
            },
        );
        let hs = shielded.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let u = shielded.unit(hs).unwrap();
        assert!((u.health.max - base_max * 1.25).abs() < 1e-4);
        assert!((u.health.cur - base_max * 1.25).abs() < 1e-4);
    }

    #[test]
    fn sabotage_reduces_enemy_vehicle_spawn_health_only() {
        let mut s = Sim::empty(6);
        s.heightfield = Some(flat_ground());
        s.team_bonuses.activate(
            0,
            TeamBonusConfig::Sabotage {
                enemy_vehicle_health_permille: 250,
            },
        );
        let make_spec = |home_team: u8| VehicleSpec {
            kind: VehicleKind::Hover,
            class: 0,
            home_team: Some(home_team),
            neutral_when_empty: true,
            spawn_pad: None,
            pos: Vec3::ZERO,
            yaw: 0.0,
            seats: vec![SeatKind::Pilot],
            max_health: 1000.0,
            health_type: crate::weapon::HealthType::Vehicle,
        };
        let enemy_v = s.spawn_vehicle(&make_spec(1));
        let friendly_v = s.spawn_vehicle(&make_spec(0));
        assert!((s.vehicle(enemy_v).unwrap().health.cur - 250.0).abs() < 1e-3);
        assert!((s.vehicle(friendly_v).unwrap().health.cur - 1000.0).abs() < 1e-3);
    }

    #[test]
    fn advanced_blasters_applies_ordnance_team_bonus_scale() {
        let run = |bonus: bool| {
            let (mut s, _p, _t) = duel();
            let mut wc = WeaponClass::bf1_rifle();
            wc.ordnance.team_bonus_scale = 0.25;
            s.weapon_classes = vec![wc].into();
            if bonus {
                s.team_bonuses
                    .activate(0, TeamBonusConfig::AdvancedBlasters);
            }
            for _ in 0..20 {
                s.step(&[fire()]);
                let h = hits(&s);
                if let Some((_, dmg)) = h.first() {
                    return *dmg;
                }
            }
            panic!("expected a bolt hit");
        };
        let base_dmg = run(false);
        let bonus_dmg = run(true);
        assert!(
            (bonus_dmg - base_dmg * 1.25).abs() < 1e-3,
            "expected 1.25x damage, got base={base_dmg} bonus={bonus_dmg}"
        );
    }

    #[test]
    fn leader_gates_heroes_under_metagame_rules() {
        let mut s = Sim::empty(8);
        s.heightfield = Some(flat_ground());
        s.metagame_heroes = true;
        // Give both teams a class roster with a hero at class 1.
        let make_class = |max_health: f32| {
            let base = UnitSpec::trooper(0, Vec3::ZERO);
            UnitClass {
                consts: base.consts,
                max_health,
                health_type: base.health_type,
                weapon_class: 0,
                total_clips: 0,
                weapon_slot: 0,
                slots: base.slots,
                jet: false,
                capture_posts: true,
                drops: Default::default(),
                chunk: None,
                droideka: None,
                min: 1,
                max: None,
                unlock_points: 0,
            }
        };
        let regular = make_class(100.0);
        let hero = make_class(600.0);
        s.classes = [vec![regular.clone(), hero.clone()], vec![regular, hero]];
        let rules = HeroRules {
            unlock: HeroUnlock::Points(0),
            ai_candidates: true,
            ..HeroRules::default()
        };
        s.heroes = Some(Heroes::with_rules([Some(1), Some(1)], rules).unwrap());
        s.spawn(&UnitSpec::player_in_slot(0, 0, Vec3::ZERO)).unwrap();
        s.spawn(&UnitSpec::trooper(1, Vec3::new(10.0, 0.0, 0.0)))
            .unwrap();
        // Team 0 has Leader (unlock after 2 s); team 1 has no Leader.
        s.team_bonuses
            .activate(0, TeamBonusConfig::Leader { unlock_secs: 2 });

        let pad = [PadState::default()];
        // Up to and including tick == 2 * TICK_HZ, strictly-greater has not passed yet.
        while s.tick < 2 * u64::from(TICK_HZ) {
            s.step(&pad);
            assert!(!s.heroes.as_ref().unwrap().teams[0].unlocked);
            assert!(!s.heroes.as_ref().unwrap().teams[1].unlocked);
        }
        // This step runs tick_heroes at s.tick == 2 * TICK_HZ: still locked.
        s.step(&pad);
        assert!(!s.heroes.as_ref().unwrap().teams[0].unlocked);
        assert!(!s.heroes.as_ref().unwrap().teams[1].unlocked);

        // Next step runs tick_heroes at s.tick == 2 * TICK_HZ + 1: team 0 unlocks, team 1 stays locked.
        s.step(&pad);
        assert!(s.heroes.as_ref().unwrap().teams[0].unlocked);
        assert!(!s.heroes.as_ref().unwrap().teams[1].unlocked);
    }

    #[test]
    fn sensor_array_is_queryable_per_team() {
        let mut s = Sim::empty(9);
        assert!(!s.team_has_sensor_array(0));
        assert!(!s.team_has_sensor_array(1));
        s.team_bonuses.activate(1, TeamBonusConfig::SensorArray);
        assert!(!s.team_has_sensor_array(0));
        assert!(s.team_has_sensor_array(1));
    }

    #[test]
    fn changed_integer_parameter_changes_effect() {
        let mut params = BTreeMap::new();
        params.insert("spawn_health_permille".to_string(), 1500);
        let cfg = TeamBonusConfig::from_id_and_params("combat_shielding", &params).unwrap();

        let mut base = Sim::empty(10);
        base.heightfield = Some(flat_ground());
        let hb = base.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let base_max = base.unit(hb).unwrap().health.max;

        let mut tuned = Sim::empty(10);
        tuned.heightfield = Some(flat_ground());
        tuned.team_bonuses.activate(0, cfg);
        let ht = tuned.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        assert!((tuned.unit(ht).unwrap().health.max - base_max * 1.5).abs() < 1e-4);

        let mut regen_params = BTreeMap::new();
        regen_params.insert("regen_permille_per_sec".to_string(), 50);
        let regen_cfg = TeamBonusConfig::from_id_and_params("bacta_tanks", &regen_params).unwrap();
        let mut healer = Sim::empty(10);
        healer.heightfield = Some(flat_ground());
        healer.team_bonuses.activate(0, regen_cfg);
        let hh = healer.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let max = healer.unit(hh).unwrap().health.max;
        healer.unit_mut(hh).unwrap().health.cur = max * 0.5;
        let pad = [PadState::default()];
        for _ in 0..TICK_HZ {
            healer.step(&pad);
        }
        let expected = max * 0.5 + max * 0.05;
        assert!((healer.unit(hh).unwrap().health.cur - expected).abs() < 1e-3);
    }

    #[test]
    fn hash_unchanged_when_team_bonuses_empty_and_changes_when_active() {
        let mut s = Sim::empty(11);
        let empty_hash = s.hash();
        assert!(s.team_bonuses.is_empty());
        assert!(!s.metagame_heroes);

        s.team_bonuses.activate(0, TeamBonusConfig::SensorArray);
        assert_ne!(s.hash(), empty_hash);

        s.team_bonuses = TeamBonuses::default();
        assert_eq!(s.hash(), empty_hash);

        s.metagame_heroes = true;
        assert_ne!(s.hash(), empty_hash);
        s.metagame_heroes = false;
        assert_eq!(s.hash(), empty_hash);
    }

    #[test]
    fn autoturrets_defends_held_command_posts_deterministically() {
        use crate::cp::{CommandPost, CpDef};
        use crate::region::Region;

        let run = |active: bool| {
            let mut s = Sim::empty(12);
            s.heightfield = Some(flat_ground());
            if active {
                s.team_bonuses.activate(0, TeamBonusConfig::Autoturrets);
            }
            let cp = CommandPost::new(
                CpDef {
                    name: "cp1".into(),
                    pos: Vec3::ZERO,
                    capture: Region::sphere(Vec3::ZERO, 10.0),
                    control: None,
                    value_bleed: 0,
                    value_atk: [10, 10],
                    value_def: [10, 10],
                    spawn_nodes: Vec::new(),
                    capture_time: 10.0,
                    neutralize_time: 12.0,
                },
                Some(0),
            );
            s.cps.push(cp);
            let foe = s
                .spawn(&UnitSpec::trooper(1, Vec3::new(15.0, 0.0, 0.0)))
                .unwrap();
            let start_hp = s.unit(foe).unwrap().health.cur;
            for _ in 0..TICK_HZ {
                s.step(&[]);
            }
            let end_hp = s.unit(foe).map_or(0.0, |u| u.health.cur);
            (start_hp, end_hp, s.hash())
        };

        let (base_start, base_end, _) = run(false);
        assert!(
            (base_end - base_start).abs() < 1e-3,
            "without Autoturrets, CP should not fire on foe"
        );

        let (turret_start, turret_end, hash_a) = run(true);
        let (_, _, hash_b) = run(true);
        assert!(
            turret_end < turret_start,
            "Autoturrets defense grid should damage enemy near held CP: start={turret_start} end={turret_end}"
        );
        assert_eq!(hash_a, hash_b, "Autoturrets defense grid must be deterministic");
    }
}
