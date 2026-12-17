//! Fire discipline, heat burst limits, tap firing and aim-tracker slew.

use crate::ai::draw::{unit_unit, SALT_BURST, SALT_TAP};
use crate::ai::state::AiState;
use crate::ai::{SLEW_COS, SLEW_SIN};
use crate::fmath::FloatExt;
use crate::sim::Sim;
use crate::unit::{Unit, UnitHandle};
use crate::weapon::WeaponClass;
use glam::Vec3;

/// [`AiState::burst`] of a weapon with unlimited rounds: a burst that no
/// shot count ends (card BRSTU).
const HEAT_BURST: u8 = u8::MAX;

/// The weapon a burst is fired with, as [`fire_discipline`] reads it.
#[derive(Clone, Copy, Debug)]
pub(in crate::ai) struct Meter {
    /// The weapon's heat now, 0..1 (`WeaponState::heat`).
    pub heat: f32,
    /// Unlimited rounds: `RoundsPerClip` under 1 or an endless reserve.
    pub unlimited: bool,
}

/// D11's burst counter, once per tick before the fire decision (on foot and
/// in a seat, VTAI); FIRE goes down only while a burst runs (`st.burst > 0`)
/// and the pause has passed. `wc` is the weapon fired: the bounds and the
/// pause are its class's Barrage keys (card CLSE4).
///
/// Card BRSTU (`analysis/re-soldier-ai.md` 23.2, B2 `FUN_002bac98`, B1
/// `FUN_0023c9c8`): the PS2's n counts ROUNDS spent, so a weapon with
/// unlimited rounds (every seat gun, the repeater, the chaingun) is never
/// held to n ([`HEAT_BURST`]). The meter is the heat: a burst starts only
/// when n shots' heat fits in what is left ([`heat_fits`]) and ends when
/// one more salvo would not ([`heat_spent`]), then the class's pause from
/// that tick. With `HeatPerShot` 0 an unlimited burst lasts as long as the
/// bot fires. A counted weapon's burst: the previous tick's shot spends one
/// and an empty burst starts the pause, counted from that last shot.
/// Not built: a bot that stops wanting to fire owes no pause on the PS2
/// (23.3), and its next burst draws a new n. So the n a waiting burst tests
/// is redrawn each tick here: an n kept until the want drops would hold a
/// gun whose n shots cost exactly a full meter (not over 1, so not capped:
/// BF1 Hoth's turret cannon, 4 x 0.25) off for as long as it has a target.
pub(in crate::ai) fn fire_discipline(
    sim: &Sim,
    me: UnitHandle,
    u: &Unit,
    st: &mut AiState,
    wc: &crate::weapon::WeaponClass,
    m: Meter,
    skill: &crate::skill::Skill,
) {
    // A weapon switch across the two kinds ends the burst, owing nothing.
    if (st.burst == HEAT_BURST) != m.unlimited && st.burst != 0 {
        st.burst = 0;
    }
    if st.burst > 0 && st.burst != HEAT_BURST && sim.tick > 0 && u.last_shot_tick == sim.tick - 1 {
        st.burst -= 1;
        if st.burst == 0 {
            st.pause_until = u.last_shot_tick + pause_ticks(sim.ground_rules, wc, skill);
        }
    }
    if st.burst > 0 && heat_spent(wc, m.heat) {
        st.burst = 0;
        st.pause_until = sim.tick + pause_ticks(sim.ground_rules, wc, skill);
    }
    if st.burst == 0 && sim.tick >= st.pause_until {
        let n = burst_len(sim.ground_rules, wc, me, sim.tick, skill);
        if heat_fits(wc, n, m.heat) {
            st.burst = if m.unlimited { HEAT_BURST } else { n };
        }
    }
}

/// One salvo's heat (`HeatPerShot` x `ShotsPerSalvo`), and the salvo's shot
/// count (at least one).
fn salvo_heat(wc: &WeaponClass) -> (f32, f32) {
    let s = wc.shots_per_salvo.max(1) as f32;
    (wc.heat_per_shot * s, s)
}

/// The PS2's start test (state 2): n shots' heat, whole salvos, capped at
/// 0.99, under what is left of the meter.
pub(crate) fn heat_fits(wc: &WeaponClass, n: u8, heat: f32) -> bool {
    let (h, s) = salvo_heat(wc);
    let mut cost = (f32::from(n) / s).ceil() * h;
    if cost > 1.0 {
        cost = 0.99;
    }
    cost < 1.0 - heat
}

