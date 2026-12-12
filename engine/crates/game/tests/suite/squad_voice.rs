//! Squad-order voice (VO audit 2026-12-09, findings 7 and 20), resolved
//! against the real baked banks and class files. Data-gated: skips when the
//! maps are not baked.
//!
//! BF1: the issuer's line is his class's `SC*Sound`, the answer the taker's
//! `AISCResponseYesSirSound`. BF2: the issuer asks his class's `SC_<order>`
//! `VOSound` event, the taker the matching `*Response` 0.5-1.2 s later.

use super::class_dbs::class_dbs;
use core::sim::{buttons, PadState, Sim};
use core::squad::{Order, OrderSeat};
use core::unit::{Controller, UnitSpec};
use game::announce::{answer_lock_secs, battle_lines, Commander};
use game::vo::{best, class_lines, order_event};
use game::walk::{TeamTemplate, WalkSim};
use glam::Vec3;

fn lib(map: &str) -> Option<game::sounds::SoundLib> {
    let d = game::assets::baked_root().join(map);
    d.join("sounds/sounds.ron")
        .exists()
        .then(|| game::sounds::SoundLib::load(&d))
        .flatten()
}

fn db(game: &str, map: &str) -> Option<game::classdb::ClassDb> {
    class_dbs(game)
        .into_iter()
        .find(|(m, _)| m == map)
        .map(|(_, db)| db)
}

/// `name` is a property of the bank with a first take on disk.
fn resolves(sl: &game::sounds::SoundLib, name: &str) {
    assert!(sl.has(name), "{name}: not in the bank");
    assert!(sl.take_path(name, 0).is_some(), "{name}: no take");
}

/// Finding 20: each class's own keys, the smuggler's Wookiee set, the
/// droideka's non-`ai_` answer, the gar's, the marksman's silence; every
/// named line is in the battle's bank.
#[test]
fn bf1_order_lines_are_the_classes_own_and_resolve() {
    for (map, rows) in [
        (
            "bf1_kas2",
            &[
                (
                    "all_inf_soldier",
                    Some("ai_all_inf_com_chatter_tac_yes"),
                    "all",
                ),
                (
                    "all_inf_smuggler",
                    Some("wok_inf_com_chatter_tac_yes"),
                    "wok",
                ),
                ("all_inf_marksman", None, ""),
                (
                    "wok_inf_warrior",
                    Some("wok_inf_com_chatter_tac_yes"),
                    "wok",
                ),
                (
                    "imp_inf_storm_trooper",
                    Some("ai_imp_inf_com_chatter_tac_yes"),
                    "imp",
                ),
            ][..],
        ),
        (
            "bf1_geo1",
            &[
                (
                    "rep_inf_clone_trooper",
                    Some("ai_rep_inf_com_chatter_tac_yes"),
                    "rep",
                ),
                (
                    "cis_inf_droideka",
                    Some("cis_inf_com_chatter_tac_yes"),
                    "cis",
                ),
            ][..],
        ),
    ] {
        let (Some(db), Some(sl)) = (db("bf1", map), lib(map)) else {
            eprintln!("SKIP: {map} not baked");
            return;
        };
        for &(class, yes, side) in rows {
            let c = game::roster::cries(&db, class);
            assert_eq!(c.yes.as_deref(), yes, "{class}");
            let tac = |l: &str| format!("{side}_inf_com_chatter_tac_{l}");
            let q = &c.squad;
            let lines = [
                (Order::Follow, None, "follow"),
                (Order::Hold, None, "hold"),
                (Order::MoveOut, None, "moveout"),
                (Order::AtEase, None, "moveout"),
                (Order::PileIn, Some(OrderSeat::Driver), "needgunner"),
                (Order::GetOut, Some(OrderSeat::Driver), "moveout"),
                (Order::AllClear, Some(OrderSeat::Gunner), "allclear"),
                (Order::Steady, Some(OrderSeat::Gunner), "stop"),
                (Order::PileIn, Some(OrderSeat::Gunner), "needgunner"),
                (Order::GetOut, Some(OrderSeat::Gunner), "moveout"),
            ];
            for (order, seat, l) in lines {
                let got = q.line(order as u8, seat);
                if yes.is_none() {
                    assert_eq!(got, None, "{class} {order:?}: says nothing");
                    continue;
                }
                assert_eq!(got, Some(tac(l).as_str()), "{class} {order:?} {seat:?}");
                resolves(&sl, got.unwrap());
            }
            if let Some(y) = yes {
                resolves(&sl, y);
            }
        }
    }
    // The answers' take locks, as the kas2 bank bakes them: ai_all / ai_imp
    // / ai_gar 2.0 s, ai_rep / ai_cis and the droideka's 1.0 s, the
    // single-take Wookiee line none.
    for (name, secs) in [
        ("ai_all_inf_com_chatter_tac_yes", 2.0),
        ("ai_imp_inf_com_chatter_tac_yes", 2.0),
        ("ai_gar_inf_com_chatter_tac_yes", 2.0),
        ("ai_rep_inf_com_chatter_tac_yes", 1.0),
        ("ai_cis_inf_com_chatter_tac_yes", 1.0),
        ("cis_inf_com_chatter_tac_yes", 1.0),
        ("wok_inf_com_chatter_tac_yes", 0.0),
    ] {
        assert_eq!(answer_lock_secs(name), secs, "{name}");
    }
}

