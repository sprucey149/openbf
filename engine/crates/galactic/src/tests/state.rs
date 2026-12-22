use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use manifest::galactic::MapRef;

use crate::{
    is_baked, load_galaxy_def, new_game, Approach, BattleKind, CustomSetup, Galaxy, GcDifficulty,
    GcSetup, GcSetupKind, LayoutKind, ModStamp, PendingBattle, SiteOwner, VictoryRule,
};

use super::{all_maps, baked_galaxy_path, synthetic_def};

#[test]
fn galaxy_drops_missing_maps_and_empty_bodies() {
    let def = synthetic_def();
    let mut maps = all_maps(&def);
    // Remove both Bespin maps -> Bespin body should be dropped cleanly.
    maps.remove(&MapRef {
        game: "bf1".into(),
        code: "bes1".into(),
    });
    maps.remove(&MapRef {
        game: "bf1".into(),
        code: "bes2".into(),
    });
    let g = Galaxy::build(&def, "gcw", &maps).expect("build");
    assert!(!g.bodies.contains_key("bes"));
    assert!(g.lanes.iter().all(|(a, b)| a != "bes" && b != "bes"));
    assert!(g.bodies.contains_key("hot"));
}

#[test]
fn dormancy_marks_missing_sites_and_wakes_on_return() {
    let def = synthetic_def();
    let maps = all_maps(&def);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Hard,
        seed: 42,
        mods: vec![ModStamp {
            id: "test_mod".into(),
            version: "1.0".into(),
        }],
        era_mod: None,
        splitscreen: false,
    };
    let mut state = new_game(&def, &maps, setup, "test").expect("new_game");
    assert_eq!(state.setup.difficulty, GcDifficulty::Hard);
    assert_eq!(state.setup.mods.len(), 1);
    assert!(!state.sites["bf1.bes1"].dormant);

    // Put a pending battle on bf1.bes1 with a played card and moved fleet.
    state.sides[0].cards[0] = None;
    state.set_fleet("bes", 0, true);
    state.pending = Some(PendingBattle {
        kind: BattleKind::Ground,
        body: "bes".into(),
        site: Some("bf1.bes1".into()),
        attacker: 0,
        approach: Approach::Fleet,
        map: MapRef {
            game: "bf1".into(),
            code: "bes1".into(),
        },
        sky_world: "spa".into(),
        mission_seed: 99,
        cards: [Some("adrenaline".into()), None],
        then_ground: None,
        origin_body: Some("hot".into()),
    });

    let mut reduced = maps.clone();
    reduced.remove(&MapRef {
        game: "bf1".into(),
        code: "bes1".into(),
    });
    state.sync_installed_maps(&reduced);
    assert!(state.sites["bf1.bes1"].dormant);
    assert!(!state.sites["bf1.bes2"].dormant);
    assert!(state.pending.is_none());
    assert_eq!(state.sides[0].cards[0].as_deref(), Some("adrenaline"));
    assert!(state.has_fleet("hot", 0));

    // Reinstall -> wakes up with owner preserved.
    let prev_owner = state.sites["bf1.bes1"].owner;
    state.sync_installed_maps(&maps);
    assert!(!state.sites["bf1.bes1"].dormant);
    assert_eq!(state.sites["bf1.bes1"].owner, prev_owner);
}

#[test]
fn custom_setup_fixed_and_random_no_starting_fleets() {
    let def = synthetic_def();
    let maps = all_maps(&def);
    for layout in [LayoutKind::Fixed, LayoutKind::Random] {
        let setup = GcSetup {
            kind: GcSetupKind::Custom(CustomSetup {
                era: "gcw".into(),
                layout,
                victory: VictoryRule::TurnLimit(10),
                include_mod_sites: false,
            }),
            victory: VictoryRule::TurnLimit(10),
            difficulty: GcDifficulty::Normal,
            seed: 7,
            mods: Vec::new(),
            era_mod: None,
            splitscreen: false,
        };
        let state = new_game(&def, &maps, setup, "test").expect("custom new_game");
        assert!(state.fleets.is_empty());
        assert_eq!(state.sites["bf2.hot1"].owner, SiteOwner::Side(0));
        assert_eq!(state.sites["bf2.end1"].owner, SiteOwner::Side(1));
    }
}

