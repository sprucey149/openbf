// Issue #202 packet 3: the BF2 scripted destroyables through the battle
// setup the game uses. Each mission's kill and respawn handlers (generated
// from its script by gen_missions.py) open or close the paths, barriers,
// animations and death regions the script names, and an engineer's rebuild
// to full health puts them back.
use super::*;
use core::sim::PadState;

fn crate_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The battle of `map`'s `mission` file, or None (with a SKIP line) when the
/// bake or the generated mission is absent.
fn walk_for(map: &str, mission: &str, mode: &str) -> Option<WalkSim> {
    let root = crate_dir().join("../../assets_baked");
    let path = crate_dir().join(format!("../../missions/{mission}.ron"));
    if !root.join(map).join("manifest.ron").exists() || !path.exists() {
        eprintln!("SKIP {map}: no bake or no {}", path.display());
        return None;
    }
    let mission = game::mission::MissionDef::load(&path).unwrap();
    let (scene, _) = game::assets::load_battle_scene(&root.join(map), mode).unwrap();
    let setup = BattleSetup {
        seed: 42,
        difficulty: Default::default(),
        spawn: (0.0, 0.0),
        spawn_set: false,
        targets: false,
        ai: Some(0),
        ai_cap: None,
        team_size_pct: None,
        xl: false,
        tickets: 250,
        tickets_set: false,
        ticket_pct: 100,
        time_limit: 0,
        score_limit: 180,
        gc: None,
        space_score_limit: core::sim::DEFAULT_SCORE_LIMIT,
        cheats: Default::default(),
        teams: Some(mission.factions()),
        classes_dir: root.join("classes"),
        mission: Some(mission),
        vehicle: None,
        mission_file: None,
        player_team: 0,
        heroes: Some(core::sim::heroes::HeroRules::default()),
        dlc_heroes: false,
        netplay_rows: false,
        opening_humans: [0; 2],
    };
    Some(make_walk(&scene, &setup).unwrap())
}

/// Every station standing for a manifest instance named `name`. A label is
/// not a name: Death Star's `panel-tak2` carries the label `Panel-Tak`, but
/// `OnObjectKillName("Panel-Tak")` hooks only the object of that name.
fn stations(walk: &WalkSim, map: &str, mode: &str, name: &str) -> Vec<u16> {
    let root = crate_dir().join("../../assets_baked");
    let (scene, _) = game::assets::load_battle_scene(&root.join(map), mode).unwrap();
    let named: Vec<u32> = scene
        .manifest
        .instances
        .iter()
        .enumerate()
        .filter(|(_, i)| i.name.eq_ignore_ascii_case(name))
        .map(|(k, _)| k as u32)
        .collect();
    let out: Vec<u16> = walk
        .sim
        .stations
        .iter()
        .enumerate()
        .filter(|(_, s)| s.instance.is_some_and(|i| named.contains(&i)))
        .map(|(k, _)| k as u16)
        .collect();
    assert!(!out.is_empty(), "{name} is no station on {map}");
    out
}

fn step(walk: &mut WalkSim) {
    walk.step_tick(&[PadState::default()]);
}

fn blocked(walk: &WalkSim) -> u32 {
    walk.sim.nav.as_ref().unwrap().blocked_groups()
}

/// Whether every barrier named `name` is enabled (None: no such barrier).
fn barrier(walk: &WalkSim, name: &str) -> Option<bool> {
    let nav = walk.sim.nav.as_ref().unwrap();
    let h = game::classdb::fnv1a_lowercase(name);
    let mut found = None;
    for (b, &n) in nav.barriers.iter().zip(&nav.barrier_names) {
        if n == h {
            found = Some(found.unwrap_or(true) && b.enabled);
        }
    }
    found
}

/// Kill `si`, step and check the dead state; then rebuild it to full, step,
/// and check the blocked mask is back.
fn kill_and_rebuild(walk: &mut WalkSim, si: u16, check_dead: impl Fn(&WalkSim)) {
    kill_and_rebuild_to(walk, si, check_dead, None);
}

