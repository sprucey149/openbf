//! Fixed-step deterministic sim — the capture/replay spine (PLAN.md
//! §Determinism) and, from P4, the combat world: units (soldier + health +
//! weapon), bolts, damage, deaths feeding `Battle`, BF1 aim assist, dev
//! cheats. No wall-clock, no OS randomness: `SimRng` (SCE rand) + `GameLcg`
//! (inline gameplay LCG) are the only entropy, both seeded from the log.
//!
//! Tick order (one `step`): confirmed Respawn command →
//! 0a the spawn screen's class choice → 0 respawns
//! (member timer, spawn wave, alive-AI cap) → 0b squad commands (Phase D) →
//! 1 the commander (Phase B) → 1b controllers → per-unit pads → 1c the use
//! input (enter / exit, VSEAT) → 2 player aim assist → doors → 3 soldier movement (a human's zoom press first, card ZOOM; a
//! rider's pad drives its vehicle instead; + 3a wall pass; 3a' the floor
//! contact under the new feet; then the hovers and their riders; 3b unit
//! separation; 3c environmental death: the kill floor, the death regions) → 4
//! weapon cycles (a soldier's channels, switches and held weapons first, card
//! GREN) → bolt spawns (predictive raycast) and throws → 4' a lagged LAN
//! player's new bolts swept through the volumes he saw (`lag_comp`) → 5 bolt flight →
//! impacts → damage/death → 5b the thrown grenades (fuse, flight, sweep,
//! blast) → 5c the pickups (flight, life, the touch; card PWUP) → 5c' the health / ammo
//! droids' passes (card PWST) → 6 command posts → bleed → domination → outcome → 7 the
//! vehicle pads (follow, decay, spawn); tick++; the tick's hit volumes kept
//! for lag compensation. `Sim::step_predicted` (LAN prediction,
//! presentation only) is the same tick with no bot think.
//! Events for the tick are left in `events`.
//!
//! ## Where the code lives
//!
//! `state` owns the world, queries and hash; `input` owns pads, logs and aim
//! assist; `spawn` owns class selection, spawns and waves; `step` orders each
//! tick and separates units. `combat` resolves bolt impacts and deaths;
//! `round` updates posts and outcome; `guns` handles mounted weapons;
//! `vehicles` owns vehicle slots and pads; `doors` advances door bodies and events; `seats` handles entry, exit and
//! drivers; `blast` applies area damage; `bounds` defines the playable level;
//! `ordnance` handles weapon channels, throws and grenade flight; `pickups`
//! owns dropped items; `trace` writes the optional observational state stream; `stations` runs health/ammo droids;
//! `lag_comp` keeps the hit-volume history and compensates a LAN player's shots. Public types are
//! re-exported here; shared test fixtures stay in this facade.

mod abilities;
pub mod adaptive;
mod animated_props;
mod awards;
mod axis_clamp;
mod beam;
mod blast;
mod boundary;
mod bounds;
mod buffs;
mod building_turrets;
mod burn;
mod cloaks;
mod combat;
pub mod ctf;
mod damage_regions;
pub mod deathmatch;
mod deck;
mod destroyable_posts;
mod doors;
mod droid_death;
mod droidekas;
mod embed;
mod emitter;
mod fall_credit;
mod fambaa;
mod fatray;
mod flyer_assist;
mod flyer_contact;
pub(crate) mod flyer_seek;
mod flyers;
mod foot_lock;
mod force;
mod guided;
mod guns;
mod headroom;
mod hero_bodies;
pub mod heroes;
mod hover_pairs;
mod input;
pub mod lag_comp;
mod landing;
mod lock_on;
mod look;
mod mines;
mod missiles;
mod native_teams;
mod ordnance;
mod pickups;
mod pilot_threats;
mod population;
mod remotes;
mod repair;
mod rescue;
#[cfg(test)]
mod rider_health_tests;
mod round;
mod round_rules;
mod run_over;
mod saber;
mod saber_throw;
mod seat_assist;
mod seats;
pub mod self_turrets;
mod space_assault;
mod space_balance;
mod spawn;
mod state;
mod stations;
mod step;
mod target_hints;
pub mod team_bonus;
pub mod think_pool;
mod tow;
pub mod trace;
mod traffic;
mod turrets;
mod vehicles;
mod water;
mod weak_lock;

