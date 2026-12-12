use std::collections::{BTreeMap, BTreeSet};

use manifest::galactic::{
    mod_site_id, Anchor, BodyKind, GalaxyLayer, Lane, LaneEras, LayerBody, LayerEra, LayerSite,
    MapRef, Scenario, SiteMarker, SiteRole,
};

use crate::{
    apply_mod_content, missing_era_mod, missing_mods, new_game, CustomSetup, GcDifficulty, GcSetup,
    GcSetupKind, LayoutKind, ModEraInput, ModMapInput, ModStamp, VictoryRule, FRONTIER_SLOTS,
};

use super::{all_maps, synthetic_def};

fn empty_layer() -> GalaxyLayer {
    GalaxyLayer {
        renames: BTreeMap::new(),
        bodies: BTreeMap::new(),
        lanes: Vec::new(),
        card_costs: BTreeMap::new(),
        card_order: Vec::new(),
        economy: None,
        bonuses: BTreeMap::new(),
        scenario_names: BTreeMap::new(),
        known_sources: BTreeMap::new(),
        eras: BTreeMap::new(),
        scenarios: BTreeMap::new(),
    }
}

#[test]
fn explicit_overlay_places_mod_map_on_chosen_body_without_duplicating() {
    let def = synthetic_def();
    let mut overlay = empty_layer();
    let mut sites = BTreeMap::new();
    sites.insert(
        "mod.dune.my_map".into(),
        LayerSite {
            map: MapRef {
                game: "mod:dune".into(),
                code: "my_map".into(),
            },
            role: SiteRole::Ground,
            marker: Some(SiteMarker::Ring),
            values: None,
            tags: Vec::new(),
            links: None,
        },
    );
    overlay.bodies.insert(
        "tat".into(),
        LayerBody {
            kind: None,
            name: None,
            name_key: None,
            anchor: None,
            model: None,
            sky_world: None,
            hold_bonus: None,
            sites,
        },
    );

    // Same map also appears in mod_maps (would otherwise become a frontier body).
    let mod_maps = vec![ModMapInput {
        mod_id: "dune".into(),
        map_code: "my_map".into(),
        name: "My Map".into(),
        stock_row: None,
        legacy_code: None,
        sound_planets: Vec::new(),
    }];

    let (merged, warnings) = apply_mod_content(&def, &[overlay], &mod_maps, &[], &BTreeMap::new())
        .expect("apply_mod_content");
    assert!(warnings.is_empty());
    assert!(merged.bodies["tat"].sites.contains_key("mod.dune.my_map"));
    // Must not create a second frontier body for the overlay-placed map.
    assert_eq!(merged.bodies.len(), def.bodies.len());
}

#[test]
fn stock_row_does_not_create_duplicate_site() {
    let def = synthetic_def();
    let mod_maps = vec![ModMapInput {
        mod_id: "extra_modes".into(),
        map_code: "tat2".into(),
        name: "Mos Eisley Mod Mode".into(),
        stock_row: Some("bf2_tat2".into()),
        legacy_code: Some("tat4".into()),
        sound_planets: vec!["tat".into()],
    }];

    let (merged, warnings) =
        apply_mod_content(&def, &[], &mod_maps, &[], &BTreeMap::new()).expect("apply_mod_content");
    assert!(warnings.is_empty());
    assert_eq!(merged.bodies.len(), def.bodies.len());
    assert!(!merged.bodies["tat"]
        .sites
        .contains_key("mod.extra_modes.tat2"));
}

#[test]
fn legacy_code_prefix_joins_matching_body_unless_stock_site() {
    let def = synthetic_def();
    let mod_maps = vec![
        ModMapInput {
            mod_id: "tatooine_pack".into(),
            map_code: "dune_outpost".into(),
            name: "Dune Outpost".into(),
            stock_row: None,
            legacy_code: Some("tat4".into()),
            sound_planets: Vec::new(),
        },
        // tat2 is already a stock site on tat, so it should NOT match legacy_code prefix
        // and instead fall through to frontier placement.
        ModMapInput {
            mod_id: "tatooine_pack".into(),
            map_code: "stock_clash".into(),
            name: "Stock Clash".into(),
            stock_row: None,
            legacy_code: Some("tat2".into()),
            sound_planets: Vec::new(),
        },
    ];

    let (merged, warnings) =
        apply_mod_content(&def, &[], &mod_maps, &[], &BTreeMap::new()).expect("apply_mod_content");
    assert!(warnings.is_empty());
    assert!(merged.bodies["tat"]
        .sites
        .contains_key("mod.tatooine_pack.dune_outpost"));
    assert!(!merged.bodies["tat"]
        .sites
        .contains_key("mod.tatooine_pack.stock_clash"));
    assert!(merged.bodies.contains_key("mod_tatooine_pack_stock_clash"));
}