/// [`kill_and_rebuild`], with the mask the rebuild leaves when it is not the
/// one before the kill.
fn kill_and_rebuild_to(
    walk: &mut WalkSim,
    si: u16,
    check_dead: impl Fn(&WalkSim),
    after: Option<u32>,
) {
    let before = blocked(walk);
    walk.sim.kill_station(si, None);
    step(walk);
    assert!(walk.sim.stations[usize::from(si)].destroyed);
    check_dead(walk);
    let max = walk.sim.stations[usize::from(si)].health.max;
    walk.sim.repair_station(si, max);
    step(walk);
    assert!(!walk.sim.stations[usize::from(si)].destroyed, "rebuilt");
    assert_eq!(
        blocked(walk),
        after.unwrap_or(before),
        "the rebuild's paths"
    );
}

/// Kashyyyk Docks: each wooden wall stands at the script's 15,000; its kill
/// opens its arc group and its barrier and sets 1,800 as the rebuild target;
/// the rebuild closes both and restores 15,000. Conquest and Hunt alike.
#[test]
fn kashyyyk_wooden_walls_open_and_close_their_paths() {
    for (mission, mode) in [
        ("bf2_kas2_con", "con"),
        ("bf2_kas2_con_cw", "con"),
        ("bf2_kas2_hunt", "hunt"),
    ] {
        let Some(mut walk) = walk_for("bf2_kas2", mission, mode) else {
            return;
        };
        assert!(
            walk.world_events.is_some(),
            "{mission}: the walls' handlers"
        );
        step(&mut walk);
        for wall in ["woodl", "woodc", "woodr"] {
            let si = stations(&walk, "bf2_kas2", mode, wall)[0];
            let s = &walk.sim.stations[usize::from(si)];
            assert_eq!((s.health.max, s.health.cur), (15000.0, 15000.0), "{wall}");
            assert_eq!(barrier(&walk, wall), Some(true), "{mission} {wall} barrier");
            let before = blocked(&walk);
            kill_and_rebuild(&mut walk, si, |walk| {
                assert_ne!(blocked(walk), before, "{mission} {wall}: its arcs open");
                assert_eq!(barrier(walk, wall), Some(false), "{wall} barrier off");
                assert_eq!(walk.sim.stations[usize::from(si)].health.max, 1800.0);
            });
            assert_eq!(barrier(&walk, wall), Some(true));
            let s = &walk.sim.stations[usize::from(si)];
            assert_eq!((s.health.max, s.health.cur), (15000.0, 15000.0), "{wall}");
        }
        // The gate panel (claude/vo-modes) opens the seawall the same way.
        let panel = stations(&walk, "bf2_kas2", mode, "gatepanel")[0];
        let before = blocked(&walk);
        kill_and_rebuild(&mut walk, panel, |walk| {
            assert_ne!(blocked(walk), before, "the seawall opens");
            assert_eq!(barrier(walk, "seawalldoor1"), Some(false));
        });
    }
}

/// Kashyyyk Docks, Clone Wars: the script's AddAIGoal calls. The Republic
/// defends the gate panel (30) and the walls (10 each), the CIS destroys
/// them, both beside ObjectiveConquest's Conquest 100; the Wookiees
/// (Lua team 3) fight as a Deathmatch goal. The Galactic Civil War script
/// gives no such goals and its bots stay with the commander.
#[test]
fn kashyyyk_clone_wars_bots_get_the_scripts_destroy_and_defend_goals() {
    use core::goals::{GoalKind, GoalTarget};
    let Some(mut walk) = walk_for("bf2_kas2", "bf2_kas2_con_cw", "con") else {
        return;
    };
    step(&mut walk);
    let goals: Vec<_> = walk.sim.ai_goals.slots.iter().flatten().copied().collect();
    let panel = stations(&walk, "bf2_kas2", "con", "gatepanel")[0];
    let woodl = stations(&walk, "bf2_kas2", "con", "woodl")[0];
    let has = |team, kind, weight, target| {
        goals
            .iter()
            .any(|g| g.team == team && g.kind == kind && g.weight == weight && g.target == target)
    };
    assert!(has(0, GoalKind::Conquest, 100.0, None));
    assert!(has(1, GoalKind::Conquest, 100.0, None));
    assert!(has(
        0,
        GoalKind::Defend,
        30.0,
        Some(GoalTarget::Station(panel))
    ));
    assert!(has(
        1,
        GoalKind::Destroy,
        30.0,
        Some(GoalTarget::Station(panel))
    ));
    assert!(has(
        1,
        GoalKind::Destroy,
        10.0,
        Some(GoalTarget::Station(woodl))
    ));
    assert!(has(
        0,
        GoalKind::Defend,
        10.0,
        Some(GoalTarget::Station(woodl))
    ));
    assert!(has(2, GoalKind::Deathmatch, 100.0, None));
    assert_eq!(goals.len(), 11);
    let Some(mut gcw) = walk_for("bf2_kas2", "bf2_kas2_con", "con") else {
        return;
    };
    step(&mut gcw);
    assert!(gcw.sim.ai_goals.idle(), "no goals in the GCW round");
}

