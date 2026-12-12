//! The unit-voice events the 2026-12-09 voice audit found never asked
//! (findings 8, 14 and 24), against the real baked class dbs and the
//! Kashyyyk bank: a clone names a driven AAT by its vehicle class's
//! `VOUnitType` (86); a team-mate says the player's headshot kill; an AI
//! engineer says RepairStart and RepairEnd on a vehicle, a supplier
//! GivePowerup; a team-mate tells a player firing at an AAT beside its weak
//! spot to hit it (NotShootingCriticalHit); and a soldier a damage region
//! hurts chokes with his class's `DamageRegionSound`. Every name resolves to
//! a take in the bank. Data-gated: skips without the bakes, and fails
//! instead when OPENBF_REQUIRE_VO_BAKES is set.

use core::ai::fix::{FixClaim, FixTarget};
use core::ai::supply::DropPlan;
use core::collision::{HullPart, Layers, Shape};
use core::sim::{AimTarget, Event, PadState, Sim};
use core::unit::{Controller, UnitHandle};
use core::vehicle::{SeatKind, VehicleHandle, VehicleKind, VehicleSpec};
use core::weapon::HealthType;
use game::{
    announce::Commander,
    classdb::ClassDb,
    roster::{ClassRoster, FactionRoster},
    sounds::SoundLib,
    vehicle_class::VehicleSoundClass,
    walk::{ClassVisual, TeamTemplate, WalkSim},
};
use glam::{Mat4, Vec3};

fn bf2() -> Option<(std::path::PathBuf, ClassDb, SoundLib)> {
    let root = game::assets::baked_root();
    if !root.join("bf2_kas2/sounds/sounds.ron").is_file()
        || !root.join("classes/bf2_rep.ron").is_file()
    {
        // Set OPENBF_REQUIRE_VO_BAKES to fail here instead: a skip proves
        // nothing.
        assert!(
            std::env::var_os("OPENBF_REQUIRE_VO_BAKES").is_none(),
            "missing the BF2 Kashyyyk bake"
        );
        eprintln!("SKIP: the BF2 Kashyyyk bake is required");
        return None;
    }
    let db = game::roster::load_classdb(&root.join("classes"), "bf2", &["rep", "cis"]).unwrap();
    let lib = SoundLib::load(&root.join("bf2_kas2")).expect("kas2 bank");
    Some((root, db, lib))
}

fn has_take(lib: &SoundLib, name: &str) -> bool {
    lib.take_path(name, 0).is_some_and(|p| p.exists())
}

fn template(db: &ClassDb, sim: &mut Sim, class: &str) -> (TeamTemplate, core::unit::UnitClass) {
    let roster = FactionRoster {
        faction: class.split('_').next().unwrap().into(),
        classes: vec![ClassRoster::build(db, class, 0, Some(1)).unwrap()],
    };
    let registered = roster.classes[0].register(sim, &mut Vec::new());
    let t = TeamTemplate::from_roster(
        &roster,
        &registered,
        vec![ClassVisual::from_roster(&roster.classes[0])],
    );
    (t, registered)
}

/// Clones (team 0, the player one at the origin facing -Z) against droids
/// (team 1); the vehicle classes the AAT alone.
fn battle(db: &ClassDb) -> WalkSim {
    let mut sim = Sim::empty(52);
    sim.ground_rules = core::soldier::GroundRules::Bf2;
    let (a, ra) = template(db, &mut sim, "rep_inf_ep3_rifleman");
    let (b, rb) = template(db, &mut sim, "cis_inf_rocketeer");
    sim.classes = [vec![ra], vec![rb]];
    let floor = core::heightfield::Heightfield {
        size: 2,
        unit: 4000.0,
        offset_x: 2000.0,
        offset_z: 2000.0,
        heights: vec![0.0; 4],
    };
    let mut walk = WalkSim::with_teams(sim, Some(floor), Vec3::ZERO, [a, b], None);
    let p = walk.player.index as usize;
    walk.sim.units[p].soldier.pos = Vec3::ZERO;
    walk.sim.units[p].soldier.yaw = 0.0;
    walk.vehicle_sounds = vec![VehicleSoundClass::from_db(db, "cis_hover_aat")];
    walk
}

