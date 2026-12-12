//! OURS (card GCTF, maintainer 2026-12-10): melee-only natives. A local
//! (team 2 and up) whose every weapon is a melee weapon (found by weapon
//! data, never by name: on the shipped maps that is tat3's Gamorrean guards)
//! can hurt a soldier only at contact. A rifleman keeps his distance from
//! one, shoots it on the way in, and does not walk into it. A main team's
//! melee-only units (the Hoth Hunt wampas) are fought as ever.

use crate::sim::Sim;
use crate::unit::Unit;

/// Every weapon `u` holds (the one in hand and every held slot) is a melee
/// weapon: a BF2 `melee` class or a swung blade, with no thrown blade and no
/// force power. A unit with any gun, grenade or power is not melee-only.
pub fn melee_only(sim: &Sim, u: &Unit) -> bool {
    std::iter::once(u.weapon_class)
        .chain(u.held.iter().map(|h| h.class))
        .all(|c| {
            sim.weapon_classes.get(c).is_some_and(|w| {
                (w.melee_class || w.saber.is_some()) && w.force.is_none() && w.saber_throw.is_none()
            })
        })
}

use crate::ai::AiState;
use crate::unit::UnitHandle;
use glam::Vec3;

/// OURS (card GCTF, melee natives): inside this XZ distance of a seen
/// melee-only enemy a rifleman steps back from it, shooting as he goes.
/// measure: tat3 melee-native kills a round and their range (MELEE_CENSUS).
pub const KEEP_OFF: f32 = 15.0;
/// OURS: inside this distance (and outside [`KEEP_OFF`]) he walks no closer:
/// he stands where he is and shoots it, whatever his walk was.
/// measure: as [`KEEP_OFF`].
pub const STAND_OFF: f32 = 30.0;
/// OURS: a seen melee-only enemy inside this distance is the target, ahead of
/// any other contact. measure: as [`KEEP_OFF`].
pub const FOCUS: f32 = 20.0;
/// OURS: the step back, m. measure: as [`KEEP_OFF`].
const STEP: f32 = 6.0;
/// The bearings tried for the step back, degrees off straight away.
const BEARINGS: [f32; 7] = [0.0, 40.0, -40.0, 80.0, -80.0, 120.0, -120.0];

