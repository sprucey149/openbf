use super::*;

#[test]
fn a_target_behind_the_camera_keeps_its_side() {
    let view_proj = glam::Mat4::perspective_rh(60f32.to_radians(), 1.0, 0.1, 1000.0);
    // Right-handed: +Z is behind the camera. The marker for a target on
    // the right must sit on the right edge, not its mirror.
    let (right, on_screen) = marker_screen(view_proj, glam::Vec3::new(10.0, 0.0, 10.0));
    assert!(!on_screen);
    assert!(right[0] > 0.0, "{right:?}");
    let (left, _) = marker_screen(view_proj, glam::Vec3::new(-10.0, 0.0, 10.0));
    assert!(left[0] < 0.0, "{left:?}");
}

/// Issue #173, through the HUD model: a LAN guest's view (slot 1) with
/// nothing under his own aim is not red while the host's (slot 0) aim
/// is on an enemy. The same fixture on slot 0 is red.
#[test]
fn hud_reticle_colours_from_the_views_own_slot() {
    use core::sim::AimTarget;
    let mut walk = WalkSim::new(1, glam::Vec3::ZERO, None);
    let enemy = walk
        .sim
        .spawn(&core::unit::UnitSpec::trooper(
            1,
            glam::Vec3::new(0.0, 0.0, -20.0),
        ))
        .unwrap();
    walk.sim.reticle_pick = vec![Some((AimTarget::Unit(enemy), -1)), None];
    let mut feed = game::event_feed::EventFeed::default();
    let player = walk.player.index as usize;
    walk.sim.units[player].spec.player_slot = Some(1);
    let guest = hud_model(&walk, &mut feed, 16.0 / 9.0).reticle;
    assert_eq!(guest, Some(0), "the guest's reticle is not red");
    walk.sim.units[player].spec.player_slot = Some(0);
    let host = hud_model(&walk, &mut feed, 16.0 / 9.0).reticle;
    assert_eq!(host, Some(-1), "the host's reticle is red");
}

/// A BF1 class's award keeps the HUD row of the weapon it replaces; in the
/// hands it is still called by its own name. Skips without the class bakes.
#[test]
fn an_award_in_the_hands_is_named_as_the_award() {
    let dir = game::assets::baked_root().join("classes");
    if !dir.join("bf1_all.ron").is_file() {
        eprintln!("SKIP: class bakes absent");
        return;
    }
    let db = game::roster::load_classdb(&dir, "bf1", &game::roster::FACTION_ORDER).unwrap();
    let roster =
        game::roster::ClassRoster::build(&db, "imp_inf_dark_trooper", 1, None).expect("class");
    let mut w = WalkSim::new(1, glam::Vec3::ZERO, None);
    let me = w.player.index as usize;
    let team = usize::from(w.sim.units[me].team.min(1));
    let kit = roster.register(&mut w.sim, &mut Vec::new());
    let own = kit.weapon_class;
    let (slot, award) = kit
        .slots
        .iter()
        .map(|s| (s.slot, s.weapon_class))
        .find(|(_, c)| w.sim.weapon_classes[*c].unlock_medal().is_some())
        .expect("the class has an award");
    w.sim.classes[team] = vec![kit];
    w.teams[team].classes[0] = game::walk::ClassVisual::from_roster_with_held(&roster);
    w.sim.units[me].spec.class = 0;
    let mut feed = game::event_feed::EventFeed::default();
    let hands = w.sim.units[me].weapon_slot;
    let mut held = |class: usize, slot: u8| {
        w.sim.units[me].weapon_class = class;
        w.sim.units[me].weapon_slot = slot;
        hud_model(&w, &mut feed, 16.0 / 9.0).weapon.unwrap().name
    };
    let normal = held(own, hands);
    assert_eq!(normal, "imp_weap_inf_shotgun");
    let named = held(award, slot);
    assert!(named.to_ascii_lowercase().contains("award"), "{named}");
}