pub use awards::{
    medal_level, medal_threshold, MedalCounts, SlotKeep, DEFAULT_REPAIR_SCALE, ENDURANCE,
    ENDURANCE_MEDAL, MEDAL_THRESHOLDS, TECHNICIAN_MEDAL, WEAPON_MEDALS,
};
pub use beam::{Beam, SeatBeam};
pub use blast::{soldier_blast_sphere, BLAST_GATHER_MAX};
pub use bounds::{
    Level, ReturnPath, BOUND_DROP, KILL_FLOOR_DROP, LEVEL_HUBS, LEVEL_RISE, UNDER_MAP_SPEED,
};
pub use buffs::{Buffs, GUARDIAN, GUARDIAN_MEDAL, WAR_HERO, WAR_HERO_MEDAL};
pub use building_turrets::{BuildingTurret, PosedBody, PosedParts, TurretFall};
pub use ctf::{
    CaptureRegion, CtfMode, CtfState, Flag, FlagStatus, GroundFlag, DEFAULT_CAPTURE_REGION_RADIUS,
    DEFAULT_CTF_SCORE_LIMIT, FLAG_REPICKUP_DELAY, FLYER_PICKUP_RADIUS, GROUND_CARRIED_OFFSET,
    GROUND_FLAG_RETURN_TIMEOUT, SOLDIER_PICKUP_RADIUS, SPACE_CARRIED_OFFSET,
    SPACE_FLAG_RETURN_TIMEOUT,
};
pub use damage_regions::{DamageRegion, TimedDeathRegion};
pub use droid_death::PUSHED_DEAD_HEALTH;
pub use droidekas::{capsule_of as droideka_capsule, FLOOR_SNAP as DROIDEKA_FLOOR_SNAP};
pub use embed::{Embed, EMBED_NAMES, EMBED_OVERLAP, EMBED_UNDER};
pub use fall_credit::{ForcedMove, FORCED_GRACE, FORCED_MAX};
pub use fambaa::{dome_entry, Dome, Fambaa, FambaaRole, FambaaShield, DOME_HALF, SHIELD_MAX};
pub use flyers::FlightLimits;
pub use foot_lock::FootLock;
pub use guns::SeatLook;
pub use hero_bodies::{
    nine_numbers, nine_yaw_limited, HeroRiderFrames, SeatedBodies, SeatedBody, SeatedKey, NINE_GRID,
};
pub use input::{
    buttons, AimTarget, HeldEat, InputLog, PadState, ScreenPick, TrackedCombat, TrackedHand,
    TrackedShot, TrackedThrow, LOOK_SCALE, LOOK_UNIT,
};
pub use lock_on::{LockOn, LockTarget};
pub use look::{LookPreview, MOUSE_STEER};
pub use native_teams::{draw_class, AllySpawn, NativeClassDraw, NativeSpawnPost};
pub use pickups::{
    DropTable, ItemClass, Pickup, BODY_AHEAD, BODY_RADIUS, DROP_HEIGHT, DROP_SIDE_SPEED,
    ITEM_GRAVITY, ITEM_POOL_DEFAULT, LIFE_END, MAX_DROPS, TAKE_AGE,
};
pub use rescue::{Rescue, RESCUE_EVERY, RESCUE_PATIENCE};
pub use round::scale_reinforcements;
pub(crate) use round_rules::RoundRules;
pub use seats::{ENTER_REACH, EXIT_RING};
pub use space_assault::{
    CapitalMeter, CriticalSystem, FrigateTurrets, LinkedTurretSet, ShieldGroup, SpaceAssault,
    DEFAULT_SCORE_LIMIT, FIGHTER_KILL_POINTS, POST_KILL_RANGE_SQ, SPACE_END_TICKS,
    SPENT_MAX_HEALTH, UNMANNED_FLYER_POINTS,
};
pub use space_balance::SpaceBalance;
pub use spawn::{
    ClassAmmo, ClassRefusal, JoinError, SideChoice, SpawnStage, SpawnWaves, CLASS_CHANGE_FACING,
    MAX_PLAYER_SLOTS,
};
pub use state::{
    omni_radius_for, AssistProfile, Call, Cheats, DeathCause, Event, Hazard, MissionAi, NavStats,
    Sim, TickCost, UnitCost, BLAST_AGE, HAZARD_RADIUS, OUTCOME_DRAW, SNIPE_SUITABILITY_DEFAULT,
    STATIC_DIGEST_GROUPS,
};
pub use stations::{
    Station, StationAnim, StationClass, StationDamageEffect, StationMotion, StationParts,
    DELAY_DEFAULT as STATION_DELAY_DEFAULT, GATHER_MAX as STATION_GATHER_MAX,
};
pub use target_hints::{TargetHint, TargetHints};
pub use team_bonus::{TeamBonusConfig, TeamBonusKind, TeamBonuses};
pub use tow::TowCable;
pub use weak_lock::{GROUND_WEAK_SPOT_FACTOR, HEAVY_WALKER_WEAK_SPOT_FACTOR};

