//! Aim lead, target error radius and bubble offsets for foot gunners.

use super::{bubble, error_vector};
use crate::ai::draw::{unit_dir, SALT_ERR_DIR};
use crate::ai::state::AiState;
use crate::ai::{ERR_SPEED_TERM, THINK_PERIOD};
use crate::autoturret::Turret;
use crate::collision::lead_point;
use crate::fmath;
use crate::fmath::FloatExt;
use crate::perception;
use crate::remote::Droid;
use crate::sim::Sim;
use crate::soldier::Stance;
use crate::unit::{Unit, UnitHandle};
use crate::weapon::WeaponClass;
use glam::Vec3;

/// The aim point at a SEEN enemy `e` from `eye`, for a bolt of `speed` out of
/// a weapon of class `wc` (on foot and in a seat, VTAI). BF2: the lead point
/// offset by the TARGET's own [`radius`] along the SHOOTER's direction
/// (`unit::AimBlock`), through `error_vector` (card CLSE2). BF1: the lead
/// point offset by the shooter's own tracked error `st.err`, whole, in a direction
/// drawn anew each think - D10's model, PROVISIONAL and known wrong: the
/// PS2's BF1 bot aims at the lead point with NO error vector
/// (`analysis/re-soldier-ai.md` 18.5: B1 `FUN_00233200` -> `FUN_00232a70`; a
/// still PS2 bot's view ray passes its target at a flat 0.06 m at every
/// range). That rule is built and measured and held back (card CLSE2B): with
/// it the port's BF1 bots kill from farther off (an enemy within 20 m 10.9
/// -> 8.1 % of unit time on the 16 BF1 maps), away from the PS2, until the
/// far fire is the PS2's (card CLSE4).
///
/// `swept`: the lead is [`swept_lead`]'s, where the bolt's whole-tick
/// sweeps meet the target; otherwise the plain intercept.
#[allow(clippy::too_many_arguments)]
pub(in crate::ai) fn seen_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    e: &Unit,
    speed: f32,
    wc: &WeaponClass,
    swept: bool,
) -> Vec3 {
    seen_aim_sighted(sim, me, st, eye, e, speed, wc, swept).0
}

/// [`seen_aim`], and whether its sight ray from `eye` reached the target
/// (`Some(clear)`) when it cast one: a soldier on foot aimed at from foot.
/// Issue #189: the trigger reads the answer ([`run`]) instead of casting
/// its own ray.
#[allow(clippy::too_many_arguments)]
pub(in crate::ai) fn seen_aim_sighted(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    e: &Unit,
    speed: f32,
    wc: &WeaponClass,
    swept: bool,
) -> (Vec3, Option<bool>) {
    // Issue #182: a soldier on foot whose centre is behind a wall edge but
    // whose head shows is aimed at the head (`perception::sight_point`).
    let on_foot = e.mount.is_none() && sim.unit(me).is_some_and(|u| u.mount.is_none());
    let (c, clear) = match on_foot {
        true => {
            let p =
                perception::sight_point(sim, eye, e, crate::collision::HullFilter::All, [None; 2]);
            (p.unwrap_or_else(|| sim.aim_points(e).0), Some(p.is_some()))
        }
        false => (sim.aim_points(e).0, None),
    };
    let own = sim.unit(me).map_or(Vec3::ZERO, |u| u.soldier.vel);
    let aim = match swept {
        true => eye + swept_lead(c - eye, e.soldier.vel, own, speed, crate::TICK_DT),
        false => lead_point(c - eye, e.soldier.vel, speed).map_or(c, |rel| eye + rel),
    };
    let Some(u) = sim.unit(me) else {
        return (aim, clear);
    };
    // The cap is the shooter's skill's, under the tier's override (Elite).
    // An eased Hunt bot's offset is widened past it, and an adaptive-difficulty
    // drift scales it (`Sim::aim_widen`).
    let cap = sim.skill_of(u).err_cap;
    let moving = e.soldier.vel.length() / e.consts.max_speed.fmax(0.1);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let vis = e.cloak.visibility();
        let r = radius(1.0, 1.0, st.err, moving, vis, cap) * sim.aim_widen(u);
        return (aim + bf1_error_dir(sim, me) * r, clear);
    }
    let r = soldier_error_radius(e, cap) * sim.aim_widen(u);
    let off = error_vector(
        sim,
        me,
        e,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    );
    (aim + off, clear)
}

pub(crate) fn soldier_error_radius(target: &Unit, cap: f32) -> f32 {
    radius(
        target.consts.aim_size,
        stance_factor(target.soldier.stance),
        target.aim.err,
        target.soldier.vel.length() / target.consts.max_speed.fmax(0.1),
        target.cloak.visibility(),
        cap,
    )
}

/// Below this ordnance speed (m/s) [`swept_lead`] leads nothing: the sweep
/// count divides by the speed.
const MIN_LEAD_SPEED: f32 = 1e-3;