fn army(walk: &mut WalkSim, team: u8, pos: Vec3) -> UnitHandle {
    let class = walk.sim.classes[usize::from(team)][0].clone();
    let spec = class.spec(team, pos, 0.0, Controller::Ai, 0, 2);
    walk.sim.spawn(&spec).expect("spawn")
}

/// An AAT (the sim's vehicle class 0) at `pos`: a 4 x 2 x 6 m hull and a
/// weak plate on its +Z face `x` m to the side.
fn aat(walk: &mut WalkSim, pos: Vec3, x: f32) -> VehicleHandle {
    let vh = walk.sim.spawn_vehicle(&VehicleSpec {
        kind: VehicleKind::Hover,
        class: 0,
        home_team: Some(1),
        neutral_when_empty: false,
        spawn_pad: None,
        pos,
        yaw: 0.0,
        max_health: 2000.0,
        health_type: HealthType::Vehicle,
        seats: vec![SeatKind::Pilot],
    });
    let parts = vec![
        HullPart::new(
            Mat4::from_translation(Vec3::Y),
            Shape::Box {
                half: Vec3::new(2.0, 1.0, 3.0),
            },
            Layers::ALL,
        ),
        HullPart::new(
            Mat4::from_translation(Vec3::new(x, 1.5, 3.05)),
            Shape::Box {
                half: Vec3::new(0.35, 0.25, 0.1),
            },
            Layers::ALL,
        )
        .with_hit_mult(4.0),
    ];
    walk.sim.hull_parts = vec![Some(parts.into())];
    walk.sim.sync_hulls();
    vh
}

fn commander() -> Commander {
    let mut c = Commander::new(
        core::announcer::BattleLines::default(),
        ["rep", "cis"],
        0,
        Vec::new(),
        Vec::new(),
    );
    c.vo = Some(game::vo::Vo::new(11));
    c.bf2_map = true;
    c
}

/// One `calls` pass over `sim` (`walk`'s rosters and vehicles): the unit
/// voice's (speaker, name) asks.
fn said(c: &mut Commander, walk: &WalkSim, sim: &Sim) -> Vec<(u32, String)> {
    c.calls(
        sim,
        walk.rosters(),
        &[(walk.local_slot, walk.player)],
        &walk.vehicle_sounds,
    );
    std::mem::take(&mut c.calls_asked)
        .into_iter()
        .filter(|a| matches!(a.call, core::sim::Call::Vo(_)))
        .filter_map(|a| Some((a.unit, a.name?)))
        .collect()
}

#[test]
fn a_clone_acquiring_a_driven_aat_asks_vounitnum86() {
    let Some((_, db, lib)) = bf2() else { return };
    assert_eq!(
        VehicleSoundClass::from_db(&db, "cis_hover_aat").vo_unit_type,
        86
    );
    let mut walk = battle(&db);
    let clone = army(&mut walk, 0, Vec3::new(5.0, 0.0, 0.0));
    let droid = army(&mut walk, 1, Vec3::new(0.0, 0.0, -30.0));
    let vh = aat(&mut walk, Vec3::new(0.0, 0.0, -30.0), 0.0);
    assert!(walk.sim.seat_unit(droid, vh, 0));
    walk.sim.units[clone.index as usize].ai.target = Some(droid.into());
    let ask = |c: &mut Commander, walk: &WalkSim| {
        let mut sim = walk.sim.clone();
        let mut out = Vec::new();
        for _ in 0..40 {
            sim.events = vec![Event::Call {
                unit: clone,
                call: core::sim::Call::Acquired,
            }];
            out.extend(said(c, walk, &sim).into_iter().map(|(_, n)| n));
        }
        out
    };
    let names = ask(&mut commander(), &walk);
    assert!(!names.is_empty());
    for n in &names {
        assert!(
            n.starts_with("rep") && n.contains("_AcquiredTarget_VOUnitNum86"),
            "{n}"
        );
        assert!(has_take(&lib, n), "{n}");
    }
    println!("vo_events aat {:?}", names[0]);
    // Without the vehicle class's type (the old 0), no AAT line.
    walk.vehicle_sounds = vec![VehicleSoundClass::default()];
    let names = ask(&mut commander(), &walk);
    assert!(
        names.iter().all(|n| !n.contains("VOUnitNum86")),
        "{names:?}"
    );
}