#[cfg(test)]
mod xdet_tests;

#[cfg(test)]
mod tests {
    //! The fixtures the parts' test modules share; each part's own tests
    //! live beside its code, in that part's `mod tests`.
    use crate::cp::CpDef;
    use crate::heightfield::Heightfield;
    use crate::sim::{buttons, PadState, Sim};
    use crate::unit::{Controller, UnitHandle, UnitSpec};
    use glam::Vec3;

    /// Flat ground at y = 0 over ±2 km. A `Sim` with NO heightfield now floors
    /// at [`crate::collision::NO_GROUND`] (−300) rather than 0, so the tests
    /// that were written against the old 0-fallback say what they meant.
    pub(super) fn flat_ground() -> Heightfield {
        Heightfield {
            size: 2,
            unit: 4000.0,
            offset_x: 2000.0,
            offset_z: 2000.0,
            heights: vec![0.0; 4],
        }
    }

    pub(super) fn hits(s: &Sim) -> Vec<(u32, f32)> {
        s.events
            .iter()
            .filter_map(|e| match e {
                crate::sim::Event::Hit { victim, damage, .. } => Some((victim.index, *damage)),
                _ => None,
            })
            .collect()
    }

    /// Player at the origin facing -Z, target trooper 20 m ahead.
    pub(super) fn duel() -> (Sim, UnitHandle, UnitHandle) {
        let mut s = Sim::empty(7);
        s.heightfield = Some(flat_ground());
        let p = s.spawn(&UnitSpec::player(0, Vec3::ZERO)).unwrap();
        let t = s
            .spawn(&UnitSpec::trooper(1, Vec3::new(0.0, 0.0, -20.0)))
            .unwrap();
        (s, p, t)
    }

    pub(super) fn fire() -> PadState {
        PadState {
            buttons: buttons::FIRE,
            ..Default::default()
        }
    }

    pub(super) fn sphere_cp(name: &str, pos: Vec3, r: f32, major: bool) -> CpDef {
        let (capture_time, neutralize_time) = CpDef::class_times(major);
        CpDef {
            name: name.into(),
            pos,
            capture: crate::region::Region::sphere(pos, r),
            control: None,
            value_bleed: 10,
            value_atk: [100, 100],
            value_def: [100, 100],
            spawn_nodes: vec![
                (pos + Vec3::new(2.0, 0.0, 2.0), 0.0),
                (pos - Vec3::X * 2.0, 0.0),
            ],
            capture_time,
            neutralize_time,
        }
    }

    pub(super) fn ai(team: u8, pos: Vec3, yaw: f32) -> UnitSpec {
        UnitSpec {
            controller: Controller::Ai,
            yaw,
            ..UnitSpec::trooper(team, pos)
        }
    }
}