#[test]
fn renamed_conquest_and_optional_mission_views_keep_existing_launch_paths() {
    let dir = std::env::temp_dir().join(format!("openbf-launch-alias-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.ron"),
        r#"(map: "tat2", source_game: "bf2", terrain_name: None, sky_name: None,
        terrain_glb: None, models: [], textures: [], classes: [], geometries: [],
        regions: [], instances: [], layers: [
            (name: "tat2_design", worlds: ["tat2_design"], regions: [], instances: [])
        ])"#,
    )
    .unwrap();
    let mission: game::mission::MissionDef = ron::from_str(
        r#"(map: "tat2", mode: "con", source_game: "bf2", teams: [
            (faction: "all", units: 20, tickets: 150),
            (faction: "imp", units: 20, tickets: 150)],
            ai_alive_cap: 16, spawn_delay: 10.0, spawn_interval: 0.25)"#,
    )
    .unwrap();
    let (scene, _) = game::assets::load_battle_scene(&dir, "con").unwrap();
    assert_ne!(dir.file_name().unwrap(), mission.map.as_str());
    validate_mission(&scene, Some(&mission)).unwrap();
    // Existing views can load a design fallback without a mission. The
    // timed runner and sim-trace enforce their stricter mode contract.
    let (scene, load) = game::assets::load_battle_scene(&dir, "ass").unwrap();
    assert_eq!(load.layer.as_deref(), Some("tat2_design"));
    validate_mission(&scene, None).unwrap();
    assert!(game::assets::load_battle_scene(&dir, "eli").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

mod native_spawn_tests {
    include!("battle/native_spawn_tests.rs");
}

mod space_ctf_kill_floor_tests {
    include!("battle/space_ctf_kill_floor_tests.rs");
}

mod mode_voice_tests {
    include!("battle/mode_voice_tests.rs");
}

mod destroyable_world_tests {
    include!("battle/destroyable_world_tests.rs");
}

/// HTGTW: use the battle's actual setup/install and feed constructors.
/// The authored building is off its pivot: a radius-zero fallback cannot
/// stand in for the collision bounds installed for acquisition.
#[test]
fn htgtw_battle_installs_turret_bounds_and_readout_names() {
    use core::sim::{AimTarget, PadState};
    let dir = std::env::temp_dir().join(format!("openbf-htgtw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // No models or textures: this fixture exercises the setup, not GPU upload.
    std::fs::write(
        dir.join("manifest.ron"),
        r#"(
        map: "htgtw", source_game: "bf2", terrain_name: None,
        sky_name: None, terrain_glb: None, models: [], textures: [],
        classes: [(name: "fixture_dish", base: "armedbuilding", geometry: Some("dish"))],
        geometries: [], regions: [],
        instances: [(class: "fixture_dish", name: "dish1",
            rotation: ((1,0,0),(0,1,0),(0,0,1)),
            translation: (0,0,-15), props: [])],
        collision: [(geometry: "dish", glb: None, prims: [(
            name: "dish_body", kind: "box", dims: (2,2,2),
            rotation: ((1,0,0),(0,1,0),(0,0,1)), translation: (1.5,1.5,0)
        )])]
    )"#,
    )
    .unwrap();
    let props = [
        ("BuildingSection", "TURRET1"),
        ("WeaponName", "fixture_gun"),
        ("MaxHealth", "300"),
        ("Label", "Fixture Dish"),
    ];
    let defs = vec![game::classdb::ClassDef {
        name: "fixture_dish".into(),
        kind: "entc".into(),
        base: "armedbuilding".into(),
        props: props
            .into_iter()
            .map(|(k, v)| (mungefs::fnv1a_lowercase(k), v.into()))
            .collect(),
    }];
    std::fs::write(dir.join("classes.ron"), ron::to_string(&defs).unwrap()).unwrap();
    let mut scene = game::assets::load_scene(&dir).unwrap();
    // A flat synthetic terrain grid grounds the player through make_walk.
    scene.terrain = Some(game::assets::CpuMesh {
        positions: vec![
            [-32.0, 0.0, -32.0],
            [32.0, 0.0, -32.0],
            [-32.0, 0.0, 32.0],
            [32.0, 0.0, 32.0],
        ],
        normals: Vec::new(),
        uvs: Vec::new(),
        colors: Vec::new(),
        indices: Vec::new(),
        submeshes: Vec::new(),
        spec: Vec::new(),
        light: Vec::new(),
        scroll: Vec::new(),
        groups: Vec::new(),
        sphere: None,
        vis_top: None,
        render_grid: None,
        contact_surface: false,
    });
    let setup = BattleSetup {
        spawn_set: true,
        ai: Some(0),
        ..BattleSetup::base(42, Default::default(), dir.join("absent_sides"))
    };
    let mut walk = make_walk(&scene, &setup).unwrap();
    assert_eq!(walk.vehicle_classes, ["fixture_dish"]);
    let (h, v) = walk.sim.alive_vehicles().next().expect("installed turret");
    assert_eq!(v.instance, Some(0));
    let (centre, radius) = v.aim_sphere.expect("building sphere stored by install");
    // The fixture box is [-0.5,3.5] on x/y and [-2,2] on z.
    assert!(centre.distance(glam::Vec3::new(1.5, 1.5, 0.0)) < 1e-5);
    assert!((radius - 12.0_f32.sqrt()).abs() < 1e-5);
    let blast = walk.sim.blast_setup[v.class as usize].as_ref().unwrap();
    assert_eq!(blast.sphere_radius, 0.0, "no side-baked blast bounds");
    let player = &mut walk.sim.units[walk.player.index as usize];
    player.soldier.pitch = 0.0;
    player.soldier.yaw = 0.0;
    walk.sim.step(&[PadState::default()]);
    assert_eq!(
        walk.sim.reticle_pick[0],
        Some((AimTarget::Vehicle(h), 0)),
        "picked from 15 m"
    );
    let feed = game::event_feed::EventFeed::for_walk(&dir, "bf2", &walk);
    let target = feed.target(&walk.sim, 0).expect("picked turret readout");
    assert_eq!(target.name, "Fixture Dish");
    assert_eq!(target.health_fraction, 1.0);
    walk.sim.vehicles[h.index as usize].health.cur = 75.0;
    assert_eq!(feed.target(&walk.sim, 0).unwrap().health_fraction, 0.25);
    std::fs::remove_dir_all(&dir).unwrap();
}
#[test]
fn instant_action_real_map_uses_ratios_tickets_and_one_human_slot() {
    let assets = game::assets::baked_root();
    let path = assets.join("bf1_nab2");
    if !path.join("manifest.ron").exists() {
        eprintln!("SKIP: no real bake");
        return;
    }
    let mut scene = game::assets::load_scene(&path).unwrap();
    scene.apply_mode_layer("con");
    let mut setup = BattleSetup {
        team_size_pct: Some(100),
        player_team: 1,
        ..BattleSetup::base(42, Default::default(), assets.join("classes"))
    };
    // Resolve missions independently of the bake location.
    setup.mission = Some(
        game::mission::MissionDef::load(&std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../missions/bf1_nab2_con.ron"
        )))
        .unwrap(),
    );
    assert_eq!(scene.manifest.map, "naboo2");
    assert_eq!(setup.mission.as_ref().unwrap().map, "bf1_nab2");
    let mut walk = make_walk(&scene, &setup).unwrap();
    // The map's own row (`conquest_defaults`): its team sizes and tickets.
    let d = game::conquest_defaults::for_map("bf1_nab2", false).unwrap();
    let c = d.combatants;
    assert_eq!(walk.sim.team_combatants, Some(c));
    // The opening bots wait off the field for their seeded entrance
    // (321c19535, Sim::stagger_opening_ai); they count with the ones on it.
    let fielded = [0u8, 1].map(|t| {
        let on = |u: &&core::unit::Unit| u.alive || u.respawn_at.is_some();
        walk.sim
            .units
            .iter()
            .filter(on)
            .filter(|u| u.team == t)
            .count() as u32
    });
    assert_eq!(fielded, c);
    // All of them are on the field once the 10 s entrance is over.
    for _ in 0..=10 * core::TICK_HZ {
        walk.step_tick(&[core::sim::PadState::default()]);
    }
    assert_eq!(walk.sim.battle.teams.map(|t| t.alive()), c);
    // The human takes one of team 1's slots.
    assert_eq!(
        (walk.sim.ai_limit(0), walk.sim.ai_limit(1)),
        (c[0], c[1] - 1)
    );
    assert_eq!(
        walk.sim
            .units
            .iter()
            .filter(|u| u.is_player && u.alive)
            .count(),
        1
    );
    assert_eq!(walk.sim.battle.teams.map(|t| t.tickets()), d.tickets);
    // Issue #171: at Hard the humans' side (team 1 here) gets the map's
    // `HUMAN_SHIFT`, then the reinforcement percentage scales the pair.
    setup.difficulty = core::skill::Difficulty::Hard;
    setup.ticket_pct = 50;
    let hard = make_walk(&scene, &setup).unwrap();
    let shifted = game::conquest_defaults::human_tickets(
        "bf1_nab2",
        false,
        core::skill::Difficulty::Hard,
        d.tickets,
        [0, 1],
    );
    assert_ne!(shifted, d.tickets, "bf1_nab2 GCW has a Hard shift");
    assert_eq!(
        hard.sim.battle.teams.map(|t| t.tickets()),
        ui::population::tickets(shifted, 50)
    );
    setup.difficulty = Default::default();
    setup.ticket_pct = 100;
    let before = walk.sim.battle.teams.map(|t| t.tickets());
    // Team sizes scale by the percentage (capped at 32 a side).
    let pct = |p: u32| ui::population::team_counts(c, p);
    walk.set_team_size_percent(50);
    assert_eq!(walk.sim.battle.teams.map(|t| t.alive()), pct(50));
    assert_eq!(walk.sim.battle.teams.map(|t| t.tickets()), before);
    let pending: Vec<_> = walk
        .sim
        .units
        .iter()
        .enumerate()
        .filter(|(_, u)| !u.alive && u.respawn_at.is_some())
        .map(|(i, u)| (i, u.gen, u.respawn_at))
        .collect();
    walk.set_team_size_percent(100);
    assert_eq!(
        (walk.sim.ai_limit(0), walk.sim.ai_limit(1)),
        (c[0], c[1] - 1)
    );
    assert_eq!(
        walk.sim.battle.teams.map(|t| t.alive()),
        pct(50),
        "raising the cap must not bypass respawn waves"
    );
    walk.set_team_size_percent(150);
    assert_eq!(walk.sim.team_combatants, Some(pct(150)));
    for (i, gen, at) in pending {
        let u = &walk.sim.units[i];
        assert_eq!((u.gen, u.respawn_at), (gen, at));
        assert!(!u.alive);
    }
    assert_eq!(walk.sim.battle.teams.map(|t| t.tickets()), before);
    // The human changes side: his old team gets a bot in his slot.
    let roster = |w: &WalkSim, t: u8| {
        w.sim
            .units
            .iter()
            .filter(|u| !u.is_player && u.team == t && (u.alive || u.respawn_at.is_some()))
            .count() as u32
    };
    walk.step_tick(&[core::sim::PadState::default()]);
    assert_eq!(roster(&walk, 1), walk.sim.ai_limit(1));
    let p = walk.player.index as usize;
    walk.sim.units[p].team = 0;
    walk.sim.units[p].spec.team = 0;
    walk.step_tick(&[core::sim::PadState::default()]);
    assert_eq!(walk.sim.ai_limit(1), pct(150)[1]);
    assert_eq!(
        roster(&walk, 1),
        pct(150)[1],
        "the old team refills the human's slot"
    );
    // A plain map walk (no mission) takes no map defaults, even with a
    // percentage set: the scene folder's name must not start a conquest.
    setup.mission = None;
    setup.ai = Some(0);
    let walk = make_walk(&scene, &setup).unwrap();
    assert_eq!(walk.conquest_defaults, None);
    assert_eq!(walk.sim.team_combatants, None);
    assert_eq!(walk.sim.battle.teams.map(|t| t.tickets()), [250; 2]);
}