/// Where a bolt of `speed` fired this tick meets a target `rel` from the
/// shooter's eye moving at `vel`, relative to the eye, for a shooter moving
/// at `own`. Both games move the target point on by the two units' relative
/// velocity over a frame before solving the intercept (BF1 `FUN_00232a70`,
/// `analysis/re-soldier-ai.md` 18.5; BF2 the same). The port's own form of
/// that rule: a bot thinks before anyone moves, the bolt leaves after the
/// shooter's move and sweeps a whole tick at a time against targets that
/// stand still within the sweep. So the target is where it is after
/// `first` s of its own move (a tick for a soldier, none for a droid,
/// which moves after the bolts), the shooter's tick of move is taken off,
/// and the flight is counted in whole ticks: the sweep that reaches the
/// target meets it where that tick left it. An ordnance with no speed (a
/// class without one) leads nothing: the aim is the target as it stands.
pub(super) fn swept_lead(rel: Vec3, vel: Vec3, own: Vec3, speed: f32, first: f32) -> Vec3 {
    if speed.is_nan() || speed <= MIN_LEAD_SPEED {
        return rel;
    }
    let dt = crate::TICK_DT;
    let start = rel - own * dt + vel * first;
    // The least whole number of sweeps `n` with |start + vel (n - 1) dt|
    // <= speed n dt: the intercept time of the point a tick behind `start`,
    // rounded up to whole ticks.
    let n = lead_point(start - vel * dt, vel, speed)
        .map_or(1.0, |p| (p.length() / (speed * dt)).ceil().fmax(1.0));
    start + vel * (dt * (n - 1.0))
}

/// The way `me`'s own aim error points this tick (BF2, [`crate::unit::AimBlock`]).
/// [ours] A bot's block turns its direction once a think (every 5th tick),
/// and the aim point, with every gun that follows it in one tick, jumped
/// with it: 0.3-2 deg each 5th tick on the Geonosis cannon from 5 m
/// (playtest 2026-10-29, "small and fast like a vibration"). Here the
/// direction turns from the last think's to this one's a fifth a tick, so
/// it reaches each think's `dir` on the tick before the next think: the
/// same directions, one think later, with no step. A human's block thinks
/// every tick.
pub(super) fn error_dir(sim: &Sim, me: UnitHandle, u: &Unit) -> Vec3 {
    let b = &u.aim;
    if u.is_human() || b.from == Vec3::ZERO {
        return b.dir;
    }
    let p = crate::unit::AimBlock::PERIOD;
    let f = ((sim.tick + u64::from(me.index)) % p + 1) as f32 / p as f32;
    turn_toward(b.from, b.dir, f)
}

/// BF1's error direction this tick (D10): [ours] turned from this think's
/// drawn direction to the next one's over the think's ticks, as
/// [`error_dir`], in place of a new direction in one tick every think.
pub(super) fn bf1_error_dir(sim: &Sim, me: UnitHandle) -> Vec3 {
    let k = sim.tick / THINK_PERIOD;
    let f = (sim.tick % THINK_PERIOD + 1) as f32 / THINK_PERIOD as f32;
    let at = |k: u64| unit_dir(me.index, k, me.gen, SALT_ERR_DIR);
    turn_toward(at(k), at(k + 1), f)
}

/// The unit vector `f` of the way round from unit `a` to unit `b`.
fn turn_toward(a: Vec3, b: Vec3, f: f32) -> Vec3 {
    let n = a.cross(b);
    let s = n.length();
    let c = a.dot(b);
    if s < 1e-4 {
        // The same way, or opposite: turn about any axis across `a`.
        if c > 0.0 {
            return b;
        }
        let k = a.any_orthonormal_vector();
        let (si, co) = fmath::sin_cos(std::f32::consts::PI * f);
        return a * co + k * si;
    }
    let (si, co) = fmath::sin_cos(fmath::atan2(s, c) * f);
    let k = n / s;
    a * co + k.cross(a) * si
}

/// BF2's size term of the aim error at a remote droid: 0.17, read live as
/// radius / ((3 - 2 vis) x err) (`analysis/re-soldier-ai.md` 21.3).
const DROID_AIM_SIZE: f32 = 0.17;