/// Finding 7: each order's SC_ event resolves to the trooper's
/// `<side>_command_*` and the answer to `<side>_response_*`; a hero says
/// `<side>_off_response_hero_command`; all in the BF2 map's bank.
#[test]
fn bf2_order_events_resolve_for_troopers_and_heroes() {
    let (Some(db), Some(sl)) = (db("bf2", "bf2_kas2"), lib("bf2_kas2")) else {
        eprintln!("SKIP: bf2_kas2 not baked");
        return;
    };
    let trooper = class_lines(&db, "rep_inf_ep3_officer");
    let hero = class_lines(&db, "rep_hero_anakin");
    for (order, word) in [
        (Order::Follow, "follow"),
        (Order::Hold, "stopVehicle"),
        (Order::AtEase, "stopFollow"),
        (Order::MoveOut, "stopFollow"),
        (Order::PileIn, "getIn"),
        (Order::GetOut, "getOut"),
        (Order::AllClear, "stopFollow"),
        (Order::Steady, "stopVehicle"),
    ] {
        let ev = order_event(order as u8).expect("an event");
        let say = best(&trooper, ev, 0).map(|e| e.sound.clone());
        let answer = best(&trooper, ev + 1, 0).map(|e| e.sound.clone());
        assert_eq!(say, Some(format!("rep_command_{word}")), "{order:?}");
        assert_eq!(answer, Some(format!("rep_response_{word}")), "{order:?}");
        let h = best(&hero, ev, 0).map(|e| e.sound.clone());
        assert_eq!(h.as_deref(), Some("rep_off_response_hero_command"));
        for n in [say, answer, h].into_iter().flatten() {
            resolves(&sl, &n);
        }
    }
}

/// A WalkSim with the player at the origin and `bots` AI teammates 5 m
/// round him, team 0 the Republic with `class`'s real BF2 lines, and a
/// commander with BF2 voice (`voice`).
fn bf2_scene(db: &game::classdb::ClassDb, bots: usize, voice: bool) -> WalkSim {
    let mut sim = Sim::empty(11);
    sim.heightfield = None;
    let hf = core::heightfield::Heightfield {
        size: 2,
        unit: 4000.0,
        offset_x: 2000.0,
        offset_z: 2000.0,
        heights: vec![0.0; 4],
    };
    let mut teams = [0, 1].map(|_| TeamTemplate::default_trooper());
    teams[0].faction = "rep".into();
    teams[1].faction = "cis".into();
    for c in &mut teams[0].classes {
        c.cries = game::roster::cries(db, "rep_inf_ep3_officer");
    }
    let mut walk = WalkSim::with_teams(sim, Some(hf), Vec3::ZERO, teams, None);
    for k in 0..bots {
        let a = k as f32 / bots as f32 * std::f32::consts::TAU;
        walk.sim
            .spawn(&UnitSpec {
                controller: Controller::Ai,
                ..UnitSpec::trooper(0, Vec3::new(5.0 * a.cos(), 0.0, 5.0 * a.sin()))
            })
            .expect("bot");
    }
    if voice {
        let lines = battle_lines(
            &Default::default(),
            ["rep", "cis"],
            ["rep", "cis"],
            [200, 200],
        );
        let mut c = Commander::new(lines, ["rep", "cis"], 0, Vec::new(), Vec::new());
        c.vo = Some(game::vo::Vo::new(1));
        c.bf2_map = true;
        walk.voice = Some(c);
    }
    walk
}

/// Finding 7, end to end on the walk: FOLLOW ME asks the issuer's own
/// `rep_command_follow` (2-D) on the press tick; each taker asks
/// `rep_response_follow` at itself 0.5-1.2 s after taking it. The voice
/// moves no sim state: the sim hash is the same with and without it.
#[test]
fn bf2_follow_says_the_command_and_the_takers_answer_later() {
    let Some(db) = db("bf2", "bf2_kas2") else {
        eprintln!("SKIP: bf2_kas2 not baked");
        return;
    };
    let mut quiet = bf2_scene(&db, 3, false);
    let mut w = bf2_scene(&db, 3, true);
    let mut asks: Vec<(u64, String, u32, bool)> = Vec::new();
    let mut taken: Vec<(u64, u32)> = Vec::new();
    let mut press = None;
    for t in 0..90u64 {
        let bit = if t == 5 { buttons::SQUAD_FOLLOW } else { 0 };
        let pad = PadState {
            buttons: bit,
            ..PadState::default()
        };
        w.step_tick(&[pad]);
        quiet.step_tick(&[pad]);
        assert_eq!(
            w.sim.hash(),
            quiet.sim.hash(),
            "tick {t}: the voice moved the sim"
        );
        let tick = w.sim.tick;
        for e in &w.sim.events {
            match e {
                core::sim::Event::Command { .. } => press = Some(tick),
                core::sim::Event::OrderTaken { unit, .. } => taken.push((tick, unit.index)),
                _ => {}
            }
        }
        for a in &w.voice.as_ref().unwrap().calls_asked {
            if let Some(n) = &a.name {
                asks.push((tick, n.clone(), a.unit, a.own));
            }
        }
    }
    let press = press.expect("the press");
    let me = w.player.index;
    assert_eq!(
        asks.iter()
            .filter(|a| a.1 == "rep_command_follow")
            .cloned()
            .collect::<Vec<_>>(),
        [(press, "rep_command_follow".to_owned(), me, true)]
    );
    assert_eq!(taken.len(), 3, "every teammate in reach takes it");
    let answers: Vec<_> = asks
        .iter()
        .filter(|a| a.1 == "rep_response_follow")
        .collect();
    assert_eq!(answers.len(), 3, "{asks:?}");
    let hz = core::TICK_HZ as f32;
    for (tick, _, unit, own) in answers {
        assert!(!own, "the answer is said where the unit stands");
        let (took, _) = taken.iter().find(|(_, u)| u == unit).expect("taker");
        let after = (*tick - *took) as f32 / hz;
        assert!((0.45..=1.25).contains(&after), "unit {unit}: {after} s");
    }
}