/// The PS2's end test (state 3): the heat is within one salvo (capped at
/// 0.99) and 0.0001 of full.
pub(crate) fn heat_spent(wc: &WeaponClass, heat: f32) -> bool {
    let (mut h, _) = salvo_heat(wc);
    if h >= 1.0 {
        h = 0.99;
    }
    1.0 - h - 0.0001 <= heat
}

/// Card STTAP: one tick of a bot's trigger on a `TriggerSingle` weapon
/// (`analysis/re-round-stalls.md` §2 C4) — is FIRE down this tick? `want` is
/// the fire decision before any cadence. A press that lands in the weapon's
/// ShotDelay, reload or overheat fires nothing, as on the PS2.
///
/// - **BF2** (`FUN_002baf70`): a press lasts one tick, sets the gate and draws
///   the re-arm `U(0.2, 2.0) × tap_x` s; every other wanting tick releases,
///   and clears the gate once the re-arm has passed. An idle tick sets the
///   gate with nothing to wait for, so the first press comes on the second
///   wanting tick. A sniper (TriggerSingle and ZoomMax ≥ 6, `FUN_002ace10`)
///   goes to `FUN_002baa38` instead: one press, then `U(2, 3)` s.
/// - **BF1** (`FUN_0023cc20` inside `FUN_0023cd40`): the trigger byte runs
///   1 → 2 → −1 → −2 → 1 while the bot wants to fire, a fresh press every
///   fourth tick; a sniper first passes `FUN_0023c698`'s `U(2, 3)` s cooldown.
///   PROVISIONAL: that function's `weapon+0xcc == 0` test is taken as true.
pub(in crate::ai) fn tap(
    sim: &Sim,
    me: UnitHandle,
    st: &mut AiState,
    wc: &crate::weapon::WeaponClass,
    skill: &crate::skill::Skill,
    want: bool,
) -> bool {
    let hz = crate::TICK_HZ as f32;
    let draw = unit_unit(me.index, sim.tick, me.gen, SALT_TAP);
    let sniper = wc.zoom_max >= 6.0;
    match sim.ground_rules {
        crate::soldier::GroundRules::Bf2 if sniper => {
            if !want || sim.tick < st.snipe_until {
                return false;
            }
            st.snipe_until = sim.tick + ((2.0 + draw) * hz).ceil() as u64;
            true
        }
        crate::soldier::GroundRules::Bf2 => {
            if !want {
                st.tap_until = 0;
                st.tap_gate = true;
                false
            } else if !st.tap_gate {
                st.tap_gate = true;
                let secs = skill.tap_x * (0.2 + 1.8 * draw);
                st.tap_until = sim.tick + (secs * hz) as u64;
                true
            } else {
                if sim.tick > st.tap_until {
                    st.tap_gate = false;
                }
                false
            }
        }
        crate::soldier::GroundRules::Bf1 => {
            let mut want = want;
            if sniper {
                if sim.tick <= st.snipe_until {
                    want = false;
                } else if want {
                    st.snipe_until = sim.tick + ((2.0 + draw) * hz) as u64;
                }
            }
            let b = st.tap_byte;
            let press = want && (b == 0 || b == 1 || b <= -2);
            st.tap_byte = match (press, b) {
                (true, 0) => 2,
                (true, b) if b < 0 => 1,
                (true, b) => (b + 1).min(100),
                (false, 0) => -2,
                (false, b) if b < 0 => (b - 1).max(-100),
                (false, _) => -1,
            };
            // A byte that was never set goes straight to 2, which the
            // weapon's predicate (byte == 1) does not fire on.
            press && b != 0
        }
    }
}

/// D11: the next burst length with `wc` (card CLSE4,
/// `analysis/re-soldier-ai.md` 20.3). BF2 (`FUN_002bac98`): `max(2,
/// trunc(min + U[0, max − min)·t))`, t the skill's - 3 at the lowest level
/// and 3..5 at the highest for the class defaults 3 / 6. BF1
/// (`FUN_0023c9c8`): a uniform integer of min..=max, no skill term.
pub(crate) fn burst_len(
    rules: crate::soldier::GroundRules,
    wc: &crate::weapon::WeaponClass,
    me: UnitHandle,
    tick: u64,
    skill: &crate::skill::Skill,
) -> u8 {
    let [min, max] = wc.barrage.map(f32::from);
    let draw = unit_unit(me.index, tick, me.gen, SALT_BURST);
    match rules {
        crate::soldier::GroundRules::Bf2 => {
            ((min + draw * (max - min).fmax(0.0) * skill.burst_t) as u8).max(2)
        }
        // (At least one: a burst of none is the port's "between bursts".)
        crate::soldier::GroundRules::Bf1 => {
            ((min + (draw * (max - min + 1.0).fmax(1.0)).floor()).fmin(max.fmax(min)) as u8).max(1)
        }
    }
}