/// Death Star: the chasm and Tak bridge panels retract their bridge, block
/// its arcs and raise its barrier when they fall, and reverse it when
/// rebuilt; the compactor grate opens the compactor's arcs.
#[test]
fn death_star_panels_retract_their_bridges_and_the_grate_opens_the_compactor() {
    for mission in ["bf2_dea1_con", "bf2_dea1_con_cw"] {
        let Some(mut walk) = walk_for("bf2_dea1", mission, "con") else {
            return;
        };
        assert!(walk.world_events.is_some(), "{mission}: the handlers");
        step(&mut walk);
        for (panel, bar) in [
            ("Panel-Chasm", "BridgeBarrier"),
            ("Panel-Tak", "Barrier222"),
        ] {
            assert_eq!(barrier(&walk, bar), Some(false), "{bar} starts open");
            for si in stations(&walk, "bf2_dea1", "con", panel) {
                let before = blocked(&walk);
                // Connection122 shares plnp group 0 with the compactor, which
                // the script blocks at the start: the kill finds the group
                // blocked already, and the rebuild's unblock opens the whole
                // group (the compactor's arcs too), as the group mask works
                // on the disc. Connection128 has a group of its own.
                let chasm = panel == "Panel-Chasm";
                kill_and_rebuild_to(
                    &mut walk,
                    si,
                    |walk| {
                        if chasm {
                            assert_eq!(blocked(walk) & 1, 1, "{panel}: group 0 blocked");
                        } else {
                            assert_ne!(blocked(walk), before, "{panel}: its bridge's arcs close");
                        }
                        assert_eq!(barrier(walk, bar), Some(true), "{bar} up");
                    },
                    chasm.then_some(before & !1),
                );
                assert_eq!(barrier(&walk, bar), Some(false));
            }
        }
        // The grate's kill unblocks the compactor (group 0, open since the
        // chasm panel's rebuild above): block it again first.
        walk.sim
            .nav
            .as_mut()
            .unwrap()
            .block_arcs(&[game::classdb::fnv1a_lowercase("compactor")], true);
        let grate = stations(&walk, "bf2_dea1", "con", "grate01")[0];
        let before = blocked(&walk);
        walk.sim.kill_station(grate, None);
        step(&mut walk);
        assert_ne!(blocked(&walk), before, "the compactor opens");
        assert_eq!(
            blocked(&walk) & 1,
            0,
            "group 0 (compactor, Connection122) open"
        );
    }
}

/// Mustafar: the bridge console drops the lava bridge, blocks its two arcs
/// and raises its barrier; the rebuild raises it again. The conquest world
/// loads the design layer the console stands in.
#[test]
fn mustafar_console_drops_and_raises_the_lava_bridge() {
    for mission in ["bf2_mus1_con", "bf2_mus1_con_cw"] {
        let Some(mut walk) = walk_for("bf2_mus1", mission, "con") else {
            return;
        };
        assert!(
            walk.world_events.is_some(),
            "{mission}: the console's handlers"
        );
        step(&mut walk);
        assert_eq!(barrier(&walk, "Bridge"), Some(false));
        let si = stations(&walk, "bf2_mus1", "con", "DingDong")[0];
        let before = blocked(&walk);
        kill_and_rebuild(&mut walk, si, |walk| {
            assert_ne!(blocked(walk), before, "the bridge's arcs close");
            assert_eq!(barrier(walk, "Bridge"), Some(true));
        });
        assert_eq!(barrier(&walk, "Bridge"), Some(false));
    }
}