/// The nearest hostile melee-only local (team 2 and up, as the CTF
/// `local_target` rule in `brain::ground`) `u` has eyes on (a contact its
/// own sight holds at this think), on foot: its handle, XZ distance and
/// place. A main team's melee-only units are not counted.
pub(in crate::ai) fn nearest_seen(
    sim: &Sim,
    u: &Unit,
    st: &AiState,
) -> Option<(UnitHandle, f32, Vec3)> {
    let pos = u.soldier.pos;
    st.contacts
        .iter()
        .flatten()
        .filter(|c| c.seen_now)
        .filter_map(|c| {
            let h = c.handle.unit()?;
            let o = sim
                .unit(h)
                .filter(|o| o.alive && o.mount.is_none() && o.team >= 2)?;
            if !sim.hostile(u.team, o.team) || !melee_only(sim, o) {
                return None;
            }
            let p = o.soldier.pos;
            Some((h, crate::nav::xz_dist(pos, p), p))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Does `u` keep his distance from melee-only units at all? A unit that
/// fights with a blade itself (a melee-only unit, a hero with his saber in
/// hand) does not.
pub(in crate::ai) fn keeps_off(sim: &Sim, u: &Unit) -> bool {
    sim.weapon_classes
        .get(u.weapon_class)
        .is_some_and(|w| w.saber.is_none() && !w.melee_class)
        && !melee_only(sim, u)
}

/// The seen melee-only enemy `u` makes his target: the nearest, inside
/// [`FOCUS`]. `None` on a map with none (no state is read or written then).
pub(in crate::ai) fn focus(sim: &Sim, u: &Unit, st: &AiState) -> Option<UnitHandle> {
    let (h, d, _) = nearest_seen(sim, u, st)?;
    (d < FOCUS && keeps_off(sim, u)).then_some(h)
}

/// Where `u` walks for a seen melee-only enemy, ahead of every other walk
/// but a grenade's (the flee slot: he keeps aiming and firing at his
/// target): inside [`KEEP_OFF`] a [`STEP`] straight away from it, else the
/// first walkable bearing up to 120 degrees off that; inside [`STAND_OFF`]
/// his own place (he walks no closer). `None` with none seen that near, or
/// nowhere to step.
pub(in crate::ai) fn keep_off(sim: &Sim, u: &Unit, st: &AiState) -> Option<Vec3> {
    let (_, d, p) = nearest_seen(sim, u, st)?;
    if d >= STAND_OFF || !keeps_off(sim, u) {
        return None;
    }
    let pos = u.soldier.pos;
    if d >= KEEP_OFF {
        return Some(pos);
    }
    let away = Vec3::new(pos.x - p.x, 0.0, pos.z - p.z);
    let away = if d > 1e-3 { away / d } else { Vec3::X };
    BEARINGS.into_iter().find_map(|deg| {
        let (s, c) = crate::fmath::sin_cos(deg.to_radians());
        let dir = Vec3::new(away.x * c - away.z * s, 0.0, away.x * s + away.z * c);
        let q = pos + dir * STEP;
        crate::ai::brain::behaviours::fight::react_ok(sim, u, q).then_some(q)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit whose only weapon is a melee class is melee-only; a rifleman
    /// is not, and he keeps off one he sees, stepping straight away from it
    /// inside [`KEEP_OFF`] and standing inside [`STAND_OFF`].
    #[test]
    fn rifleman_keeps_off_a_melee_only_unit_he_sees() {
        let mut sim = Sim::empty(1);
        let mut axe = sim.weapon_classes[0].clone();
        axe.melee_class = true;
        sim.weapon_classes.push(axe);
        let axe = sim.weapon_classes.len() - 1;
        let me = sim
            .spawn(&crate::unit::UnitSpec::trooper(0, Vec3::ZERO))
            .unwrap();
        let mut spec = crate::unit::UnitSpec::trooper(1, Vec3::new(0.0, 0.0, -10.0));
        spec.weapon_class = axe;
        let brute = sim.spawn(&spec).unwrap();
        // A local (team 2): placed on a main team, then moved, as no native
        // team is set up here.
        sim.units[brute.index as usize].team = 2;
        spec.pos = Vec3::new(0.0, 0.0, -8.0);
        let wampa = sim.spawn(&spec).unwrap();
        assert!(melee_only(&sim, sim.unit(brute).unwrap()));
        assert!(!melee_only(&sim, sim.unit(me).unwrap()));
        assert!(keeps_off(&sim, sim.unit(me).unwrap()));
        assert!(!keeps_off(&sim, sim.unit(brute).unwrap()));

        let mut st = AiState::default();
        let u = sim.unit(me).unwrap();
        assert_eq!(keep_off(&sim, u, &st), None, "not seen: no step");
        st.contacts[0] = Some(crate::perception::Contact {
            handle: brute.into(),
            first_seen: 0,
            last_seen: 0,
            last_pos: Vec3::new(0.0, 0.0, -10.0),
            seen_now: true,
            heard: false,
            told: false,
        });
        st.contacts[1] = Some(crate::perception::Contact {
            handle: wampa.into(),
            first_seen: 0,
            last_seen: 0,
            last_pos: Vec3::new(0.0, 0.0, -8.0),
            seen_now: true,
            heard: false,
            told: false,
        });
        let u = sim.unit(me).unwrap();
        // The nearer main-team melee-only unit (a Hunt wampa) is not counted.
        assert_eq!(focus(&sim, u, &st), Some(brute));
        let p = keep_off(&sim, u, &st).expect("a step back") - u.soldier.pos;
        assert!((p - Vec3::new(0.0, 0.0, STEP)).length() < 1e-3, "{p}");

        sim.units[brute.index as usize].soldier.pos = Vec3::new(0.0, 0.0, -18.0);
        let u = sim.unit(me).unwrap();
        assert_eq!(keep_off(&sim, u, &st), Some(u.soldier.pos), "stands");
        assert_eq!(focus(&sim, u, &st), Some(brute));
        sim.units[brute.index as usize].soldier.pos = Vec3::new(0.0, 0.0, -40.0);
        let u = sim.unit(me).unwrap();
        assert_eq!(keep_off(&sim, u, &st), None, "beyond the stand-off");
        assert_eq!(focus(&sim, u, &st), None);
    }

    /// Red-green through the brain: an AI gunner that sees a melee-only
    /// local 10 m off picks the flee step and walks away from it; the same
    /// unit on a main team (a Hunt wampa) gets no such step.
    #[test]
    fn a_gunner_bot_steps_away_from_a_melee_only_local_only() {
        use crate::ai::StepKind;
        use crate::unit::{Controller, UnitSpec};
        let run = |team: u8| {
            let mut sim = Sim::empty(7);
            sim.heightfield = Some(crate::heightfield::Heightfield {
                size: 2,
                unit: 4000.0,
                offset_x: 2000.0,
                offset_z: 2000.0,
                heights: vec![0.0; 4],
            });
            let mut axe = sim.weapon_classes[0].clone();
            axe.melee_class = true;
            sim.weapon_classes.push(axe);
            let axe = sim.weapon_classes.len() - 1;
            let mut spec = UnitSpec::trooper(1, Vec3::new(0.0, 0.0, -10.0));
            spec.weapon_class = axe;
            let brute = sim.spawn(&spec).unwrap();
            sim.units[brute.index as usize].team = team;
            sim.units[brute.index as usize].health.max = 1e9;
            sim.units[brute.index as usize].health.cur = 1e9;
            let me = sim
                .spawn(&UnitSpec {
                    controller: Controller::Ai,
                    ..UnitSpec::trooper(0, Vec3::ZERO)
                })
                .unwrap();
            let mut fled = false;
            for _ in 0..90 {
                sim.step(&[crate::sim::PadState::default()]);
                fled |= sim.unit(me).is_some_and(|u| u.ai.step == StepKind::Flee);
            }
            let z = sim.unit(me).map_or(0.0, |u| u.soldier.pos.z);
            (fled, z)
        };
        let (fled, z) = run(2);
        assert!(fled, "a local brute: the flee step");
        assert!(z > 1.0, "a local brute: he steps away, z {z}");
        let (fled, _) = run(1);
        assert!(!fled, "a main-team brute: no flee step");
    }
}