/// D11: ticks of the inter-burst pause with `wc`: BF2 `(1.5 − 0.8·t) ×
/// BarrageDelay` (`FUN_002bac98`, state 2), BF1 the delay flat.
pub(crate) fn pause_ticks(
    rules: crate::soldier::GroundRules,
    wc: &crate::weapon::WeaponClass,
    skill: &crate::skill::Skill,
) -> u64 {
    let factor = match rules {
        crate::soldier::GroundRules::Bf2 => skill.pause_mult,
        crate::soldier::GroundRules::Bf1 => 1.0,
    };
    (factor * wc.barrage_delay * crate::TICK_HZ as f32)
        .round()
        .fmax(0.0) as u64
}

/// One tick of the D9 aim tracker (RE §4.2; B2 `FUN_002a83e0`, B1
/// `FUN_00236700`): `ad` the aim direction, `av` its rate, `dir` the wanted
/// direction. More than 30° off, `ad` slews 30° toward `dir` and the rate is
/// zeroed; then, in the same call, the second-order step: the acceleration
/// that would reach `dir` next tick, `((dir − ad)/dt − av)/dt`, clamped to
/// `accel`, MINUS `av · damping` (the damping is outside the clamp), then
/// `av += a·dt`, `ad = unit(ad + av·dt)`. `ground`: a ground round, where a
/// point almost straight behind is slewed round the vertical ([`slew`]).
pub(in crate::ai) fn track_step(
    ad: Vec3,
    av: Vec3,
    dir: Vec3,
    accel: f32,
    damping: f32,
    dt: f32,
    ground: bool,
) -> (Vec3, Vec3) {
    let (mut ad, mut av) = (ad, av);
    if ad.dot(dir) < SLEW_COS {
        ad = slew(ad, dir, ground);
        av = Vec3::ZERO;
    }
    let mut a = ((dir - ad) / dt - av) / dt;
    let mag = a.length();
    if mag >= accel && mag > 0.0 {
        a *= accel / mag;
    }
    av += (a - av * damping) * dt;
    let next = ad + av * dt;
    let ad = if next.length() < 1e-6 {
        dir
    } else {
        next.normalize()
    };
    (ad, av)
}

/// cos 160°: a wanted direction within 20° of straight behind the tracked
/// one is slewed round the vertical ([`slew`]). OURS; replace: see `slew`.
const BEHIND_COS: f32 = -0.9397;

/// Rotate `from` 30° toward `to` about their common perpendicular (D9's slew,
/// RE §4.2 step 3). Falls back to `to` when the two are (anti)parallel, where
/// the axis is undefined. `ground`: a ground round (the vertical-axis turn
/// below is a ground rule; a space round's bots slew as they did).
fn slew(from: Vec3, to: Vec3, ground: bool) -> Vec3 {
    let axis = from.cross(to);
    let len = axis.length();
    if len < 1e-6 {
        return to;
    }
    let mut k = axis / len;
    // A point almost straight behind: the common perpendicular is set by
    // the few centimetres of height difference, and the 30° steps went over
    // the pole — a bot with a contact behind it stared at the floor for
    // five ticks (playtest C4's pose, by another road). OURS: the turn is
    // made round the vertical, the way a soldier turns; replace: the PS2's
    // own answer at the antiparallel case, if its slew (RE §4.2 step 3)
    // has one.
    if ground && from.dot(to) < BEHIND_COS && from.y.abs() < 0.9 && to.y.abs() < 0.9 {
        k = if axis.y < 0.0 { -Vec3::Y } else { Vec3::Y };
    }
    // Rodrigues at 30°, in `fmath`-free constants (no libm in core).
    (from * SLEW_COS + k.cross(from) * SLEW_SIN + k * k.dot(from) * (1.0 - SLEW_COS)).normalize()
}