/// Session Options' Heroes row reaches the battle: Off installs no
/// hero (no class appended, no manager); On installs the session's rules.
#[test]
fn heroes_off_installs_nothing_and_on_carries_the_session_rules() {
    let assets = game::assets::baked_root();
    let path = assets.join("bf2_cor1");
    let missions = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"));
    if !path.join("manifest.ron").exists() || !missions.join("bf2_cor1_con_cw.ron").exists() {
        eprintln!("SKIP: no real BF2 bake or missions");
        return;
    }
    let mut scene = game::assets::load_scene(&path).unwrap();
    scene.apply_mode_layer("con");
    let mission = game::mission::MissionDef::load(&missions.join("bf2_cor1_con_cw.ron")).unwrap();
    let mut session = ui::shell::SessionOptions::default();
    let mut walks = Vec::new();
    for on in [false, true] {
        session.heroes = on;
        session.hero_unlock = 5;
        session.hero_unlock_val = 42;
        session.hero_respawn = -1;
        let setup = BattleSetup {
            team_size_pct: Some(100),
            teams: Some(mission.factions()),
            mission: Some(mission.clone()),
            heroes: game::heroes::rules(&session),
            ..BattleSetup::base(42, Default::default(), assets.join("classes"))
        };
        walks.push(make_walk(&scene, &setup).unwrap());
    }
    let (off, on) = (&walks[0], &walks[1]);
    assert!(off.sim.heroes.is_none(), "Off: no manager");
    assert_eq!(off.sim.hero_class(0), None);
    for t in 0..2 {
        assert_eq!(
            on.sim.classes[t].len(),
            off.sim.classes[t].len() + 1,
            "Off: no hero class"
        );
    }
    let rules = on.sim.heroes.as_ref().unwrap().rules;
    assert_eq!(rules.unlock, core::sim::heroes::HeroUnlock::Timer(42));
    assert_eq!(rules.respawn_ticks, None);
}

