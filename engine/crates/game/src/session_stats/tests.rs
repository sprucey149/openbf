use super::*;

#[test]
fn prune_deletes_only_old_round_files() {
    let dir = std::env::temp_dir().join(format!("openbf_session_stats_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (
        "20261211-205426_bf2_kas2_con_single_p0_s42.json",
        "20261211-205433_tat2_eli_host_p0_s1.json",
    );
    for n in [a, b, "c.txt", "notes.json", "20261211-205426_tat2.jsonl"] {
        std::fs::write(dir.join(n), b"{}").unwrap();
    }
    // Now, and six days on: nothing is older than 7 days.
    assert_eq!(KEEP_SECS, 7 * 24 * 3600);
    assert_eq!(prune(&dir, SystemTime::now()), 0);
    let six = SystemTime::now() + Duration::from_secs(6 * 24 * 3600);
    assert_eq!(prune(&dir, six), 0);
    // Eight days on: both round files go; another JSON, the text file
    // and a match log stay (the writer's names only).
    let later = SystemTime::now() + Duration::from_secs(8 * 24 * 3600);
    assert_eq!(prune(&dir, later), 2);
    assert!(!dir.join(a).exists() && !dir.join(b).exists());
    for n in ["c.txt", "notes.json", "20261211-205426_tat2.jsonl"] {
        assert!(dir.join(n).exists(), "{n}");
    }
    assert_eq!(crate::dev::prune(&dir, "jsonl", later), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The LAN build id (`build.rs`) is the commit and a hash of the
/// uncommitted source: no cargo feature or recording switch can change
/// it, so a peer recording session stats plays LAN with one that is not.
#[test]
fn build_id_ignores_cargo_features() {
    let manifest = env!("CARGO_MANIFEST_DIR");
    for f in ["build.rs", "build_rules.rs"] {
        let src = std::fs::read_to_string(Path::new(manifest).join(f)).unwrap();
        assert!(
            !src.contains("CARGO_FEATURE") && !src.contains("CARGO_CFG_FEATURE"),
            "{f} must not read cargo features: the LAN build id would split flagged builds"
        );
        for switch in ["OPENBF_SESSION_STATS", "OPENBF_DEV", "OPENBF_MATCHLOG"] {
            assert!(
                !src.contains(switch),
                "{f} must not read {switch}: the LAN build id would split recording peers"
            );
        }
    }
    // No `session-stats` feature is left to split a build.
    let toml = std::fs::read_to_string(Path::new(manifest).join("Cargo.toml")).unwrap();
    assert!(!toml.contains("session-stats"));
    let id = crate::netplay::content::build_id();
    assert!(!id.contains("session"), "{id}");
}

/// Two identical rounds, one with the collector: the same sim hash every
/// tick (it observes, never steps or writes the sim), and the file holds
/// the round's header, a timeline and a row per slot.
#[test]
fn collector_leaves_the_sim_alone_and_writes_a_round() {
    let mut plain = WalkSim::new(7, glam::Vec3::ZERO, None);
    let mut watched = WalkSim::new(7, glam::Vec3::ZERO, None);
    let dir = std::env::temp_dir().join(format!("openbf_session_rounds_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let info = RoundInfo {
        map: "test".into(),
        mode: "con".into(),
        role: "single".into(),
        seed: 7,
        ..Default::default()
    };
    let mut stats = SessionStats::start(info, &watched, dir.clone());
    stats.adaptive = |_| Some(1.0);
    let idle = [core::sim::PadState::default()];
    let ticks = 25 * u64::from(TICK_HZ);
    for _ in 0..ticks {
        plain.step_tick(&idle);
        watched.step_tick(&idle);
        stats.tick(&watched);
        assert_eq!(
            plain.sim.hash(),
            watched.sim.hash(),
            "tick {}",
            plain.sim.tick
        );
    }
    let round = crate::round_stats::RoundStats::default();
    let path = stats
        .write(&watched, &round, None, "quit")
        .expect("written");
    assert!(
        stats.write(&watched, &round, None, "quit").is_none(),
        "once"
    );
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["schema"], SCHEMA);
    assert_eq!(v["map"], "test");
    assert!(!path.with_extension("json.tmp").exists());
    assert!(crate::dev::recorded_name(
        path.file_name().unwrap().to_str().unwrap(),
        "json"
    ));
    assert_eq!(v["reason"], "quit");
    assert_eq!(v["decided_by"], "unfinished");
    assert_eq!(v["build_id"], crate::netplay::content::build_id());
    let timeline = v["timeline"].as_array().unwrap();
    // t = 0, 10, 20 and the closing sample at 25.
    let t: Vec<u64> = timeline.iter().map(|s| s["t"].as_u64().unwrap()).collect();
    assert_eq!(t, [0, 10, 20, 25]);
    assert_eq!(timeline[0]["adaptive"], 1.0);
    let players = v["players"].as_array().unwrap();
    assert_eq!(players.len(), watched.sim.units.len());
    assert!(players.iter().any(|p| p["human"] == true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A round where the human and a bot each play the hero: both get a
/// hero life (accepted tick, class, end) beside their ordinary life,
/// the human's kill of the bot hero is a hero kill, and the class
/// totals split hero from ordinary classes.
#[test]
fn hero_lives_and_class_totals() {
    let mut walk = WalkSim::new(7, glam::Vec3::ZERO, None);
    let p = walk.player;
    let u = &walk.sim.units[p.index as usize];
    let class = core::unit::UnitClass {
        consts: u.spec.consts,
        max_health: u.health.max,
        health_type: u.spec.health_type,
        weapon_class: u.weapon_class,
        total_clips: 6,
        weapon_slot: u.weapon_slot,
        slots: u.spec.slots.clone(),
        jet: false,
        capture_posts: true,
        drops: Default::default(),
        chunk: None,
        droideka: None,
        min: 1,
        max: None,
        unlock_points: 0,
    };
    for team in 0..2 {
        walk.sim.classes[team] = vec![class.clone(), class.clone()];
        let mut hero = walk.teams[team].classes[0].clone();
        hero.name = format!("hero{team}");
        walk.teams[team].classes.truncate(1);
        walk.teams[team].classes.push(hero);
    }
    walk.sim.heroes = Some(core::sim::heroes::Heroes::new([Some(1), Some(1)]));
    // A post per side to respawn the heroes at.
    for (team, x) in [(0u8, 0.0f32), (1, 60.0)] {
        let pos = glam::Vec3::new(x, 0.0, 0.0);
        let (capture_time, neutralize_time) = core::cp::CpDef::class_times(true);
        walk.sim.add_cp(
            core::cp::CpDef {
                name: format!("cp{team}"),
                pos,
                capture: core::region::Region::sphere(pos, 8.0),
                control: None,
                value_bleed: 10,
                value_atk: [10; 2],
                value_def: [10; 2],
                spawn_nodes: vec![(pos, 0.0)],
                capture_time,
                neutralize_time,
            },
            Some(team),
        );
    }
    let spec = walk.teams[1].spec(
        1,
        glam::Vec3::new(30.0, 0.0, 0.0),
        0.0,
        core::unit::Controller::Ai,
        0,
    );
    let bot = walk.sim.spawn(&spec).expect("an enemy bot").index as usize;
    let dir = std::env::temp_dir().join(format!("openbf_session_heroes_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let info = RoundInfo {
        map: "test".into(),
        mode: "con".into(),
        role: "single".into(),
        ..Default::default()
    };
    let mut stats = SessionStats::start(info, &walk, dir.clone());
    let idle = [core::sim::PadState::default()];
    let run = |walk: &mut WalkSim, stats: &mut SessionStats, n: u64| {
        for _ in 0..n {
            walk.step_tick(&idle);
            stats.tick(walk);
        }
    };
    run(&mut walk, &mut stats, 2 * u64::from(TICK_HZ));
    let accepted = walk.sim.tick;
    walk.sim.events.clear();
    assert!(walk.sim.accept_scripted_hero(p.index));
    assert!(walk.sim.accept_scripted_hero(bot as u32));
    stats.tick(&walk);
    run(&mut walk, &mut stats, u64::from(TICK_HZ));
    let hero_p = walk.sim.handle(p.index as usize);
    let hero_b = walk.sim.handle(bot);
    assert!(walk.sim.is_hero(hero_p) && walk.sim.is_hero(hero_b));
    let killed = walk.sim.tick;
    walk.sim.events.clear();
    walk.sim.kill_unit_by(hero_b, Some(hero_p));
    stats.tick(&walk);
    run(&mut walk, &mut stats, u64::from(TICK_HZ));
    let round = crate::round_stats::RoundStats::default();
    let v = stats.json(&walk, &round, None, "quit");
    assert_eq!(v["schema"], SCHEMA);
    let heroes = &v["heroes"];
    assert_eq!(heroes["classes"], serde_json::json!(["hero0", "hero1"]));
    let hl = heroes["lives"].as_array().unwrap();
    assert_eq!(hl.len(), 2, "{hl:#?}");
    let human = hl.iter().find(|l| l["human"] == true).unwrap();
    let botl = hl.iter().find(|l| l["human"] == false).unwrap();
    assert_eq!(human["unit"], p.index);
    assert_eq!(human["class"], format!("hero{}", human["team"]));
    assert_eq!(human["accepted_tick"], accepted);
    assert_eq!(human["spawn_tick"], accepted);
    assert_eq!(human["kills"], 1);
    assert_eq!(human["end"], "round_end");
    assert_eq!(botl["unit"], bot);
    assert_eq!(botl["accepted_tick"], accepted);
    assert_eq!(botl["end"], "killed");
    assert_eq!(botl["end_tick"], killed);
    assert_eq!(botl["killed_by"]["unit"], p.index);
    assert_eq!(botl["killed_by"]["hero"], true);
    assert_eq!(botl["killed_by"]["human"], true);
    // Their ordinary lives before: ended by the accept, no death.
    let lives = v["lives"].as_array().unwrap();
    for unit in [u64::from(p.index), bot as u64] {
        let first = lives.iter().find(|l| l["unit"] == unit).unwrap();
        assert_eq!(first["hero"], false);
        assert_eq!(first["end"], "despawned");
        assert_eq!(first["end_tick"], accepted);
    }
    // The human's row: one hero kill, split by class.
    let row = v["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["unit"] == p.index)
        .unwrap();
    assert_eq!(row["hero_kills"], 1);
    assert_eq!(row["hero_deaths"], 0);
    // Schema 3: the hero's kill is in his hero weapons, not his own.
    let hw = row["hero_weapons"].as_object().unwrap();
    assert_eq!(
        hw.values()
            .map(|w| w["kills"].as_u64().unwrap())
            .sum::<u64>(),
        1
    );
    assert!(row["weapons"]
        .as_object()
        .unwrap()
        .values()
        .all(|w| w["kills"] == 0));
    assert!(row["hero_time_s"].as_f64().unwrap() > 0.0);
    let bot_row = v["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["unit"] == bot)
        .unwrap();
    assert_eq!(bot_row["deaths_by"]["enemy_hero"], 1);
    let hero_name = human["class"].as_str().unwrap();
    assert_eq!(row["by_class"][hero_name]["hero"], true);
    assert_eq!(row["by_class"][hero_name]["kills"], 1);
    let totals = v["class_totals"].as_array().unwrap();
    let bot_hero = totals
        .iter()
        .find(|t| t["human"] == false && t["hero"] == true)
        .unwrap();
    assert_eq!(
        (bot_hero["lives"].clone(), bot_hero["deaths"].clone()),
        (1.into(), 1.into())
    );
    assert!(totals
        .iter()
        .any(|t| t["human"] == false && t["hero"] == false && t["team"] == botl["team"]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Schema 3: a bot's shot, hit and kill of the human land on the bot's
/// weapon; the human's death is an enemy death by that weapon to a
/// bot; the bot's boundary death is `env_boundary`; the human is this
/// machine's first seat.
#[test]
fn weapons_deaths_by_cause_and_who() {
    let mut walk = WalkSim::new(7, glam::Vec3::ZERO, None);
    let p = walk.player;
    let spec = walk.teams[1].spec(
        1,
        glam::Vec3::new(30.0, 0.0, 0.0),
        0.0,
        core::unit::Controller::Ai,
        0,
    );
    let bot = walk.sim.spawn(&spec).expect("an enemy bot");
    let w = walk.sim.units[bot.index as usize].weapon_class as u32;
    let wname = weapon_name(&walk.sim, w);
    let mut stats = SessionStats::start(RoundInfo::default(), &walk, std::env::temp_dir());
    let idle = [core::sim::PadState::default()];
    walk.step_tick(&idle);
    stats.tick(&walk);
    let p = walk.sim.handle(p.index as usize);
    let bot = walk.sim.handle(bot.index as usize);
    walk.sim.events.clear();
    walk.sim.events.push(Event::Shot {
        unit: bot,
        weapon_class: w,
        origin: glam::Vec3::ZERO,
        dir: glam::Vec3::X,
    });
    walk.sim.events.push(Event::Hit {
        direct: true,
        shooter: bot,
        victim: p,
        damage: 30.0,
        age: 0.1,
        health_left: 70.0,
        dir: glam::Vec3::X,
        dealt: 1.0,
        taken: 1.0,
    });
    stats.tick(&walk);
    walk.sim.events.clear();
    walk.sim.kill_unit_by(p, Some(bot));
    stats.tick(&walk);
    walk.sim.events.clear();
    walk.sim.kill_environment(bot, DeathCause::Boundary);
    stats.tick(&walk);
    let round = crate::round_stats::RoundStats::default();
    let v = stats.json(&walk, &round, None, "quit");
    assert_eq!(v["schema"], 3);
    assert_eq!(v["local_slots"], serde_json::json!([walk.local_slot]));
    assert_eq!(v["lan"], false);
    let row = |unit: u32| {
        v["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["unit"] == unit)
            .unwrap()
            .clone()
    };
    let b = row(bot.index);
    assert_eq!(b["who"], "bot");
    let bw = &b["weapons"][&wname];
    assert_eq!(
        (&bw["shots"], &bw["hits"], &bw["kills"]),
        (&1.into(), &1.into(), &1.into()),
        "{b:#}"
    );
    assert_eq!(bw["damage_dealt"], 30.0);
    assert_eq!(b["hero_weapons"], serde_json::json!({}));
    assert_eq!(b["kills_of_humans"], 1);
    assert_eq!(b["deaths_by"]["env_boundary"], 1);
    let h = row(p.index);
    assert_eq!(
        (&h["who"], &h["local"], &h["seat"]),
        (&"local".into(), &true.into(), &0.into())
    );
    assert_eq!(h["deaths_by"]["enemy"], 1);
    assert_eq!(h["deaths_by_weapon"][&wname], 1);
    assert_eq!(h["deaths_to_bots"], 1);
    assert!(h["round_awards"]["bantha_fodder"].as_u64().is_some());
    let life = v["lives"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["unit"] == p.index && l["end"] == "killed")
        .unwrap();
    assert_eq!(life["killed_with"], wname.as_str());
    assert_eq!(life["riding"], serde_json::Value::Null);
    assert_eq!(v["round_award_winners"]["bantha_fodder"]["count"], 1);
}

/// Round with the human (`p`) and one enemy bot, stepped once; the
/// collector and both handles.
fn duel() -> (WalkSim, SessionStats, UnitHandle, UnitHandle) {
    let mut walk = WalkSim::new(7, glam::Vec3::ZERO, None);
    let p = walk.player;
    let spec = walk.teams[1].spec(
        1,
        glam::Vec3::new(30.0, 0.0, 0.0),
        0.0,
        core::unit::Controller::Ai,
        0,
    );
    let bot = walk.sim.spawn(&spec).expect("an enemy bot");
    let mut stats = SessionStats::start(RoundInfo::default(), &walk, std::env::temp_dir());
    walk.step_tick(&[core::sim::PadState::default()]);
    stats.tick(&walk);
    let p = walk.sim.handle(p.index as usize);
    let bot = walk.sim.handle(bot.index as usize);
    (walk, stats, p, bot)
}

/// One collector tick over exactly `events` (no sim step).
fn feed(walk: &mut WalkSim, stats: &mut SessionStats, events: Vec<Event>) {
    walk.sim.events = events;
    stats.tick(walk);
}

fn row(v: &serde_json::Value, unit: u32) -> serde_json::Value {
    v["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["unit"] == unit)
        .unwrap()
        .clone()
}

fn hit(shooter: UnitHandle, victim: UnitHandle, age: f32, direct: bool) -> Event {
    Event::Hit {
        direct,
        shooter,
        victim,
        damage: 10.0,
        age,
        health_left: 90.0,
        dir: glam::Vec3::X,
        dealt: 1.0,
        taken: 1.0,
    }
}

/// A building's or capital ship's own gun shoots, hits and kills as
/// unit index `u32::MAX` (`core::sim::guns`): no row, no crash (it
/// once grew the rows to 4e9 and aborted every space battle).
#[test]
fn a_gun_with_no_unit_makes_no_row() {
    let (mut walk, mut stats, p, _) = duel();
    let gun = UnitHandle {
        index: u32::MAX,
        gen: 3,
    };
    let w = walk.sim.units[p.index as usize].weapon_class as u32;
    feed(
        &mut walk,
        &mut stats,
        vec![
            Event::Shot {
                unit: gun,
                weapon_class: w,
                origin: glam::Vec3::ZERO,
                dir: glam::Vec3::X,
            },
            Event::Throw {
                unit: gun,
                weapon_class: w,
                origin: glam::Vec3::ZERO,
            },
            hit(gun, p, 0.0, true),
            Event::TurretHit {
                shooter: gun,
                turret: 0,
                team: 0,
                damage: 5.0,
                health_left: 0.0,
            },
            Event::Kill {
                shooter: gun,
                victim: p,
            },
        ],
    );
    assert_eq!(stats.units.len(), walk.sim.units.len());
    let v = stats.json(
        &walk,
        &crate::round_stats::RoundStats::default(),
        None,
        "quit",
    );
    assert_eq!(v["players"].as_array().unwrap().len(), walk.sim.units.len());
    assert_eq!(row(&v, p.index)["damage_taken"], 10.0);
}

/// The bolt's own Impact names a direct hit's weapon: a rocket fired,
/// then the rifle, then the rocket lands: the rocket's hit and kill.
/// A blast goes to the blown-up class his LIFE fired, so a grenade he
/// threw in an earlier life (and an ally's of that class going off
/// now) takes nothing from his rocket's blast.
#[test]
fn hits_take_the_bolts_weapon_and_blasts_the_lifes() {
    let (mut walk, mut stats, p, bot) = duel();
    let base = walk.sim.weapon_classes.len() as u32;
    let named = |name: &str| core::weapon::WeaponClass {
        name: name.into(),
        ..core::weapon::WeaponClass::bf2_rifle()
    };
    let mut rocket = named("t_rocket");
    rocket.ordnance.explosion = Some(Default::default());
    // The grenade first: the lower class, which a set's order tried first.
    walk.sim.weapon_classes.push(named("t_grenade"));
    walk.sim.weapon_classes.push(rocket);
    walk.sim.weapon_classes.push(named("t_rifle"));
    let (grenade, rocket, rifle) = (base, base + 1, base + 2);
    let shot = |unit, weapon_class| Event::Shot {
        unit,
        weapon_class,
        origin: glam::Vec3::ZERO,
        dir: glam::Vec3::X,
    };
    let impact = |weapon_class, surface| Event::Impact {
        pos: glam::Vec3::ZERO,
        dir: glam::Vec3::X,
        weapon_class,
        surface,
        vehicle: None,
    };
    use core::impact::Surface;
    // Life 1: a grenade thrown; then the bot dies and respawns.
    feed(
        &mut walk,
        &mut stats,
        vec![Event::Throw {
            unit: bot,
            weapon_class: grenade,
            origin: glam::Vec3::ZERO,
        }],
    );
    feed(&mut walk, &mut stats, vec![]);
    {
        let u = &mut walk.sim.units[bot.index as usize];
        u.gen += 1;
    }
    let bot = walk.sim.handle(bot.index as usize);
    feed(&mut walk, &mut stats, vec![]);
    // Life 2: rocket, then rifle; the rocket lands on the human.
    feed(&mut walk, &mut stats, vec![shot(bot, rocket)]);
    feed(&mut walk, &mut stats, vec![shot(bot, rifle)]);
    feed(
        &mut walk,
        &mut stats,
        vec![impact(rocket, Surface::Soldier), hit(bot, p, 0.4, true)],
    );
    // An ally's grenade and the rocket's blast on one tick.
    feed(
        &mut walk,
        &mut stats,
        vec![
            Event::StickyBlast {
                pos: glam::Vec3::ZERO,
                weapon_class: grenade,
            },
            impact(rocket, Surface::Terrain),
            hit(bot, p, core::sim::BLAST_AGE, false),
        ],
    );
    let v = stats.json(
        &walk,
        &crate::round_stats::RoundStats::default(),
        None,
        "quit",
    );
    let b = row(&v, bot.index);
    let w = &b["weapons"];
    assert_eq!(w["t_rocket"]["hits"], 1, "{w:#}");
    assert_eq!(w["t_rocket"]["damage_dealt"], 20.0, "{w:#}");
    assert_eq!(w["t_rocket"]["estimated_hits"], 0, "{w:#}");
    assert_eq!(w["t_rifle"]["damage_dealt"], 0.0, "{w:#}");
    assert_eq!(w["t_grenade"]["damage_dealt"], 0.0, "{w:#}");
    assert_eq!(w["t_grenade"]["throws"], 1, "{w:#}");
}

/// Both fired this life and both blew up this tick: the blast takes
/// the one whose event came last before the hit, booked as a guess.
#[test]
fn two_blasts_of_one_life_are_a_guess() {
    let (mut walk, mut stats, p, bot) = duel();
    let base = walk.sim.weapon_classes.len() as u32;
    let mut a = core::weapon::WeaponClass {
        name: "t_mortar".into(),
        ..core::weapon::WeaponClass::bf2_rifle()
    };
    a.ordnance.explosion = Some(Default::default());
    walk.sim.weapon_classes.push(a);
    let mortar = base;
    let grenade = walk.sim.units[bot.index as usize].weapon_class as u32;
    feed(
        &mut walk,
        &mut stats,
        vec![
            Event::Throw {
                unit: bot,
                weapon_class: grenade,
                origin: glam::Vec3::ZERO,
            },
            Event::Shot {
                unit: bot,
                weapon_class: mortar,
                origin: glam::Vec3::ZERO,
                dir: glam::Vec3::X,
            },
        ],
    );
    feed(
        &mut walk,
        &mut stats,
        vec![
            Event::StickyBlast {
                pos: glam::Vec3::ZERO,
                weapon_class: grenade,
            },
            Event::Impact {
                pos: glam::Vec3::ZERO,
                dir: glam::Vec3::X,
                weapon_class: mortar,
                surface: core::impact::Surface::Terrain,
                vehicle: None,
            },
            hit(bot, p, core::sim::BLAST_AGE, false),
        ],
    );
    let v = stats.json(
        &walk,
        &crate::round_stats::RoundStats::default(),
        None,
        "quit",
    );
    let w = &row(&v, bot.index)["weapons"]["t_mortar"];
    assert_eq!(
        (&w["damage_dealt"], &w["estimated_hits"]),
        (&10.0.into(), &1.into()),
        "{w:#}"
    );
}

/// The vehicle rows: the human rides a hover tank, shoots the bot's
/// tank to pieces and the bot with it; the bot's death takes the
/// weapon of the hit that destroyed his tank (exact).
#[test]
fn vehicle_rows() {
    use core::vehicle::{SeatKind, VehicleKind, VehicleSpec};
    let (mut walk, mut stats, p, bot) = duel();
    let my_team = walk.sim.units[p.index as usize].team;
    let spec = |team: u8| VehicleSpec {
        kind: VehicleKind::Hover,
        class: 0,
        home_team: Some(team),
        neutral_when_empty: false,
        spawn_pad: None,
        pos: glam::Vec3::new(if team == my_team { 5.0 } else { 28.0 }, 0.0, 0.0),
        yaw: 0.0,
        max_health: 1000.0,
        health_type: core::weapon::HealthType::Vehicle,
        seats: vec![SeatKind::Pilot],
    };
    let mine = walk.sim.spawn_vehicle(&spec(my_team));
    let theirs = walk.sim.spawn_vehicle(&spec(1 - my_team));
    assert!(walk.sim.enter_vehicle(p, mine, 0));
    assert!(walk.sim.enter_vehicle(bot, theirs, 0));
    let cannon = walk.sim.weapon_classes.len() as u32;
    walk.sim.weapon_classes.push(core::weapon::WeaponClass {
        name: "t_cannon".into(),
        ..core::weapon::WeaponClass::bf2_rifle()
    });
    for _ in 0..TICK_HZ {
        feed(&mut walk, &mut stats, vec![]);
    }
    walk.sim.events = vec![
        Event::Impact {
            pos: glam::Vec3::ZERO,
            dir: glam::Vec3::X,
            weapon_class: cannon,
            surface: core::impact::Surface::Vehicle,
            vehicle: Some(theirs),
        },
        Event::VehicleHit {
            shooter: Some(p),
            vehicle: theirs,
            damage: 100.0,
            dir: Some(glam::Vec3::X),
        },
        Event::VehicleDestroyed {
            vehicle: theirs,
            class: 0,
            pos: glam::Vec3::ZERO,
            vel: glam::Vec3::ZERO,
            killer: Some(p),
        },
    ];
    walk.sim.kill_unit_by(bot, Some(p));
    assert!(walk
        .sim
        .events
        .iter()
        .any(|e| matches!(e, Event::Kill { .. })));
    stats.tick(&walk);
    let v = stats.json(
        &walk,
        &crate::round_stats::RoundStats::default(),
        None,
        "quit",
    );
    let h = row(&v, p.index);
    let ride = &h["vehicles"]["vehicle0"];
    assert!(ride["time_s"].as_f64().unwrap() >= 1.0, "{h:#}");
    assert_eq!(
        (&ride["kills"], &ride["vehicle_damage_dealt"]),
        (&1.into(), &100.0.into()),
        "{h:#}"
    );
    assert_eq!(h["vehicles_destroyed"]["vehicle0"], 1, "{h:#}");
    assert_eq!(h["vehicle_damage_dealt"], 100.0);
    let b = row(&v, bot.index);
    assert_eq!(b["deaths_by"]["enemy_vehicle"], 1, "{b:#}");
    let life = v["lives"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["unit"] == bot.index && l["end"] == "killed")
        .unwrap();
    assert_eq!(life["killer_riding"], "vehicle0");
    assert_eq!(life["killed_with"], "t_cannon");
    assert_eq!(life["riding"], "vehicle0");
    let w = &h["weapons"]["t_cannon"];
    assert_eq!(
        (&w["kills"], &w["estimated_kills"], &w["estimated_hits"]),
        (&1.into(), &0.into(), &0.into()),
        "{h:#}"
    );
    let mine_life = v["lives"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["unit"] == p.index)
        .unwrap();
    assert_eq!(mine_life["riding"], "vehicle0");
}

/// A splitscreen seat is `local` with its seat; a LAN peer's human is
/// `lan`; a slot a person and then a bot (a proxy) played says so.
#[test]
fn seats_lan_peers_and_kind_changes() {
    let (mut walk, mut stats, p, _) = duel();
    let second = walk.add_local_player(1, None).expect("a second seat");
    let peer = walk.sim.join_human(2, None).expect("a LAN human");
    feed(&mut walk, &mut stats, vec![]);
    walk.sim.units[p.index as usize].proxy_human = Some(core::ai::proxy::Strength::Good.profile());
    feed(&mut walk, &mut stats, vec![]);
    let v = stats.json(
        &walk,
        &crate::round_stats::RoundStats::default(),
        None,
        "quit",
    );
    assert_eq!(v["local_slots"], serde_json::json!([0, 1]));
    let s = row(&v, second.index);
    assert_eq!(
        (&s["who"], &s["local"], &s["seat"]),
        (&"local".into(), &true.into(), &1.into()),
        "{s:#}"
    );
    let l = row(&v, peer.index);
    assert_eq!(
        (&l["who"], &l["local"], &l["seat"]),
        (&"lan".into(), &false.into(), &serde_json::Value::Null),
        "{l:#}"
    );
    let h = row(&v, p.index);
    assert_eq!(h["kind_changed"], true, "{h:#}");
    assert!(h["human_time_s"].as_f64().unwrap() > 0.0);
    assert_eq!(l["kind_changed"], false);
}

/// On for a played round in every build while dev mode is on; the env
/// switch turns it off, or on for automated rounds too.
#[test]
fn the_switch_follows_dev_mode_and_the_env() {
    assert_eq!(switch(None, None, true), crate::dev::DEFAULT_ON);
    assert!(!switch(None, None, false), "automated rounds: opt in");
    assert!(!switch(None, Some("0"), true));
    assert!(!switch(Some("1"), Some("0"), true));
    assert!(switch(Some("0"), Some("1"), false));
    assert!(!switch(Some("0"), None, true), "dev mode off: off");
    assert!(switch(Some("1"), Some(""), true));
}

#[test]
fn death_causes_are_snake_case() {
    assert_eq!(snake(DeathCause::KillFloor), "kill_floor");
    assert_eq!(snake(DeathCause::Boundary), "boundary");
    assert_eq!(snake(DeathCause::HeroExhausted), "hero_exhausted");
}

#[test]
fn era_and_safe_names() {
    assert_eq!(era(&["rep".into(), "cis".into()]), "cw");
    assert_eq!(era(&["all".into(), "imp".into()]), "gcw");
    assert_eq!(safe("tat2/con x"), "tat2_con_x");
}
