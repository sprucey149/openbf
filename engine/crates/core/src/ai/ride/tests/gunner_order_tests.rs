//! Finding 20: a human gunner's D-pad (re-squad-orders.md 1, 2, 4.4) orders
//! his own vehicle's AI seats: ALL CLEAR, HOLD HER STEADY, HOP IN, BAIL OUT.
use super::order_scene::step;
use super::*;
use crate::sim::{buttons, Event};
use crate::squad::{CommandKind, Order, OrderSeat};

/// The skiff with an AI pilot driving to the far post and the human of
/// slot 0 at its gun.
fn gunner_scene(rules: GroundRules) -> (Sim, UnitHandle, UnitHandle, VehicleHandle) {
    let (mut s, pilot, v) = pickup_world(VehicleKind::Hover);
    s.ground_rules = rules;
    arm_gunner_seat(&mut s);
    let pos = s.vehicle(v).unwrap().pos;
    let me = s.spawn(&UnitSpec::player_in_slot(0, 0, pos)).unwrap();
    assert!(s.enter_vehicle(pilot, v, 0));
    assert!(s.enter_vehicle(me, v, 1));
    s.unit_mut(pilot).unwrap().ai.target_cp = Some(0);
    (s, pilot, me, v)
}

/// Step until `pilot` takes the order pressed on this tick: the commands
/// pushed by the press and the tick of the answer.
fn press(s: &mut Sim, bit: u32, pilot: UnitHandle) -> (Vec<(u8, u8)>, Option<bool>) {
    step(s, 0, bit);
    let commands = s
        .events
        .iter()
        .filter_map(|e| match *e {
            Event::Command {
                slot: 0,
                kind,
                units,
            } => Some((kind, units)),
            _ => None,
        })
        .collect();
    for _ in 0..crate::ai::THINK_PERIOD + 1 {
        let took = s.events.iter().find_map(|e| match *e {
            Event::OrderTaken { unit, did, .. } if unit == pilot => Some(did),
            _ => None,
        });
        if took.is_some() {
            return (commands, took);
        }
        step(s, 0, 0);
    }
    (commands, None)
}

#[test]
fn a_gunner_holds_and_releases_his_ai_driver_and_bails_him_out() {
    for rules in [GroundRules::Bf1, GroundRules::Bf2] {
        let (mut s, pilot, me, v) = gunner_scene(rules);
        assert_eq!(s.order_seat(0), Some((v, OrderSeat::Gunner)));
        // The pickup window ends at once (every seat full): he drives.
        for _ in 0..60 {
            step(&mut s, 0, 0);
        }
        assert!(locomotion(&s, pilot) > 0.0, "{rules:?}: the pilot drives");

        // HOLD HER STEADY: type 2 to the vehicle's AI seats; he stops.
        let (commands, took) = press(&mut s, buttons::SQUAD_HOLD, pilot);
        assert_eq!(commands, [(Order::Steady as u8, 1)], "{rules:?}");
        assert_eq!(took, Some(true));
        let c = s.unit(pilot).unwrap().command.expect("held");
        assert!(matches!(c.kind, CommandKind::Hold(_)) && c.issuer == 0);
        for _ in 0..120 {
            step(&mut s, 0, 0);
            assert_eq!(locomotion(&s, pilot), 0.0, "{rules:?}: held");
        }
        // It coasts to a stop and stays there.
        let at = s.vehicle(v).unwrap().pos;
        for _ in 0..60 {
            step(&mut s, 0, 0);
        }
        let moved = s.vehicle(v).unwrap().pos.distance(at);
        assert!(moved < 0.5, "{rules:?}: stopped, moved {moved}");
        assert!(
            s.unit(pilot).unwrap().mount.is_some(),
            "{rules:?}: still driving it"
        );
        assert!(s.unit(me).unwrap().mount.is_some());

        // ALL CLEAR: type 0, the release; he drives on.
        let (commands, took) = press(&mut s, buttons::SQUAD_MOVE_OUT, pilot);
        assert_eq!(commands, [(Order::AllClear as u8, 1)], "{rules:?}");
        assert_eq!(took, Some(true));
        assert_eq!(s.unit(pilot).unwrap().command, None);
        let mut drove = false;
        for _ in 0..60 {
            step(&mut s, 0, 0);
            drove |= locomotion(&s, pilot) > 0.0;
        }
        assert!(drove, "{rules:?}: released");

        // BAIL OUT: type 5, the AI seats leave.
        let (commands, took) = press(&mut s, buttons::SQUAD_AT_EASE, pilot);
        assert_eq!(commands, [(Order::GetOut as u8, 1)], "{rules:?}");
        assert_eq!(took, Some(true));
        assert!(s.unit(pilot).unwrap().mount.is_none(), "{rules:?}: bailed");
        assert!(s.unit(me).unwrap().mount.is_some());
    }
}

/// HOP IN: type 4 from the gun, to friendly AI on foot within 30 m.
#[test]
fn a_gunner_calls_hop_in_to_a_bot_on_foot() {
    let (mut s, pilot, me, v) = gunner_scene(GroundRules::Bf1);
    s.exit_vehicle(pilot);
    let pos = s.vehicle(v).unwrap().pos;
    s.unit_mut(pilot).unwrap().soldier.pos = Vec3::new(pos.x + 4.0, 0.0, pos.z);
    let (commands, took) = press(&mut s, buttons::SQUAD_FOLLOW, pilot);
    assert_eq!(commands, [(Order::PileIn as u8, 1)]);
    assert_eq!(took, Some(true));
    assert!(s.unit(me).unwrap().mount.is_some());
}