#[test]
fn a_team_mate_says_the_players_headshot_kill() {
    let Some((_, db, lib)) = bf2() else { return };
    let mut walk = battle(&db);
    let mate = army(&mut walk, 0, Vec3::new(5.0, 0.0, 0.0));
    let droid = army(&mut walk, 1, Vec3::new(0.0, 0.0, -20.0));
    let mut sim = walk.sim.clone();
    let shooter = walk.player;
    let mut c = commander();
    // A kill with no head hit says nothing.
    sim.events = vec![Event::Kill {
        shooter,
        victim: droid,
    }];
    sim.units[droid.index as usize].alive = false;
    let none = said(&mut c, &walk, &sim);
    assert!(
        none.iter().all(|(_, n)| !n.contains("Headshot")),
        "{none:?}"
    );
    sim.events = vec![
        Event::CriticalHit {
            shooter,
            victim: core::projectile::Target::Unit(droid),
            weapon_class: 0,
        },
        Event::Kill {
            shooter,
            victim: droid,
        },
    ];
    let got = said(&mut c, &walk, &sim);
    assert_eq!(got.len(), 1, "{got:?}");
    let (speaker, name) = &got[0];
    assert_eq!(*speaker, mate.index);
    assert_eq!(name, "rep1_inf_chatter_HeadshotKill");
    assert!(has_take(&lib, name), "{name}");
    println!("vo_events headshot {name}");
}

/// LAN: a human played on another machine. His own team's local player is
/// the subject, so a team-mate says it; an enemy's headshot of the local
/// side says nothing here (the victim's side never names its own dead).
#[test]
fn a_remote_players_headshot_kill_is_said_only_by_his_own_side() {
    let Some((_, db, lib)) = bf2() else { return };
    let mut walk = battle(&db);
    let mate = army(&mut walk, 0, Vec3::new(5.0, 0.0, 0.0));
    let remote_clone = army(&mut walk, 0, Vec3::new(60.0, 0.0, 60.0));
    let remote_droid = army(&mut walk, 1, Vec3::new(-60.0, 0.0, -60.0));
    let droid = army(&mut walk, 1, Vec3::new(0.0, 0.0, -20.0));
    for h in [remote_clone, remote_droid] {
        walk.sim.units[h.index as usize].is_player = true;
    }
    let head_kill = |shooter: UnitHandle, victim: UnitHandle| {
        let mut sim = walk.sim.clone();
        sim.events = vec![
            Event::CriticalHit {
                shooter,
                victim: core::projectile::Target::Unit(victim),
                weapon_class: 0,
            },
            Event::Kill { shooter, victim },
        ];
        sim.units[victim.index as usize].alive = false;
        sim
    };
    // A remote droid heads the local side's clone: no HeadshotKill here.
    let mut c = commander();
    let got = said(&mut c, &walk, &head_kill(remote_droid, mate));
    assert!(got.iter().all(|(_, n)| !n.contains("Headshot")), "{got:?}");
    // A remote clone heads a droid: the local clone side says it.
    let mut c = commander();
    let got: Vec<_> = said(&mut c, &walk, &head_kill(remote_clone, droid))
        .into_iter()
        .filter(|(_, n)| n.contains("Headshot"))
        .collect();
    assert_eq!(got.len(), 1, "{got:?}");
    let (speaker, name) = &got[0];
    assert_eq!(*speaker, mate.index);
    assert_eq!(name, "rep1_inf_chatter_HeadshotKill");
    assert!(has_take(&lib, name), "{name}");
    println!("vo_events remote headshot {name}");
}