#[test]
fn single_sound_planet_joins_matching_body() {
    let def = synthetic_def();
    let mod_maps = vec![
        ModMapInput {
            mod_id: "sound_mod".into(),
            map_code: "ice_caves".into(),
            name: "Ice Caves".into(),
            stock_row: None,
            legacy_code: None,
            sound_planets: vec!["HOT".into()],
        },
        // Multiple sound_planets -> ambiguous, falls through to frontier body.
        ModMapInput {
            mod_id: "sound_mod".into(),
            map_code: "multi_sound".into(),
            name: "Multi Sound".into(),
            stock_row: None,
            legacy_code: None,
            sound_planets: vec!["hot".into(), "tat".into()],
        },
    ];

    let (merged, warnings) =
        apply_mod_content(&def, &[], &mod_maps, &[], &BTreeMap::new()).expect("apply_mod_content");
    assert!(warnings.is_empty());
    assert!(merged.bodies["hot"]
        .sites
        .contains_key("mod.sound_mod.ice_caves"));
    assert!(!merged.bodies["hot"]
        .sites
        .contains_key("mod.sound_mod.multi_sound"));
    assert!(merged.bodies.contains_key("mod_sound_mod_multi_sound"));
}

#[test]
fn unmatched_mod_maps_get_frontier_slots_then_outer_ring_with_two_lanes() {
    let def = synthetic_def();
    // 6 unmatched maps: first 5 take FRONTIER_SLOTS, 6th takes Anchor::Pos([x, 0.0, z]).
    let mod_maps: Vec<ModMapInput> = (0..6)
        .map(|i| ModMapInput {
            mod_id: "Frontier-Mod".into(),
            map_code: format!("map{i}"),
            name: format!("Frontier {i}"),
            stock_row: None,
            legacy_code: None,
            sound_planets: Vec::new(),
        })
        .collect();

    let (merged, warnings) =
        apply_mod_content(&def, &[], &mod_maps, &[], &BTreeMap::new()).expect("apply_mod_content");
    assert!(warnings.is_empty());

    for (i, expected_slot) in FRONTIER_SLOTS.iter().enumerate() {
        let body_id = format!("mod_frontier_mod_map{i}");
        let body = merged
            .bodies
            .get(&body_id)
            .unwrap_or_else(|| panic!("missing frontier body {body_id}"));
        assert_eq!(body.kind, BodyKind::Planet);
        assert_eq!(body.anchor, Anchor::Slot((*expected_slot).to_owned()));
        // A mod id with capitals and a dash is sanitised and tagged with its hash.
        let site_id = mod_site_id("Frontier-Mod", &format!("map{i}"));
        assert!(site_id.starts_with(&format!("mod.frontier_mod.map{i}_")));
        assert!(body.sites.contains_key(&site_id));

        let lane_count = merged
            .lanes
            .iter()
            .filter(|l| l.a == body_id || l.b == body_id)
            .count();
        assert!(
            lane_count >= 2,
            "{body_id} should have >= 2 lanes, got {lane_count}"
        );
    }

    let sixth_id = "mod_frontier_mod_map5";
    let sixth = &merged.bodies[sixth_id];
    match sixth.anchor {
        Anchor::Pos([x, y, z]) => {
            assert_eq!(y, 0.0);
            assert!(x.is_finite() && z.is_finite());
            // Outside the galaxy's bodies, not near its centre.
            assert!(x * x + z * z > 150.0 * 150.0, "ring body at ({x}, {z})");
        }
        ref other => panic!("expected outer-ring Anchor::Pos, got {other:?}"),
    }
    let sixth_lanes = merged
        .lanes
        .iter()
        .filter(|l| l.a == sixth_id || l.b == sixth_id)
        .count();
    assert!(sixth_lanes >= 2);
}

