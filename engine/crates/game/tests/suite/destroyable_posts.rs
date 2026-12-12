//! Issue #202: the destroyable posts of the four maps in a built Conquest
//! battle. Each post is linked to its building; killing the building through
//! the sim's own path takes the post out of spawning and the bleed total,
//! raises `PostDestroyed`, clears Hoth's `CP2_Death` with no killer, and a
//! rebuild to full brings the post back.
use super::walker_battle;
use core::sim::{DeathCause, Event, PadState};
use core::unit::{SpawnPost, UnitSpec};

fn live_bleed(sim: &core::sim::Sim) -> i32 {
    sim.cps
        .iter()
        .filter(|c| !c.killed)
        .map(|c| c.def.value_bleed)
        .sum()
}

fn check(map: &str, mission: &str, posts: &[&str], kill_region: bool) {
    let root = game::assets::baked_root();
    if !root.join(map).join("manifest.ron").exists() {
        eprintln!("{map} not baked: skipped");
        return;
    }
    let (mut w, _) = walker_battle::battle_with_destroyables(&root, map, mission).unwrap();
    for name in posts {
        let ci = w
            .sim
            .cps
            .iter()
            .position(|c| c.destroyable && c.def.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("{map}: no destroyable post {name}"));
        let si = w.sim.cps[ci].station.expect("linked to its building");
        let owner = w.sim.cps[ci].owner.expect("owned");
        let value = w.sim.cps[ci].def.value_bleed;
        assert!(
            w.sim.cps[ci].spawnable_by(owner),
            "{map} {name} spawns its owner"
        );
        assert!(w
            .sim
            .player_spawn_posts(owner)
            .iter()
            .any(|(p, _)| *p == SpawnPost::Post(ci as u16)));
        let total = live_bleed(&w.sim);
        // Two soldiers, one of each side, inside the kill region.
        let mut inside = Vec::new();
        if kill_region {
            let r = w.sim.cps[ci].kill_region.expect("Hoth's CP2_Death");
            for team in [0u8, 1] {
                let h = w.sim.spawn(&UnitSpec::trooper(team, r.center)).unwrap();
                inside.push(h);
            }
        }
        let tickets = [
            w.sim.battle.teams[0].tickets(),
            w.sim.battle.teams[1].tickets(),
        ];
        w.sim.kill_station(si, None);
        assert!(w.sim.cps[ci].killed, "{map} {name}");
        assert!(w.sim.events.iter().any(|e| matches!(
            e,
            Event::PostDestroyed { cp, owner: Some(o), killer: None } if *cp == ci as u32 && *o == owner
        )));
        assert!(!w.sim.cps[ci].spawnable_by(owner));
        assert!(!w
            .sim
            .player_spawn_posts(owner)
            .iter()
            .any(|(p, _)| *p == SpawnPost::Post(ci as u16)));
        assert_eq!(
            live_bleed(&w.sim),
            total - value,
            "{map} {name}: bleed total"
        );
        if kill_region {
            for h in &inside {
                assert!(
                    !w.sim.units[h.index as usize].alive,
                    "{map}: dies in CP2_Death"
                );
            }
            let region_deaths = w
                .sim
                .events
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        Event::EnvDeath {
                            cause: DeathCause::DeathRegion,
                            ..
                        }
                    )
                })
                .count();
            assert!(region_deaths >= 2);
            assert_eq!(w.sim.battle.teams[0].tickets(), tickets[0] - 1);
            assert_eq!(w.sim.battle.teams[1].tickets(), tickets[1] - 1);
        }
        for _ in 0..30 {
            w.step_tick(&[PadState::default()]);
        }
        assert!(w.sim.cps[ci].killed, "no regrowth");
        let max = w.sim.stations[usize::from(si)].health.max;
        w.sim.repair_station_by(si, max, None);
        assert!(!w.sim.cps[ci].killed, "{map} {name}: rebuilt");
        assert!(w
            .sim
            .events
            .iter()
            .any(|e| matches!(e, Event::PostRebuilt { cp, .. } if *cp == ci as u32)));
        assert!(w.sim.cps[ci].spawnable_by(owner));
        assert_eq!(live_bleed(&w.sim), total);
    }
}

#[test]
fn bf1_hoth_shield_generator() {
    check("bf1_hot1", "bf1_hot1_con", &["shield"], true);
}

#[test]
fn bf2_hoth_shield_generator() {
    check("bf2_hot1", "bf2_hot1_con", &["shield"], true);
}

#[test]
fn bf1_endor_bunker_panel() {
    check("bf1_end1", "bf1_end1_con", &["cp1"], false);
}