#[test]
fn an_engineer_says_repair_start_and_end_and_a_supplier_give_powerup() {
    let Some((_, db, lib)) = bf2() else { return };
    let mut walk = battle(&db);
    let eng = army(&mut walk, 0, Vec3::new(5.0, 0.0, 0.0));
    let vh = aat(&mut walk, Vec3::new(8.0, 0.0, -8.0), 0.0);
    walk.sim.vehicles[vh.index as usize].health.cur = 500.0;
    let mut c = commander();
    let mut sim = walk.sim.clone();
    sim.events.clear();
    assert!(said(&mut c, &walk, &sim).is_empty());
    let hash = sim.hash();
    // The claim made: RepairStart, the vehicle a hover.
    sim.units[eng.index as usize].ai.fix.cur = Some(FixClaim {
        target: FixTarget::Vehicle(vh),
        since: sim.tick,
        best: 500.0,
        progress_at: sim.tick,
    });
    let start = said(&mut c, &walk, &sim);
    assert_eq!(
        start,
        [(
            eng.index,
            "rep1_inf_chatter_RepairStart_IsHover".to_string()
        )]
    );
    // Held: nothing more.
    assert!(said(&mut c, &walk, &sim).is_empty());
    // Whole, the claim ends: RepairEnd.
    let max = sim.vehicles[vh.index as usize].health.max;
    sim.vehicles[vh.index as usize].health.cur = max;
    sim.units[eng.index as usize].ai.fix.cur = None;
    let end = said(&mut c, &walk, &sim);
    assert_eq!(
        end,
        [(eng.index, "rep1_inf_chatter_RepairEnd_IsHover".to_string())]
    );
    // A claim given up on a vehicle still broken says nothing.
    sim.units[eng.index as usize].ai.fix.cur = Some(FixClaim {
        target: FixTarget::Vehicle(vh),
        since: sim.tick,
        best: 500.0,
        progress_at: sim.tick,
    });
    let _ = said(&mut c, &walk, &sim);
    sim.vehicles[vh.index as usize].health.cur = 500.0;
    sim.units[eng.index as usize].ai.fix.cur = None;
    assert!(said(&mut c, &walk, &sim).is_empty());
    // A pack released to the player: GivePowerup, once.
    sim.units[eng.index as usize].ai.supply.drop = Some(DropPlan {
        target: walk.player,
        slot: 1,
        until: sim.tick + 60,
        pressed: true,
    });
    let give = said(&mut c, &walk, &sim);
    assert_eq!(
        give,
        [(eng.index, "rep1_inf_chatter_GivePowerup".to_string())]
    );
    assert!(said(&mut c, &walk, &sim).is_empty());
    for (_, n) in start.iter().chain(&end).chain(&give) {
        assert!(has_take(&lib, n), "{n}");
    }
    // The voice read the AI's state and moved nothing.
    sim.units[eng.index as usize].ai.supply.drop = None;
    sim.vehicles[vh.index as usize].health.cur = 500.0;
    assert_eq!(sim.hash(), hash);
    println!("vo_events aid {start:?} {end:?} {give:?}");
}

#[test]
fn a_team_mate_tells_a_player_firing_beside_the_aats_weak_spot_to_hit_it() {
    let Some((_, db, lib)) = bf2() else { return };
    let mut walk = battle(&db);
    let mate = army(&mut walk, 0, Vec3::new(5.0, 0.0, 0.0));
    // The plate 1.6 m to the side of the hull's near face, 10 m ahead:
    // outside the 8 degree cone of an aim at the hull's middle.
    let vh = aat(&mut walk, Vec3::new(0.0, 0.0, -13.0), 1.6);
    let p = walk.player.index as usize;
    walk.sim.step(&[PadState {
        buttons: core::sim::buttons::FIRE,
        ..PadState::default()
    }]);
    assert!(walk.sim.units[p].soldier.prev_buttons() & core::sim::buttons::FIRE != 0);
    walk.sim.units[p].soldier.pos = Vec3::ZERO;
    walk.sim.units[p].soldier.yaw = 0.0;
    walk.sim.units[p].soldier.pitch = 0.0;
    walk.sim.reticle_pick = vec![Some((AimTarget::Vehicle(vh), 0))];
    let mut sim = walk.sim.clone();
    sim.events.clear();
    let mut c = commander();
    let hint = |c: &mut Commander, sim: &Sim| {
        said(c, &walk, sim)
            .into_iter()
            .filter(|(_, n)| n.contains("NotShootingCriticalHit"))
            .collect::<Vec<_>>()
    };
    let got = hint(&mut c, &sim);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, mate.index);
    let name = &got[0].1;
    assert_eq!(name, "rep1_inf_chatter_NotShootingCriticalHit_VOUnitNum86");
    assert!(has_take(&lib, name), "{name}");
    // Within 5 s: nothing; after, again.
    sim.tick += core::TICK_HZ as u64;
    assert!(hint(&mut c, &sim).is_empty());
    sim.tick += 5 * core::TICK_HZ as u64;
    assert_eq!(hint(&mut c, &sim).len(), 1);
    // Aimed at the plate: nothing.
    let plate = sim.vehicles[vh.index as usize].pos + Vec3::new(1.6, 1.5, 3.05);
    for _ in 0..8 {
        let (eye, _) = sim.units[p].aim_ray(sim.ground_rules, sim.views());
        let d = plate - eye;
        sim.units[p].soldier.yaw = (-d.x).atan2(-d.z);
        sim.units[p].soldier.pitch = d.y.atan2(d.x.hypot(d.z));
    }
    sim.tick += 6 * core::TICK_HZ as u64;
    assert!(hint(&mut c, &sim).is_empty());
    println!("vo_events not_shooting {name}");
}

