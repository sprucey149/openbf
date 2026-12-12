//! OURS (card BNDY2, space): a bot's BF2 craft counting down outside the map
//! boundary turns back in. The PS2's AI never steers by the boundary
//! (`re-boundary.md` A2: one flyer placement test reads it, nothing turns a
//! craft), but the bots-only space sweep (2026-12-11) found bots dying of the
//! countdown on the disc's own routes: bf2_spa9's `Path 27` and second `Path 37`
//! run up to 2.5 km past the shapes, and about 141 craft a round died there
//! (8 seeds). Space rounds only, so no ground round moves.
//! replace: the original's AI on bf2_spa9's outside routes (does a craft that
//! flies `Path 27` live through it on the PS2, and why), from a PCSX2 trial.

use super::{hull_clear, FlyerAi, Sim, Vec3, Vehicle, CONNECT_BEHIND};
use crate::unit::UnitHandle;
use crate::vehicle::VehicleHandle;

/// OURS, PROVISIONAL: the way-back leg's reach, m. A turn plus a short leg,
/// well inside the 6.5 s at space speeds. replace: as above.
pub const RETURN_REACH: f32 = 400.0;

/// While pilot `me` counts down outside in a space round: keep a course that
/// ends inside, or plan one toward the nearest shape's centre. A curve's leg
/// runs from its second point to its third (Catmull-Rom, `flyer::curve_at`).
/// True when the planner is to stop here.
pub(super) fn turn_back(
    sim: &Sim,
    me: UnitHandle,
    v: &Vehicle,
    handle: VehicleHandle,
    ai: &mut FlyerAi,
) -> bool {
    if !sim.space_round() || sim.unit(me).is_none_or(|u| u.leaving.is_none()) {
        return false;
    }
    let b = &sim.boundary;
    if ai
        .curve
        .is_some_and(|c| ai.t < 1.0 && !b.outside(c[2].x, c[2].z))
    {
        return true;
    }
    let Some([cx, cz]) = b.nearest_centre(v.pos.x, v.pos.z) else {
        return false;
    };
    let Some(dir) = Vec3::new(cx - v.pos.x, 0.0, cz - v.pos.z).try_normalize() else {
        return false;
    };
    let mut end = v.pos + dir * RETURN_REACH;
    if b.outside(end.x, end.z) {
        end = Vec3::new(cx, v.pos.y, cz);
    }
    let forward = v.rot * Vec3::Z;
    let curve = [
        v.pos - forward * CONNECT_BEHIND,
        v.pos,
        end,
        end + dir * (RETURN_REACH * 0.5),
    ];
    if !hull_clear(sim, v, &curve, handle) {
        return false;
    }
    ai.curve = Some(curve);
    ai.cursor = None;
    ai.goal = None;
    ai.t = 0.0;
    ai.pursuit = false;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boundary::Boundary;
    use crate::unit::{Controller, UnitSpec};
    use crate::vehicle::flyer::{FlightPhase, FlyerParams};
    use crate::vehicle::{SeatKind, VehicleKind, VehicleSpec};
    use crate::weapon::HealthType;

    /// A bot's BF2 craft at `(x, -256, 0)` flying away (+x) from a 100 m square
    /// round the origin: (sim, pilot, craft).
    fn outward(x: f32, space: bool) -> (Sim, UnitHandle, VehicleHandle) {
        let mut s = Sim::empty(3);
        if space {
            s.space_assault = Some(crate::sim::SpaceAssault::new(180));
        }
        s.boundary = Boundary::default();
        s.boundary
            .add_shape(&[[-50.0, -50.0], [-50.0, 50.0], [50.0, 50.0], [50.0, -50.0]]);
        s.flyer_params = vec![Some(FlyerParams {
            bf2: true,
            ..FlyerParams::default()
        })];
        let pos = Vec3::new(x, -256.0, 0.0);
        let v = s.spawn_vehicle(&VehicleSpec {
            kind: VehicleKind::Flyer,
            class: 0,
            home_team: Some(0),
            neutral_when_empty: true,
            spawn_pad: None,
            pos,
            yaw: core::f32::consts::FRAC_PI_2,
            max_health: 1000.0,
            health_type: HealthType::Vehicle,
            seats: vec![SeatKind::Pilot],
        });
        s.vehicle_mut(v).unwrap().flyer.phase = FlightPhase::Flying;
        let me = s
            .spawn(&UnitSpec {
                controller: Controller::Ai,
                ..UnitSpec::trooper(0, pos)
            })
            .unwrap();
        assert!(s.seat_unit(me, v, 0));
        (s, me, v)
    }

    /// Counting down in space, the bot drops its outward course for one that
    /// ends inside, then keeps it; not counting down, or on the ground, it
    /// plans as before.
    #[test]
    fn a_space_bot_counting_down_turns_back_in() {
        let (mut s, me, h) = outward(80.0, true);
        let away = [Vec3::X * 60.0, Vec3::X * 80.0, Vec3::X * 300.0, Vec3::ZERO];
        let mut ai = FlyerAi {
            curve: Some(away),
            ..FlyerAi::default()
        };
        let v = s.vehicle(h).unwrap().clone();
        assert!(!turn_back(&s, me, &v, h, &mut ai), "not counting down");
        assert_eq!(ai.curve, Some(away));
        s.unit_mut(me).unwrap().leaving = Some(5.0);
        assert!(turn_back(&s, me, &v, h, &mut ai));
        let c = ai.curve.unwrap();
        assert!(!s.boundary.outside(c[2].x, c[2].z), "{c:?}");
        assert_eq!(c[1], v.pos);
        assert_eq!(ai.t, 0.0);
        ai.t = 0.5;
        assert!(turn_back(&s, me, &v, h, &mut ai), "keeps its way back");
        assert_eq!(ai.curve, Some(c));
        assert_eq!(ai.t, 0.5);

        let (mut g, me, h) = outward(80.0, false);
        g.unit_mut(me).unwrap().leaving = Some(5.0);
        let v = g.vehicle(h).unwrap().clone();
        let mut ai = FlyerAi {
            curve: Some(away),
            ..FlyerAi::default()
        };
        assert!(
            !turn_back(&g, me, &v, h, &mut ai),
            "ground rounds untouched"
        );
        assert_eq!(ai.curve, Some(away));
    }

    /// Far out, the leg ends at the shape's centre, not 400 m short of the edge.
    #[test]
    fn a_craft_far_out_heads_for_the_centre() {
        let (mut s, me, h) = outward(3000.0, true);
        s.unit_mut(me).unwrap().leaving = Some(5.0);
        let v = s.vehicle(h).unwrap().clone();
        let mut ai = FlyerAi::default();
        assert!(turn_back(&s, me, &v, h, &mut ai));
        let end = ai.curve.unwrap()[2];
        assert_eq!((end.x, end.z), (0.0, 0.0));
    }
}