/// A Random custom start, in both eras and under every rule: each side holds
/// its own base, can build a fleet at once, and the war comes to an end.
#[test]
fn a_random_custom_start_is_playable_in_both_eras() {
    use crate::{ai_turn, apply_outcome, can_build_fleet, GcOutcome};
    let path = baked_galaxy_path();
    if !path.exists() {
        eprintln!("skipped: no baked galaxy");
        return;
    }
    let def = load_galaxy_def(&path).expect("baked galaxy.ron");
    let all = all_maps(&def);
    // Both games, or BF2 alone (Galactic Conquest needs BF2's galaxy).
    let bf2 = all.iter().filter(|m| m.game == "bf2").cloned().collect();
    let installs: [BTreeSet<MapRef>; 2] = [all, bf2];
    let rules = [
        VictoryRule::TotalConquest,
        VictoryRule::TurnLimit(10),
        VictoryRule::CreditLimit(400),
        VictoryRule::BaseConquest,
    ];
    for era in ["cw", "gcw"] {
        for (n, maps) in installs.iter().enumerate() {
            let mut layouts = BTreeSet::new();
            for (seed, victory) in (0..4u64).flat_map(|s| rules.map(|v| (s, v))) {
                let setup = GcSetup {
                    kind: GcSetupKind::Custom(CustomSetup {
                        era: era.into(),
                        layout: LayoutKind::Random,
                        victory,
                        include_mod_sites: false,
                    }),
                    victory,
                    difficulty: GcDifficulty::Normal,
                    seed,
                    mods: Vec::new(),
                    era_mod: None,
                    splitscreen: false,
                };
                let at = format!("{era} install {n} seed {seed} {victory:?}");
                let mut state = new_game(&def, maps, setup, "test").expect(&at);
                layouts.insert(format!("{:?}", state.sites));
                for side in 0..2 {
                    if let Some(base) = state.galaxy.base_site_for_side(side) {
                        assert_eq!(state.sites[base].owner, SiteOwner::Side(side), "{at}");
                    }
                    assert!(
                        (state.galaxy.bodies.keys())
                            .any(|b| can_build_fleet(&state, side, b).is_ok()),
                        "{at}: side {side} cannot build"
                    );
                }
                let mut turns = 0;
                while state.winner.is_none() {
                    turns += 1;
                    assert!(turns < 5000, "{at}: never ends");
                    ai_turn(&mut state).expect(&at);
                    while state.pending.is_some() {
                        let winner = usize::from(state.rng.next_u32() % 100 >= 62) as u8;
                        apply_outcome(&mut state, GcOutcome { winner }).expect(&at);
                    }
                }
                assert!(!state.log.is_empty(), "{at}: won without a battle");
            }
            assert!(layouts.len() > 1, "{era} install {n}: one layout only");
        }
    }
}

#[test]
fn load_galaxy_def_refuses_missing_or_corrupt_without_panicking() {
    assert!(load_galaxy_def(Path::new("/nonexistent/galaxy.ron")).is_err());

    let dir = std::env::temp_dir().join("openbf_gc_test_bad_def");
    let _ = std::fs::create_dir_all(&dir);
    let bad = dir.join("bad.ron");
    std::fs::write(&bad, "not valid ron {{{").unwrap();
    assert!(load_galaxy_def(&bad).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_packed_builds_galaxy_is_read_through_pak() {
    // A packed build has no baked files on disk: `pak` serves them. An override
    // layer stands in for the archive here.
    let dir = std::env::temp_dir().join(format!("openbf_gc_pak_{}", std::process::id()));
    let assets = dir.join("assets_baked");
    std::fs::create_dir_all(&assets).unwrap();
    let galaxy = dir.join("galaxy.ron");
    let scene = dir.join("manifest.ron");
    std::fs::write(&galaxy, ron::to_string(&synthetic_def()).unwrap()).unwrap();
    std::fs::write(&scene, "()").unwrap();
    assert!(!is_baked(&assets));

    pak::mount(&assets, "gc_pak_test");
    pak::overlay::set_overlays(vec![pak::overlay::OverlayLayer {
        id: "gc_pak_test".into(),
        mount_name: "gc_pak_test".into(),
        rule: pak::overlay::OverlayRule::Overrides {
            entries: BTreeMap::from([
                ("galactic/galaxy.ron".into(), Some(galaxy)),
                ("bf2_gal1/manifest.ron".into(), Some(scene)),
            ]),
            scope: None,
        },
    }]);
    let found = is_baked(&assets);
    let def = load_galaxy_def(&assets.join("galactic/galaxy.ron"));
    pak::overlay::clear_overlays();
    std::fs::remove_dir_all(&dir).unwrap();

    assert!(found);
    assert_eq!(def.expect("read through pak").scene, synthetic_def().scene);
}

#[test]
fn no_serde_default_or_hashmap_in_galactic_crate() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    fn visit(dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                if path.file_name().and_then(|n| n.to_str()) == Some("state.rs")
                    && path
                        .parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        == Some("tests")
                {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (lineno, line) in text.lines().enumerate() {
                    let code = line.split("//").next().unwrap_or("");
                    assert!(
                        !code.contains("serde(default"),
                        "{}:{} must not contain serde(default)",
                        path.display(),
                        lineno + 1
                    );
                    assert!(
                        !code.contains("HashMap"),
                        "{}:{} must not contain HashMap",
                        path.display(),
                        lineno + 1
                    );
                }
            }
        }
    }
    visit(&src_dir);
}

#[test]
fn baked_galaxy_loads_if_present() {
    let path = baked_galaxy_path();
    if !path.exists() {
        return;
    }
    let def = load_galaxy_def(&path).expect("baked galaxy.ron must validate");
    let maps: BTreeSet<MapRef> = all_maps(&def);
    for scen_id in def.scenarios.keys() {
        let setup = GcSetup {
            kind: GcSetupKind::Scenario(scen_id.clone()),
            victory: VictoryRule::TotalConquest,
            difficulty: GcDifficulty::Normal,
            seed: 123,
            mods: Vec::new(),
            era_mod: None,
            splitscreen: false,
        };
        let state = new_game(&def, &maps, setup, "test").expect("scenario new_game");
        assert_eq!(state.header.galaxy_digest, state.galaxy.digest);
    }
}