#[test]
fn a_soldier_a_damage_region_hurts_chokes_with_his_classs_line() {
    let Some((_, db, lib)) = bf2() else { return };
    assert_eq!(
        game::roster::damage_region_sound(&db, "rep_inf_ep3_rifleman").as_deref(),
        Some("repmalechoke")
    );
    let mut walk = battle(&db);
    let mate = army(&mut walk, 0, Vec3::new(30.0, 0.0, 0.0));
    // A droid in the same pool chokes with its own class's line.
    let droid = army(&mut walk, 1, Vec3::new(30.0, 0.0, 1.0));
    walk.sim.damage_regions = vec![core::sim::DamageRegion::parse(
        "damage damagerate=1 personscale=5",
        core::region::Region::sphere(Vec3::new(30.0, 0.0, 0.0), 3.0),
    )
    .unwrap()];
    let asks = game::event_sounds::region_cries(&walk);
    assert_eq!(asks.len(), 2);
    assert_eq!((asks[0].0, asks[0].1), (mate.index, "repmalechoke"));
    assert_eq!(
        (asks[1].0, asks[1].1),
        (droid.index, "cis_inf_com_chatter_wound")
    );
    let hash = game::classdb::fnv1a_lowercase("repmalechoke");
    let mut lib = lib;
    let ears = game::sounds::Listener {
        pos: Vec3::new(28.0, 1.0, 0.0),
        ..Default::default()
    };
    // The voice idle: the choke starts on his handle.
    let mut cries = Vec::new();
    let added =
        game::event_sounds::region_cry_asks(&walk, &mut cries, |u| lib.crying(u), |n| lib.has(n));
    assert_eq!(
        added
            .iter()
            .map(|(u, n, _)| (*u, n.as_str()))
            .collect::<Vec<_>>(),
        [
            (mate.index, "repmalechoke"),
            (droid.index, "cis_inf_com_chatter_wound")
        ]
    );
    assert_eq!(cries[0], (mate.index, hash, asks[0].2));
    for (_, n, _) in &added {
        assert!(has_take(&lib, n), "{n}");
    }
    let started = lib.cries(&cries, &ears);
    assert_eq!(started.len(), 2, "a take starts on each");
    assert!(lib.crying(mate.index) && lib.crying(droid.index));
    // A name the bank does not hold asks nothing.
    let mut none = Vec::new();
    assert!(game::event_sounds::region_cry_asks(&walk, &mut none, |_| false, |_| false).is_empty());
    // While it sounds, no second start; a hurt cry this tick wins the voice.
    let mut cries = Vec::new();
    assert!(game::event_sounds::region_cry_asks(
        &walk,
        &mut cries,
        |u| lib.crying(u),
        |n| lib.has(n)
    )
    .is_empty());
    let mut cries = vec![(mate.index, 7, Vec3::ZERO)];
    game::event_sounds::region_cry_asks(&walk, &mut cries, |_| false, |_| true);
    assert_eq!(cries.len(), 2, "the hurt cry and the droid's choke");
    assert_eq!(cries[0], (mate.index, 7, Vec3::ZERO));
    println!("vo_events region {:?}", started[0].1.path);
}