#[test]
fn custom_era_valid_uses_fallbacks_and_refuses_base_conquest() {
    let def = synthetic_def();
    let mod_eras = vec![ModEraInput {
        mod_id: "kotor".into(),
        era_id: "old_rep".into(),
        sides: ["or_rep".into(), "or_sith".into()],
        side_names: ["Old Republic".into(), "Sith Empire".into()],
    }];

    let (merged, warnings) =
        apply_mod_content(&def, &[], &[], &mod_eras, &BTreeMap::new()).expect("apply_mod_content");
    assert!(warnings.is_empty());

    let era = merged
        .eras
        .get("old_rep")
        .expect("custom era should be inserted");
    assert!(era.bases.is_empty());
    assert!(era.starts.is_empty());
    assert_eq!(era.sides, ["or_rep".to_owned(), "or_sith".to_owned()]);

    // Verify fleet class/icon fallbacks come from GCW.
    let gcw = &def.eras["gcw"];
    assert_eq!(
        era.side_defs["or_rep"].fleet_class,
        gcw.side_defs["all"].fleet_class
    );
    assert_eq!(
        era.side_defs["or_rep"].fleet_icon,
        gcw.side_defs["all"].fleet_icon
    );
    assert_eq!(
        era.side_defs["or_sith"].fleet_class,
        gcw.side_defs["imp"].fleet_class
    );
    assert_eq!(
        era.side_defs["or_sith"].fleet_icon,
        gcw.side_defs["imp"].fleet_icon
    );
    assert_eq!(era.side_defs["or_rep"].name_key, "Old Republic");
    assert_eq!(era.side_defs["or_sith"].name_key, "Sith Empire");

    let maps = all_maps(&merged);

    // BaseConquest must be refused because custom era has no bases.
    let base_setup = GcSetup {
        kind: GcSetupKind::Custom(CustomSetup {
            era: "old_rep".into(),
            layout: LayoutKind::Random,
            victory: VictoryRule::BaseConquest,
            include_mod_sites: true,
        }),
        victory: VictoryRule::BaseConquest,
        difficulty: GcDifficulty::Normal,
        seed: 1,
        mods: vec![ModStamp {
            id: "kotor".into(),
            version: "1.0".into(),
        }],
        era_mod: Some("kotor".into()),
        splitscreen: false,
    };
    assert!(new_game(&merged, &maps, base_setup, "test").is_err());

    // TotalConquest must succeed.
    let total_setup = GcSetup {
        kind: GcSetupKind::Custom(CustomSetup {
            era: "old_rep".into(),
            layout: LayoutKind::Random,
            victory: VictoryRule::TotalConquest,
            include_mod_sites: true,
        }),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 1,
        mods: vec![ModStamp {
            id: "kotor".into(),
            version: "1.0".into(),
        }],
        era_mod: Some("kotor".into()),
        splitscreen: false,
    };
    let state = new_game(&merged, &maps, total_setup, "test").expect("TotalConquest succeeds");
    assert_eq!(state.galaxy.era_id, "old_rep");
    assert_eq!(state.sides[0].code, "or_rep");
    assert_eq!(state.sides[1].code, "or_sith");
}