/// Tantive IV: the turbine console's kill stops the turbine, opens its arc
/// and removes the `turbinedeath` death region; the rebuild restores all
/// three. The region change is hashed from then on.
#[test]
fn tantive_turbine_console_switches_the_turbine_and_its_death_region() {
    for mission in ["bf2_tan1_con", "bf2_tan1_con_cw"] {
        let Some(mut walk) = walk_for("bf2_tan1", mission, "con") else {
            return;
        };
        assert!(
            walk.world_events.is_some(),
            "{mission}: the console's handlers"
        );
        step(&mut walk);
        let regions = walk.sim.death_regions.clone();
        assert!(!walk.sim.death_regions_changed);
        let si = stations(&walk, "bf2_tan1", "con", "turbineconsole")[0];
        let before = blocked(&walk);
        // Same tick, only the regions differ: while the flag is clear the
        // list is no part of the hash (a round with no toggle hashes as on
        // main); once set, it is.
        let hash = walk.sim.hash();
        let mut probe = walk.sim.clone();
        probe.death_regions.pop();
        assert_eq!(probe.hash(), hash, "unchanged regions stay unhashed");
        probe.death_regions_changed = true;
        assert_ne!(probe.hash(), hash, "the flag brings the regions in");
        kill_and_rebuild(&mut walk, si, |walk| {
            assert_ne!(blocked(walk), before, "the turbine's arc opens");
            assert!(walk.sim.death_regions_changed);
            assert!(
                walk.sim.death_regions.len() < regions.len(),
                "turbinedeath removed"
            );
            let mut probe = walk.sim.clone();
            probe.death_regions.push(regions[0]);
            assert_ne!(probe.hash(), walk.sim.hash(), "toggled regions hashed");
        });
        let mut probe = walk.sim.clone();
        probe.death_regions.pop();
        assert_ne!(probe.hash(), walk.sim.hash(), "the rebuilt list hashed");
        let mut now = walk.sim.death_regions.clone();
        let mut was = regions.clone();
        let key = |r: &core::region::Region| r.center.to_array().map(f32::to_bits);
        now.sort_by_key(key);
        was.sort_by_key(key);
        now.dedup();
        was.dedup();
        assert_eq!(now, was, "turbinedeath back");
    }
}

/// Polis Massa: the airlock console its script names is no object of the
/// loaded conquest world, so no event runtime is installed and the round
/// is the one it was before.
#[test]
fn polis_massa_airlock_handlers_find_no_object_and_install_nothing() {
    for mission in ["bf2_pol1_con", "bf2_pol1_con_cw"] {
        let Some(walk) = walk_for("bf2_pol1", mission, "con") else {
            return;
        };
        assert!(walk.world_events.is_none(), "{mission}");
    }
}

/// Card GCTF with issue #202: a CTF mission whose script shares objects with
/// Conquest gets the same handlers alongside its flags (Kashyyyk's gate and
/// walls in 2-flag CTF; Death Star's panels and grate in 1-flag), and dea1's
/// timed compactor goes through the hashed death-region path: no region is
/// hashed until it first switches on, and from then on the list is.
#[test]
fn ctf_missions_carry_the_world_events_and_hash_the_compactor() {
    for (map, mission, mode, object) in [
        ("bf2_kas2", "bf2_kas2_ctf_cw", "ctf", "woodl"),
        ("bf2_dea1", "bf2_dea1_1flag", "1flag", "Panel-Chasm"),
    ] {
        let Some(mut walk) = walk_for(map, mission, mode) else {
            return;
        };
        assert!(walk.sim.ctf.is_some(), "{mission}: the flags");
        let events = walk.world_events.as_ref().expect("the handlers");
        assert!(
            events
                .watched_stations()
                .any(|(_, n)| n.eq_ignore_ascii_case(object)),
            "{mission}: {object} watched"
        );
        step(&mut walk);
        if map != "bf2_dea1" {
            continue;
        }
        let timed = walk.sim.timed_death_regions.clone();
        assert_eq!(timed.len(), 1, "the compactor timer");
        assert!(!walk.sim.death_regions_changed, "off for its first 7 s");
        while !timed[0].on_at(walk.sim.tick) {
            step(&mut walk);
        }
        step(&mut walk);
        assert!(walk.sim.death_regions_changed, "the switch is hashed");
        assert!(walk.sim.death_regions.contains(&timed[0].region));
        let mut probe = walk.sim.clone();
        probe.death_regions.retain(|r| *r != timed[0].region);
        assert_ne!(probe.hash(), walk.sim.hash(), "the compactor in the hash");
    }
}