/// With no death camera (a held seat view) the native spawn map is
/// still the first menu after death, on the ground and in space.
#[test]
fn death_without_a_camera_shows_no_waiting_panel() {
    use core::sim::SpawnStage;
    let flat = core::heightfield::Heightfield {
        size: 2,
        unit: 4000.0,
        offset_x: 2000.0,
        offset_z: 2000.0,
        heights: vec![0.0; 4],
    };
    let feed = game::event_feed::EventFeed::default();
    let mut walk = WalkSim::new(1, glam::Vec3::ZERO, Some(flat));
    walk.sim.spawn_screens = true;
    walk.sim.spawn_stage = vec![SpawnStage::Accepted];
    walk.step_tick(&[core::sim::PadState::default()]);
    walk.sim
        .kill_environment(walk.player, core::sim::DeathCause::Suicide);
    walk.step_tick(&[core::sim::PadState::default()]);
    assert_eq!(walk.sim.spawn_stage[0], SpawnStage::Accepted);
    walk.death_cam = None;
    assert!(spawn_model(&walk, &feed).is_none());

    walk.sim
        .landing_regions
        .push(core::region::Region::sphere(glam::Vec3::ZERO, 10.0));
    assert!(walk.space_battle());
    assert!(spawn_model(&walk, &feed).is_none());
}