#[test]
fn custom_era_with_invalid_graph_warns_instead_of_failing_galaxy() {
    let mut def = synthetic_def();
    let gcw_clone = def.eras["gcw"].clone();
    def.eras.insert("cw".into(), gcw_clone);
    def.bodies.insert(
        "star03".into(),
        manifest::galactic::Body {
            kind: BodyKind::Star,
            name: "Star 03".into(),
            name_key: None,
            anchor: Anchor::Entity("star03".into()),
            model: None,
            sky_world: "spa".into(),
            hold_bonus: None,
            sites: BTreeMap::new(),
        },
    );
    // `tat` has 2 GCW-only lanes and 2 CW-only lanes (disjoint pairs so union_lanes does not
    // widen them to All), leaving `tat` isolated in any custom era while stock eras stay valid.
    def.lanes = vec![
        Lane {
            a: "bes".into(),
            b: "hot".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "bes".into(),
            b: "star02".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "hot".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "star02".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "star03".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "hot".into(),
            b: "star02".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "hot".into(),
            b: "star03".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "tat".into(),
            eras: LaneEras::Only(vec!["gcw".into()]),
        },
        Lane {
            a: "hot".into(),
            b: "tat".into(),
            eras: LaneEras::Only(vec!["gcw".into()]),
        },
        Lane {
            a: "star02".into(),
            b: "tat".into(),
            eras: LaneEras::Only(vec!["cw".into()]),
        },
        Lane {
            a: "star03".into(),
            b: "tat".into(),
            eras: LaneEras::Only(vec!["cw".into()]),
        },
    ];

    let mod_eras = vec![ModEraInput {
        mod_id: "broken_era_mod".into(),
        era_id: "custom_x".into(),
        sides: ["sx1".into(), "sx2".into()],
        side_names: ["Side 1".into(), "Side 2".into()],
    }];

    let (merged, warnings) = apply_mod_content(&def, &[], &[], &mod_eras, &BTreeMap::new())
        .expect("galaxy should still succeed");
    assert!(!merged.eras.contains_key("custom_x"));
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("custom_x"));
}

#[test]
fn missing_era_mod_and_missing_mods_detect_removed_mods() {
    let def = synthetic_def();
    let mod_eras = vec![ModEraInput {
        mod_id: "kotor".into(),
        era_id: "old_rep".into(),
        sides: ["or_rep".into(), "or_sith".into()],
        side_names: ["Old Republic".into(), "Sith Empire".into()],
    }];
    let (merged, _) =
        apply_mod_content(&def, &[], &[], &mod_eras, &BTreeMap::new()).expect("apply_mod_content");
    let maps = all_maps(&merged);

    let setup = GcSetup {
        kind: GcSetupKind::Custom(CustomSetup {
            era: "old_rep".into(),
            layout: LayoutKind::Random,
            victory: VictoryRule::TotalConquest,
            include_mod_sites: true,
        }),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 9,
        mods: vec![
            ModStamp {
                id: "kotor".into(),
                version: "1.0".into(),
            },
            ModStamp {
                id: "extra_maps".into(),
                version: "2.1".into(),
            },
        ],
        era_mod: Some("kotor".into()),
        splitscreen: false,
    };
    let state = new_game(&merged, &maps, setup, "test").expect("new_game");

    // Neither mod active -> era_mod is detected as missing, and both mods are in missing_mods.
    let empty_active = BTreeSet::new();
    assert_eq!(missing_era_mod(&state, &empty_active), Some("kotor"));
    assert_eq!(
        missing_mods(&state, &empty_active),
        vec!["extra_maps".to_owned(), "kotor".to_owned()]
    );

    // Era mod restored, extra_maps still missing -> era_mod is playable again.
    let only_kotor = BTreeSet::from(["kotor".to_owned()]);
    assert_eq!(missing_era_mod(&state, &only_kotor), None);
    assert_eq!(
        missing_mods(&state, &only_kotor),
        vec!["extra_maps".to_owned()]
    );

    // All mods restored -> nothing missing.
    let all_active = BTreeSet::from(["kotor".to_owned(), "extra_maps".to_owned()]);
    assert_eq!(missing_era_mod(&state, &all_active), None);
    assert!(missing_mods(&state, &all_active).is_empty());
}

