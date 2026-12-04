use std::collections::{BTreeMap, BTreeSet};

use manifest::galactic::{
    Anchor, BodyKind, GalaxyLayer, Lane, LaneEras, LayerBody, LayerSite, MapRef, SiteMarker,
    SiteRole,
};

use crate::{
    apply_mod_content, missing_era_mod, missing_mods, new_game, CustomSetup, GcDifficulty,
    GcSetup, GcSetupKind, LayoutKind, ModEraInput, ModMapInput, ModStamp, VictoryRule,
    FRONTIER_SLOTS,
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

    let (merged, warnings) =
        apply_mod_content(&def, &[overlay], &mod_maps, &[]).expect("apply_mod_content");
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
        apply_mod_content(&def, &[], &mod_maps, &[]).expect("apply_mod_content");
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
        apply_mod_content(&def, &[], &mod_maps, &[]).expect("apply_mod_content");
    assert!(warnings.is_empty());
    assert!(merged.bodies["tat"]
        .sites
        .contains_key("mod.tatooine_pack.dune_outpost"));
    assert!(!merged.bodies["tat"]
        .sites
        .contains_key("mod.tatooine_pack.stock_clash"));
    assert!(merged
        .bodies
        .contains_key("mod_tatooine_pack_stock_clash"));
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
        apply_mod_content(&def, &[], &mod_maps, &[]).expect("apply_mod_content");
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
        apply_mod_content(&def, &[], &mod_maps, &[]).expect("apply_mod_content");
    assert!(warnings.is_empty());

    for (i, expected_slot) in FRONTIER_SLOTS.iter().enumerate() {
        let body_id = format!("mod_frontier_mod_map{i}");
        let body = merged
            .bodies
            .get(&body_id)
            .unwrap_or_else(|| panic!("missing frontier body {body_id}"));
        assert_eq!(body.kind, BodyKind::Planet);
        assert_eq!(body.anchor, Anchor::Slot((*expected_slot).to_owned()));
        assert!(body
            .sites
            .contains_key(&format!("mod.Frontier-Mod.map{i}")));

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
            assert!(x * x + z * z > 1.0);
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
        apply_mod_content(&def, &[], &[], &mod_eras).expect("apply_mod_content");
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

    let (merged, warnings) =
        apply_mod_content(&def, &[], &[], &mod_eras).expect("galaxy should still succeed");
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
    let (merged, _) = apply_mod_content(&def, &[], &[], &mod_eras).expect("apply_mod_content");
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