/// Playtest A7: no spawn panel over the death camera; the spawn map
/// comes when the timer runs out. A space map runs the same camera.
#[test]
fn no_spawn_panel_while_the_death_camera_runs() {
    use core::sim::SpawnStage;
    let flat = || core::heightfield::Heightfield {
        size: 2,
        unit: 4000.0,
        offset_x: 2000.0,
        offset_z: 2000.0,
        heights: vec![0.0; 4],
    };
    let feed = game::event_feed::EventFeed::default();
    for space in [false, true] {
        let mut walk = WalkSim::new(1, glam::Vec3::ZERO, Some(flat()));
        if space {
            // Only the space scripts add landing regions.
            let region = core::region::Region::sphere(glam::Vec3::ZERO, 10.0);
            walk.sim.landing_regions.push(region);
        }
        walk.sim.spawn_screens = true;
        walk.sim.spawn_stage = vec![SpawnStage::Accepted];
        walk.step_tick(&[core::sim::PadState::default()]);
        assert!(spawn_model(&walk, &feed).is_none(), "alive");
        walk.sim
            .kill_environment(walk.player, core::sim::DeathCause::Suicide);
        let mut ticks = 0;
        while walk.sim.spawn_stage[0] == SpawnStage::Accepted {
            walk.step_tick(&[core::sim::PadState::default()]);
            ticks += 1;
            assert!(ticks < 200, "the spawn map never opened");
            let model = spawn_model(&walk, &feed);
            assert_eq!(model.is_some(), spawn_screen_up(&walk), "tick {ticks}");
            if walk.sim.spawn_stage[0] == SpawnStage::Accepted {
                assert!(model.is_none(), "space {space} tick {ticks}");
                assert!(walk.death_cam.is_some(), "space {space} tick {ticks}");
            }
        }
        assert!(ticks >= 4 * core::TICK_HZ as usize, "{ticks} ticks");
        let screen = spawn_model(&walk, &feed).and_then(|m| m.screen);
        assert!(matches!(screen, Some(ui::spawn::SpawnScreen::Map)));
    }
}