#[test]
fn mod_maps_whose_raw_ids_collide_both_get_sites() {
    let def = synthetic_def();
    let input = |mod_id: &str, map_code: &str| ModMapInput {
        mod_id: mod_id.into(),
        map_code: map_code.into(),
        name: String::new(),
        stock_row: None,
        legacy_code: None,
        sound_planets: Vec::new(),
    };
    // Both spell `mod.x.y.z` before sanitising.
    let mod_maps = vec![input("x.y", "z"), input("x", "y.z")];
    let (merged, _) =
        apply_mod_content(&def, &[], &mod_maps, &[], &BTreeMap::new()).expect("apply_mod_content");

    let mut found: Vec<(String, MapRef)> = Vec::new();
    for body in merged.bodies.values() {
        for (id, site) in &body.sites {
            if site.map.game.starts_with("mod:") {
                found.push((id.clone(), site.map.clone()));
            }
        }
    }
    assert_eq!(found.len(), 2, "both maps keep a site: {found:?}");
    assert_ne!(found[0].0, found[1].0);
    let maps: BTreeSet<MapRef> = found.iter().map(|(_, m)| m.clone()).collect();
    assert!(maps.contains(&MapRef {
        game: "mod:x.y".into(),
        code: "z".into()
    }));
    assert!(maps.contains(&MapRef {
        game: "mod:x".into(),
        code: "y.z".into()
    }));
    // Sanitised ids hold no dots inside the mod or map part.
    for (id, _) in &found {
        assert_eq!(id.matches('.').count(), 2, "{id}");
    }

    // The ids are stable whatever else is installed.
    let (alone, _) = apply_mod_content(&def, &[], &mod_maps[1..], &[], &BTreeMap::new())
        .expect("apply_mod_content");
    let alone_id = alone
        .bodies
        .values()
        .flat_map(|b| b.sites.iter())
        .find(|(_, s)| s.map.game == "mod:x")
        .map(|(id, _)| id.clone())
        .unwrap();
    assert!(found.iter().any(|(id, _)| *id == alone_id));

    // The same map listed twice is placed once.
    let twice = vec![input("x", "y.z"), input("x", "y.z")];
    let (merged, _) =
        apply_mod_content(&def, &[], &twice, &[], &BTreeMap::new()).expect("apply_mod_content");
    let count = merged
        .bodies
        .values()
        .flat_map(|b| b.sites.values())
        .filter(|s| s.map.game == "mod:x")
        .count();
    assert_eq!(count, 1);
}