#[test]
fn bf1_geonosis_techno_unions_and_forward_centre() {
    // The Republic's forward centre (cp2) is baked from SIDE/REP.LVL (the
    // mission loads it by name): a post that spawns, falls and is rebuilt
    // like the techno unions. A bake made before issue #202's side pull has
    // no model for it and fails here: regenerate the bf1_geo1 bake.
    check(
        "bf1_geo1",
        "bf1_geo1_con",
        &["cp2", "cp3", "cp5", "cp7"],
        false,
    );
    // The fallback stays: a building with no model (sphere radius 0) is
    // retired (killed, hidden, no one's spawn) but still linked, so the
    // minimap draws no station icon for it.
    let root = game::assets::baked_root();
    if !root.join("bf1_geo1").join("manifest.ron").exists() {
        return;
    }
    let (mut w, scene) =
        walker_battle::battle_with_destroyables(&root, "bf1_geo1", "bf1_geo1_con").unwrap();
    let ci = w
        .sim
        .cps
        .iter()
        .position(|c| c.destroyable && c.def.name.eq_ignore_ascii_case("cp2"))
        .expect("cp2 admitted");
    let si = w.sim.cps[ci].station.expect("linked to its building");
    assert!(!w.sim.cps[ci].killed && w.sim.stations[usize::from(si)].sphere_radius > 0.0);
    let mission =
        game::mission::MissionDef::load(&root.parent().unwrap().join("missions/bf1_geo1_con.ron"))
            .unwrap();
    let db = game::vehicle_pads::post_class_db(
        &scene.manifest,
        &scene.dir,
        &root.join("classes"),
        &mission.factions(),
    )
    .unwrap();
    let mut layout = game::layout::MapLayout::from_manifest(&scene.manifest);
    layout.admit_destroyable_posts(&scene.manifest, &db);
    w.sim.stations[usize::from(si)].sphere_radius = 0.0;
    w.link_destroyable_posts(&layout);
    let cp2 = &w.sim.cps[ci];
    assert!(cp2.killed && !cp2.visible);
    assert_eq!(cp2.station, Some(si));
    assert!(!w.sim.stations[usize::from(si)].destroyed);
    assert!(!cp2.spawnable_by(0) && !cp2.spawnable_by(1));
}

/// Packet 2: each destroyable post's Info and Lost lines, per listener, in the map's
/// loaded banks: whether the bank has a take and the `PlayInterval` it authors. The BF1
/// maps' lines are there with a 90 s interval; BF2 Hoth's names (BF1's, carried by the
/// world file) are printed as found, and a missing one is silence, not a failure.
fn lines_in_banks(map: &str, mission: &str, must: bool) {
    let root = game::assets::baked_root();
    if !root.join(map).join("manifest.ron").exists() {
        eprintln!("{map} not baked: skipped");
        return;
    }
    let (w, _) = walker_battle::battle_with_destroyables(&root, map, mission).unwrap();
    let m = game::mission::MissionDef::load(
        &root
            .parent()
            .unwrap()
            .join(format!("missions/{mission}.ron")),
    )
    .unwrap();
    let Some(sl) = game::sounds::SoundLib::load_for(&root.join(map), &m) else {
        eprintln!("{map}: no sound bank: skipped");
        return;
    };
    let voice = w.voice.as_ref().expect("the battle's commander");
    let mut seen = 0;
    for (ci, cp) in w.sim.cps.iter().enumerate() {
        if !cp.destroyable {
            continue;
        }
        for (_, _, event, name) in voice.post_lines()[ci].iter() {
            let has = sl.has(name) && sl.take_path(name, 0).is_some();
            let interval = sl.play_interval(name);
            eprintln!(
                "{map} {} {event:?} {name}: take {has} interval {interval:?}",
                cp.def.name
            );
            if must {
                assert!(has, "{map}: {name} has a take");
                if event == core::announcer::PostEvent::Info {
                    assert_eq!(interval, Some(90.0), "{map}: {name}");
                }
            }
            seen += 1;
        }
    }
    assert!(seen > 0, "{map}: the posts carry lines");
}

#[test]
fn destroyable_lines_resolve_in_the_bf1_banks() {
    lines_in_banks("bf1_hot1", "bf1_hot1_con", true);
    lines_in_banks("bf1_end1", "bf1_end1_con", true);
    lines_in_banks("bf1_geo1", "bf1_geo1_con", true);
}

#[test]
fn bf2_hoth_shield_lines_as_the_bf2_banks_have_them() {
    lines_in_banks("bf2_hot1", "bf2_hot1_con", false);
}

/// Packet 2: the spawn screen's objective for each side of the four maps, out of the
/// mission's lines and BF1's table.
#[test]
fn the_spawn_screen_states_the_destroyable_objective() {
    let root = game::assets::baked_root();
    for (map, mission, want) in [
        (
            "bf1_hot1",
            "bf1_hot1_con",
            [
                "DESTROY THE SHIELD GENERATOR",
                "PROTECT THE SHIELD GENERATOR",
            ],
        ),
        (
            "bf2_hot1",
            "bf2_hot1_con",
            [
                "DESTROY THE SHIELD GENERATOR",
                "PROTECT THE SHIELD GENERATOR",
            ],
        ),
        (
            "bf1_end1",
            "bf1_end1_con",
            ["PROTECT THE SHIELD BUNKER", "DESTROY THE SHIELD BUNKER"],
        ),
        (
            "bf1_geo1",
            "bf1_geo1_con",
            ["DESTROY THE TRANSPORTS", "PROTECT THE TRANSPORTS"],
        ),
    ] {
        if !root.join(map).join("manifest.ron").exists() {
            eprintln!("{map} not baked: skipped");
            continue;
        }
        let (mut w, scene) = walker_battle::battle_with_destroyables(&root, map, mission).unwrap();
        let m = game::mission::MissionDef::load(
            &root
                .parent()
                .unwrap()
                .join(format!("missions/{mission}.ron")),
        )
        .unwrap();
        assert!(
            !m.objectives.is_empty(),
            "{map}: the mission names its objectives"
        );
        w.objectives = m.objectives.clone();
        let feed = game::event_feed::EventFeed::for_walk(&root, &scene.manifest.source_game, &w);
        for team in 0..2u8 {
            let text = feed.conquest_objective(team).unwrap_or_default();
            eprintln!(
                "{map} team {team} ({}): {text}",
                w.teams[usize::from(team)].faction
            );
            let faction = w.teams[usize::from(team)].faction.as_str();
            let mine = if matches!(faction, "imp" | "rep") {
                want[0]
            } else {
                want[1]
            };
            assert!(text.contains(mine), "{map} {faction}: {text}");
        }
    }
}