/// [`seen_aim`] at a remote droid. The error block is the one the droid's
/// controller hangs off (21.3: a unit's block is the controllable it drives):
/// the owner's error, the stance slot's constant 1.0, the droid's own speed
/// over its `MaxSpeed`, no concealment (5.3: 1.0 for what is not a soldier),
/// and a human's only while the human drives it. `swept` as for
/// [`seen_aim`]; a droid moves after the bolts in a tick, so the first
/// sweep meets it where the bot saw it.
#[allow(clippy::too_many_arguments)]
pub(in crate::ai) fn droid_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    d: &Droid,
    speed: f32,
    wc: &WeaponClass,
    swept: bool,
) -> Vec3 {
    let own = sim.unit(me).map_or(Vec3::ZERO, |u| u.soldier.vel);
    let aim = match swept {
        true => eye + swept_lead(d.pos - eye, d.vel, own, speed, 0.0),
        false => lead_point(d.pos - eye, d.vel, speed).map_or(d.pos, |rel| eye + rel),
    };
    let (Some(u), Some(c)) = (sim.unit(me), sim.droid_class(d)) else {
        return aim;
    };
    let cap = sim.aim_err_cap(u);
    let moving = d.vel.length() / c.max_speed.fmax(0.1);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let r = radius(1.0, 1.0, st.err, moving, 1.0, cap) * sim.aim_widen(u);
        return aim + bf1_error_dir(sim, me) * r;
    }
    let owner = sim.unit(d.owner);
    let err = owner.map_or(0.0, |o| o.aim.err);
    let r = radius(DROID_AIM_SIZE, 1.0, err, moving, 1.0, cap) * sim.aim_widen(u);
    let human = d.controlled && owner.is_some_and(|o| o.is_human());
    aim + bubble(
        sim,
        me,
        human,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    )
}

/// [`seen_aim`] at an auto-turret: its centre under the shooter's error, as
/// at a still droid, with the droid's size term. PROVISIONAL (the PS2's size
/// term for this model was not read live).
pub(in crate::ai) fn turret_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    t: &Turret,
    wc: &WeaponClass,
) -> Vec3 {
    let aim = t.centre();
    let Some(u) = sim.unit(me) else {
        return aim;
    };
    let cap = sim.aim_err_cap(u);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let r = radius(1.0, 1.0, st.err, 0.0, 1.0, cap) * sim.aim_widen(u);
        return aim + bf1_error_dir(sim, me) * r;
    }
    let err = sim.unit(t.owner).map_or(st.err, |o| o.aim.err);
    let r = radius(DROID_AIM_SIZE, 1.0, err, 0.0, 1.0, cap) * sim.aim_widen(u);
    aim + bubble(
        sim,
        me,
        false,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    )
}

pub(in crate::ai) fn station_aim(
    sim: &Sim,
    me: UnitHandle,
    st: &AiState,
    eye: Vec3,
    s: &crate::sim::Station,
    wc: &WeaponClass,
) -> Vec3 {
    let aim = s.sphere_centre;
    let Some(u) = sim.unit(me) else {
        return aim;
    };
    let cap = sim.aim_err_cap(u);
    if sim.ground_rules != crate::soldier::GroundRules::Bf2 {
        let r = radius(1.0, 1.0, st.err, 0.0, 1.0, cap) * sim.aim_widen(u);
        return aim + bf1_error_dir(sim, me) * r;
    }
    let r = radius(DROID_AIM_SIZE, 1.0, st.err, 0.0, 1.0, cap) * sim.aim_widen(u);
    aim + bubble(
        sim,
        me,
        false,
        error_dir(sim, me, u) * r,
        (aim - eye).length(),
        wc,
    )
}

/// BF2's error radius at a target (B2 `FUN_002ae4d0`, 18.2 and 18.3; 80 rows
/// of PS2 RAM reproduce it, `tests/radius_rows.rs`): `size` x (3 - 2 x `vis`) x
/// min(`err` x `stance` x (1 + 0.6 x `moving`), `cap`) - `size` the target's
/// model term (`SoldierConstants::aim_size`), `stance` its
/// [`stance_factor`], `err` its block's error, `moving` its speed over its
/// MaxSpeed, `cap` the skill's.
pub(crate) fn radius(size: f32, stance: f32, err: f32, moving: f32, vis: f32, cap: f32) -> f32 {
    size * (3.0 - 2.0 * vis) * (err * stance * (1.0 + ERR_SPEED_TERM * moving)).fmin(cap)
}

/// What a target's stance does to its error, inside the cap (B2
/// `FUN_0024ea00`, 18.2: the stance word's 1 crouch, 2 / 3 / 4 prone, sprint
/// and jump, 5 roll): a crouched target is aimed at half again as badly, a
/// sprinting or jumping one twice, a rolling one three times. `Fall` is not
/// one of the PS2's five and keeps 1.0 (OURS).
pub(super) fn stance_factor(stance: Stance) -> f32 {
    match stance {
        Stance::Crouch => 1.5,
        Stance::Prone | Stance::Sprint | Stance::Jump => 2.0,
        Stance::Roll => 3.0,
        // Not one of the five either (OURS): a thrown or fallen body. The
        // jets are the PS2's states 6 and 7, outside the five: 1.0.
        Stance::Stand
        | Stance::Fall
        | Stance::Jet
        | Stance::Hover
        | Stance::Thrown
        | Stance::Tumble
        | Stance::GetUp
        | Stance::Dead => 1.0,
    }
}

/// BF2 scales a bot's error by 0.3 against a target that carries no human
/// (`analysis/re-soldier-ai.md` 17.2, B2 `FUN_002a4cc8`).
pub(in crate::ai) const ERR_BOT_SCALE: f32 = 0.3;