/// Bodies joined to `body` by a lane.
fn lane_neighbours(def: &manifest::galactic::GalaxyDef, body: &str) -> BTreeSet<String> {
    def.lanes
        .iter()
        .filter_map(|l| {
            if l.a == body {
                Some(l.b.clone())
            } else if l.b == body {
                Some(l.a.clone())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn frontier_bodies_link_to_their_two_nearest_neighbours() {
    let def = synthetic_def();
    // Synthetic positions on the galaxy plane (x, z). bes (BF1-only) sits on star01.
    let scene: BTreeMap<String, [f32; 3]> = [
        ("hot", [0.0, 0.0, 0.0]),
        ("tat", [100.0, 0.0, 0.0]),
        ("end", [0.0, 0.0, 100.0]),
        ("star01", [-50.0, 0.0, 0.0]),
        ("star02", [50.0, 0.0, -50.0]),
        // Frontier slots, filled in FRONTIER_SLOTS order.
        ("star08", [110.0, 0.0, 10.0]),
        ("star09", [-10.0, 0.0, 110.0]),
        ("star11", [50.0, 0.0, 0.0]),
        ("star14", [-50.0, 0.0, 1.0]),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let input = |code: &str| ModMapInput {
        mod_id: "front".into(),
        map_code: code.into(),
        name: String::new(),
        stock_row: None,
        legacy_code: None,
        sound_planets: Vec::new(),
    };
    let mod_maps = vec![input("a"), input("b"), input("c"), input("d")];
    let (merged, _) =
        apply_mod_content(&def, &[], &mod_maps, &[], &scene).expect("apply_mod_content");
    let set = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<BTreeSet<_>>();

    // star08 (110, 10): tat at 14, star02 at 85; hot, end and the rest are further.
    assert_eq!(
        lane_neighbours(&merged, "mod_front_a"),
        set(&["tat", "star02"])
    );
    // star09 (-10, 110): end at 14, hot at 110; nothing shared with the first.
    assert_eq!(
        lane_neighbours(&merged, "mod_front_b"),
        set(&["end", "hot"])
    );
    assert!(lane_neighbours(&merged, "mod_front_a")
        .is_disjoint(&lane_neighbours(&merged, "mod_front_b")));
    // star11 (50, 0): hot, star02 and tat all at 50; ids break the tie. (The body placed
    // after it links back to it, which is that body's own pick.)
    let mut c = lane_neighbours(&merged, "mod_front_c");
    assert!(c.remove("mod_front_d"));
    assert_eq!(c, set(&["hot", "star02"]));
    // star14 (-50, 1): bes sits at 1 but is BF1-only; hot at 50, then the frontier body on
    // star11 at 100 beats end (111) and star02 (112).
    assert_eq!(
        lane_neighbours(&merged, "mod_front_d"),
        set(&["hot", "mod_front_c"])
    );
}

#[test]
fn baked_galaxy_takes_frontier_bodies_at_their_nearest_neighbours() {
    let path = super::baked_galaxy_path();
    let scene_dir = path.parent().unwrap().parent().unwrap().join("bf2_gal1");
    if !path.exists() || !scene_dir.join("manifest.ron").exists() {
        eprintln!("skipped: baked galaxy or bf2_gal1 not present");
        return;
    }
    let def = crate::load_galaxy_def(&path).expect("baked galaxy.ron");
    let scene = crate::scene_positions(&scene_dir).expect("bf2_gal1 positions");
    let mod_maps: Vec<ModMapInput> = (0..7)
        .map(|i| ModMapInput {
            mod_id: "front".into(),
            map_code: format!("m{i}"),
            name: String::new(),
            stock_row: None,
            legacy_code: None,
            sound_planets: Vec::new(),
        })
        .collect();
    // Passes validate (two lanes per node in every era, BF1 bodies in or out).
    let (merged, _) =
        apply_mod_content(&def, &[], &mod_maps, &[], &scene).expect("apply_mod_content");
    // The first frontier body sits on star08; its two links are the two nearest eligible
    // bodies, measured here independently.
    let own = scene["star08"];
    let dist = |id: &str| -> f32 {
        let p = match &merged.bodies[id].anchor {
            Anchor::Pos(p) => *p,
            Anchor::Entity(n) | Anchor::Slot(n) => scene[&n.to_ascii_lowercase()],
        };
        (0..3).map(|i| (p[i] - own[i]).powi(2)).sum()
    };
    let linked = lane_neighbours(&merged, "mod_front_m0");
    let worst_linked = linked.iter().map(|id| dist(id)).fold(0.0f32, f32::max);
    for (id, body) in &def.bodies {
        if linked.contains(id) || manifest::galactic::BF1_ONLY_BODIES.contains(&id.as_str()) {
            continue;
        }
        if body.kind == BodyKind::Planet {
            assert!(
                dist(id) >= worst_linked,
                "{id} is nearer star08 than a linked body ({linked:?})"
            );
        }
    }
}

/// An imported PC mod GC (plan 4.10): the overlay's era starts and scenario join the galaxy;
/// a scenario that clashes, names a missing body or a side outside its era is left out.
#[test]
fn overlay_era_starts_and_scenarios_merge_with_one_registry() {
    let def = synthetic_def();
    let mut overlay = empty_layer();
    overlay.eras.insert(
        "old_rep".into(),
        LayerEra {
            sides: ["or_rep".into(), "or_sith".into()],
            side_names: [String::new(), String::new()],
            starts: BTreeMap::from([
                ("or_rep".into(), vec!["hot".into()]),
                ("or_sith".into(), vec!["end".into(), "nowhere".into()]),
            ]),
        },
    );
    let scenario = |human: &str, holds: &[&str]| Scenario {
        era: "old_rep".into(),
        name_key: "gc".into(),
        human_side: human.into(),
        holds: holds.iter().map(|h| (*h).to_owned()).collect(),
    };
    overlay
        .scenarios
        .insert("mod.kotor.gc".into(), scenario("or_sith", &["end"]));
    overlay
        .scenarios
        .insert("mod.kotor.lost".into(), scenario("or_sith", &["nowhere"]));
    overlay
        .scenarios
        .insert("mod.kotor.wrong".into(), scenario("imp", &["end"]));
    overlay
        .scenarios
        .insert("all".into(), scenario("or_rep", &[]));
    let mod_eras = vec![ModEraInput {
        mod_id: "kotor".into(),
        era_id: "old_rep".into(),
        sides: ["or_rep".into(), "or_sith".into()],
        side_names: ["Old Republic".into(), "Sith Empire".into()],
    }];

    let (merged, warnings) = apply_mod_content(&def, &[overlay], &[], &mod_eras, &BTreeMap::new())
        .expect("apply_mod_content");
    let era = &merged.eras["old_rep"];
    assert_eq!(era.starts["or_rep"], ["hot"]);
    assert_eq!(era.starts["or_sith"], ["end"]);
    assert_eq!(merged.scenarios["mod.kotor.gc"].human_side, "or_sith");
    assert_eq!(
        merged.scenarios["all"], def.scenarios["all"],
        "a stock id is never replaced"
    );
    assert!(!merged.scenarios.contains_key("mod.kotor.lost"));
    assert!(!merged.scenarios.contains_key("mod.kotor.wrong"));
    assert_eq!(warnings.len(), 3, "{warnings:?}");

    // The imported scenario starts: the players hold Endor, each side's fleet at its start.
    let maps = all_maps(&merged);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("mod.kotor.gc".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 1,
        mods: vec![ModStamp {
            id: "kotor".into(),
            version: "1.0".into(),
        }],
        era_mod: Some("kotor".into()),
        splitscreen: false,
    };
    let state = new_game(&merged, &maps, setup, "test").expect("imported scenario starts");
    assert_eq!(state.sides[state.active_side as usize].code, "or_sith");
    assert!(state.fleets.contains_key("hot"));
    assert!(state.fleets.contains_key("end"));
}

#[test]
fn baked_galaxy_rings_frontier_bodies_outside_its_bodies() {
    let path = super::baked_galaxy_path();
    let scene_dir = path.parent().unwrap().parent().unwrap().join("bf2_gal1");
    if !path.exists() || !scene_dir.join("manifest.ron").exists() {
        eprintln!("skipped: baked galaxy or bf2_gal1 not present");
        return;
    }
    let def = crate::load_galaxy_def(&path).expect("baked galaxy.ron");
    let scene = crate::scene_positions(&scene_dir).expect("bf2_gal1 positions");
    // Five maps take the free slots; fifteen more go on the ring.
    let mod_maps: Vec<ModMapInput> = (0..20)
        .map(|i| ModMapInput {
            mod_id: "ring".into(),
            map_code: format!("m{i}"),
            name: String::new(),
            stock_row: None,
            legacy_code: None,
            sound_planets: Vec::new(),
        })
        .collect();
    let (merged, _) =
        apply_mod_content(&def, &[], &mod_maps, &[], &scene).expect("apply_mod_content");
    // The bounds of every body at a scene entity or slot.
    let placed: Vec<[f32; 3]> = merged
        .bodies
        .values()
        .filter_map(|b| match &b.anchor {
            Anchor::Entity(n) | Anchor::Slot(n) => scene.get(&n.to_ascii_lowercase()).copied(),
            Anchor::Pos(_) => None,
        })
        .collect();
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &placed {
        for (i, v) in [p[0], p[2]].into_iter().enumerate() {
            lo[i] = lo[i].min(v);
            hi[i] = hi[i].max(v);
        }
    }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let h = [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0];
    let ring: Vec<[f32; 3]> = merged
        .bodies
        .values()
        .filter_map(|b| match b.anchor {
            Anchor::Pos(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(ring.len(), 15);
    for p in &ring {
        // Outside the ellipse the bounds inscribe: never among the stock bodies.
        let e = ((p[0] - c[0]) / h[0]).powi(2) + ((p[2] - c[1]) / h[1]).powi(2);
        assert!(e > 1.0, "ring body at {p:?} is inside the galaxy");
        let nearest = placed
            .iter()
            .map(|q| ((p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2)).sqrt())
            .fold(f32::MAX, f32::min);
        assert!(
            nearest > 10.0,
            "ring body at {p:?} is {nearest} from a body"
        );
    }
    // No two ring bodies share a place.
    for (i, a) in ring.iter().enumerate() {
        for b in &ring[i + 1..] {
            let d = ((a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            assert!(d > 10.0, "ring bodies {a:?} and {b:?} are {d} apart");
        }
    }
}