/// Issue #182: with no post to spawn at, the spawn map gives way to the
/// teammate view after its hold (no spawn page, a "Watching" label), and
/// comes back when a post does.
#[test]
fn the_teammate_view_hides_the_spawn_map_until_a_post_is_back() {
    use core::sim::SpawnStage;
    let flat = core::heightfield::Heightfield {
        size: 2,
        unit: 4000.0,
        offset_x: 2000.0,
        offset_z: 2000.0,
        heights: vec![0.0; 4],
    };
    let mut feed = game::event_feed::EventFeed::default();
    let mut walk = WalkSim::new(1, glam::Vec3::ZERO, Some(flat));
    let mate = walk
        .sim
        .spawn(&core::unit::UnitSpec::trooper(
            0,
            glam::Vec3::new(5.0, 0.0, -5.0),
        ))
        .unwrap();
    walk.sim.spawn_screens = true;
    walk.sim.spawn_stage = vec![SpawnStage::Accepted];
    let idle = [core::sim::PadState::default()];
    walk.step_tick(&idle);
    walk.sim
        .kill_environment(walk.player, core::sim::DeathCause::Suicide);
    let mut ticks = 0;
    while walk.sim.spawn_stage[0] == SpawnStage::Accepted {
        walk.step_tick(&idle);
        ticks += 1;
        assert!(ticks < 300, "the spawn map never opened");
    }
    // The spawn map opens first; the view takes over after the hold.
    assert!(!walk.spectating());
    assert!(spawn_model(&walk, &feed).is_some());
    for _ in 0..(game::walk::SPECTATE_HOLD_TICKS + 1) {
        walk.step_tick(&idle);
    }
    assert!(walk.spectating());
    assert_eq!(walk.spectate_target(), Some(mate));
    assert!(
        spawn_model(&walk, &feed).is_none(),
        "no spawn page behind it"
    );
    let hud = hud_model(&walk, &mut feed, 16.0 / 9.0);
    assert!(hud.spawn.is_none());
    let label = hud.spectate.expect("the label");
    assert!(label.name.starts_with("Watching "), "{}", label.name);
    assert_eq!(label.hint, KEYBOARD_SPECTATE_HINT);
    // A post of his team's with a spawn node: the spawn map is back.
    let at = glam::Vec3::new(0.0, 0.0, 20.0);
    walk.sim.add_cp(
        core::cp::CpDef {
            name: "cp".into(),
            pos: at,
            capture: core::region::Region::sphere(at, 8.0),
            control: None,
            value_bleed: 1,
            value_atk: [1, 1],
            value_def: [1, 1],
            spawn_nodes: vec![(at + glam::Vec3::X * 4.0, 0.0)],
            capture_time: 10.0,
            neutralize_time: 10.0,
        },
        Some(0),
    );
    walk.step_tick(&idle);
    assert!(!walk.spectating());
    assert!(hud_model(&walk, &mut feed, 16.0 / 9.0).spectate.is_none());
    assert!(matches!(
        spawn_model(&walk, &feed).and_then(|m| m.screen),
        Some(ui::spawn::SpawnScreen::Map)
    ));
}
