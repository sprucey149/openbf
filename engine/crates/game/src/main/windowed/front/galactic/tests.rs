use super::*;
use manifest::galactic::{
    AiTuning, Anchor, Body, BonusDef, Card, CardHint, Economy, EraDef, Lane, LaneEras, Scenario,
    SideDef, Site, SiteMarker, SiteValues, GALAXY_FORMAT,
};
use ui::menu::MenuInput;

pub(in super::super) fn test_galaxy_def() -> GalaxyDef {
    let mut bodies = BTreeMap::new();
    let make_site = |code: &str| Site {
        map: MapRef {
            game: "bf2".into(),
            code: code.into(),
        },
        role: SiteRole::Ground,
        marker: SiteMarker::Ring,
        values: None,
        tags: Vec::new(),
        links: None,
    };
    let mut nab_sites = BTreeMap::new();
    nab_sites.insert("bf2.nab2".into(), make_site("nab2"));
    nab_sites.insert(
        "bf2.spa1".into(),
        Site {
            map: MapRef {
                game: "bf2".into(),
                code: "spa1".into(),
            },
            role: SiteRole::Space,
            marker: SiteMarker::Ring,
            values: None,
            tags: Vec::new(),
            links: None,
        },
    );
    bodies.insert(
        "nab".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Naboo".into(),
            name_key: None,
            anchor: Anchor::Entity("nab".into()),
            model: None,
            sky_world: "nab".into(),
            retired_hold_bonus: Default::default(),
            sites: nab_sites,
        },
    );

    let mut tat_sites = BTreeMap::new();
    tat_sites.insert("bf2.tat2".into(), make_site("tat2"));
    bodies.insert(
        "tat".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Tatooine".into(),
            name_key: None,
            anchor: Anchor::Entity("tat".into()),
            model: None,
            sky_world: "tat".into(),
            retired_hold_bonus: Default::default(),
            sites: tat_sites,
        },
    );

    let make_side = |code: &str| SideDef {
        name_key: format!("common.sides.{code}.name"),
        fleet_name_key: format!("ifs.freeform.fleet.{code}"),
        base_name_key: format!("ifs.freeform.base.{code}"),
        fleet_class: "gal_prp_assaultship".into(),
        fleet_icon: "icon".into(),
        fleet_stroke: "stroke".into(),
        fleet_explosion: "exp".into(),
    };
    let mut side_defs = BTreeMap::new();
    side_defs.insert("rep".into(), make_side("rep"));
    side_defs.insert("cis".into(), make_side("cis"));
    let mut starts = BTreeMap::new();
    starts.insert("rep".into(), vec!["nab".into()]);
    starts.insert("cis".into(), vec!["tat".into()]);
    let mut bases = BTreeMap::new();
    bases.insert("rep".into(), "bf2.nab2".into());
    bases.insert("cis".into(), "bf2.tat2".into());

    let mut eras = BTreeMap::new();
    eras.insert(
        "cw".into(),
        EraDef {
            sides: ["rep".into(), "cis".into()],
            side_defs,
            bases,
            starts,
            site_values: BTreeMap::new(),
        },
    );

    let mut scenarios = BTreeMap::new();
    scenarios.insert(
        "cw_rep".into(),
        Scenario {
            era: "cw".into(),
            name_key: "ifs.freeform.cw_rep".into(),
            human_side: "rep".into(),
            holds: vec!["nab".into()],
        },
    );

    let mut units = BTreeMap::new();
    units.insert("soldier".into(), 0);
    units.insert("pilot".into(), 0);
    units.insert("sniper".into(), 40);

    let mut cards = BTreeMap::new();
    cards.insert(
        "adrenaline".into(),
        Card {
            order: 1,
            bonus: "energy_boost".into(),
            cost: 30,
            mesh: "card".into(),
            hints: vec![CardHint {
                tag: "any".into(),
                weight: 4,
            }],
        },
    );

    let mut bonuses = BTreeMap::new();
    bonuses.insert(
        "energy_boost".into(),
        BonusDef {
            params: BTreeMap::from([("stamina_regen_permille".into(), 3000)]),
        },
    );

    GalaxyDef {
        format: GALAXY_FORMAT,
        scene: "bf2_gal1".into(),
        bodies,
        lanes: vec![Lane {
            a: "nab".into(),
            b: "tat".into(),
            eras: LaneEras::All,
        }],
        eras,
        scenarios,
        economy: Economy {
            start_credits: 100,
            fleet_cost_step: 100,
            units,
            cards,
            card_slots: 3,
            site_values: SiteValues {
                victory: 50,
                defeat: 20,
                turn: 20,
            },
            base_values: SiteValues {
                victory: 100,
                defeat: 40,
                turn: 40,
            },
            space_values: SiteValues {
                victory: 30,
                defeat: 10,
                turn: 0,
            },
            retired_hold_bonus: Default::default(),
            retired_base_hold_bonus: Default::default(),
        },
        bonuses,
        ai: AiTuning {
            turn_count: 3,
            fleet_score: 60,
            enemy_value_scale_permille: 1000,
            threat_scale_permille: 1000,
            aggression_permille: 1000,
        },
    }
}

pub(in super::super) fn test_installed_maps() -> BTreeSet<MapRef> {
    BTreeSet::from([
        MapRef {
            game: "bf2".into(),
            code: "nab2".into(),
        },
        MapRef {
            game: "bf2".into(),
            code: "tat2".into(),
        },
        MapRef {
            game: "bf2".into(),
            code: "spa1".into(),
        },
    ])
}

#[test]
fn galactic_session_full_lifecycle_autosave_reload_and_victory() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_session_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "Test Pilot");

    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut ui = GcUiState::default();

    // 1. Start stock scenario -> autosaves and opens GalaxyOverview.
    assert_eq!(
        session.handle_command(
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
            &mut ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::Stay
    );
    assert_eq!(ui.screen, GcScreen::GalaxyOverview);
    assert_eq!(ui.credits, 100);
    assert_eq!(ui.bodies.len(), 2);

    // 2. Purchase a unit and a bonus card.
    assert_eq!(
        session.handle_command(
            GcUiCommand::BuyUnit {
                unit_id: "sniper".into(),
            },
            &mut ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::Stay
    );
    assert_eq!(ui.credits, 60);
    assert_eq!(
        session.handle_command(
            GcUiCommand::BuyCard {
                card_id: "adrenaline".into(),
            },
            &mut ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::Stay
    );
    assert_eq!(ui.credits, 30);
    assert_eq!(ui.held_cards[0].as_deref(), Some("adrenaline"));

    // 3. Move fleet from Naboo to Tatooine with landing -> enemy fleet at tat triggers Space battle -> CardPick.
    assert_eq!(
        session.handle_command(
            GcUiCommand::MoveFleet {
                to_body: "tat".into(),
                land_site: Some("bf2.tat2".into()),
            },
            &mut ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::Stay
    );
    assert_eq!(ui.screen, GcScreen::CardPick);
    assert_eq!(ui.card_pick_side, 0);
    assert_eq!(ui.card_pick_choices.len(), 1);

    // 4. Pick card -> pre-battle autosave written + LaunchBattle returned!
    assert_eq!(
        session.handle_command(
            GcUiCommand::PickCard {
                side: 0,
                card_id: Some("adrenaline".into()),
            },
            &mut ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::LaunchBattle
    );
    let space_battle = session.next_battle().expect("space battle ready");
    assert_eq!(space_battle.kind, BattleKind::Space);
    assert_eq!(space_battle.per_side_card[0].as_deref(), Some("adrenaline"));

    // Verify pre-battle autosave persisted `pending`.
    let save_id = autosave_id(session.state.as_ref().expect("campaign"));
    let saved_pre = read_save(&save_dir.join(format!("{save_id}.gcs"))).expect("pre-battle save");
    assert!(saved_pre.pending.is_some());

    // 5. Apply space battle victory -> BattleResult screen + follow-up ground battle queued!
    session
        .apply_battle_outcome(0, &mut ui, &save_dir)
        .expect("apply space outcome");
    assert_eq!(ui.screen, GcScreen::BattleResult);
    let res = ui.battle_result.as_ref().expect("result summary");
    assert!(res.human_won);
    // The player's panel first, a victory; the enemy's second, a defeat;
    // each total is its battle credits and its planets' credits.
    let [me, them] = &res.panels;
    assert!(me.won && !them.won);
    assert_eq!(me.side, res.winner_side);
    assert_ne!(them.side, me.side);
    for p in [me, them] {
        assert_eq!(p.total, p.battle_credits + p.planet_credits);
    }

    // 6. Reload save into a fresh GcSession to verify persistence across reloads!
    let mut reloaded = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut reloaded_ui = GcUiState::default();
    assert_eq!(
        reloaded.handle_command(
            GcUiCommand::OpenSaves { save_mode: false },
            &mut reloaded_ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::Stay
    );
    assert!(reloaded_ui.saves.iter().any(|s| s.id == save_id));
    assert_eq!(
        reloaded.handle_command(
            GcUiCommand::LoadGame {
                save_id: save_id.clone(),
            },
            &mut reloaded_ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::Stay
    );
    // Because follow-up ground battle is pending in the autosave, LoadGame enters CardPick!
    assert_eq!(reloaded_ui.screen, GcScreen::CardPick);

    // 7. Pick "No Card" for follow-up ground battle -> LaunchBattle.
    assert_eq!(
        reloaded.handle_command(
            GcUiCommand::PickCard {
                side: 0,
                card_id: None,
            },
            &mut reloaded_ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::LaunchBattle
    );
    let ground_battle = reloaded.next_battle().expect("ground battle ready");
    assert_eq!(ground_battle.kind, BattleKind::Ground);
    assert_eq!(ground_battle.site.as_deref(), Some("bf2.tat2"));

    // 8. Win ground battle on enemy's only site -> CampaignEnd!
    reloaded
        .apply_battle_outcome(0, &mut reloaded_ui, &save_dir)
        .expect("apply ground outcome");
    assert_eq!(reloaded_ui.screen, GcScreen::CampaignEnd);
    let end = reloaded_ui
        .campaign_end
        .as_ref()
        .expect("campaign end summary");
    assert_eq!(end.winner_side, 0);
    assert_eq!(end.battles_fought, 2);
    assert_eq!(end.battles_won, 2);

    // 9. ReturnToShell from CampaignEnd.
    assert_eq!(
        reloaded.handle_command(
            GcUiCommand::ReturnToShell,
            &mut reloaded_ui,
            &save_dir,
            "Test Pilot",
        ),
        GcCommandResult::ReturnToShell
    );
    // The won campaign is over: its autosave is gone, not rewritten.
    assert!(!save_dir.join(format!("{save_id}.gcs")).exists());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn missing_era_mod_opens_save_read_only() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_readonly_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "ModUser");

    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut ui = GcUiState::default();
    session.handle_command(
        GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        },
        &mut ui,
        &save_dir,
        "ModUser",
    );
    // Tag the saved state with a required era_mod that is not active.
    let state = session.state.as_mut().unwrap();
    state.setup.era_mod = Some("old_republic".into());
    write_save(&save_dir.join("mod_era.gcs"), state).unwrap();

    let mut loader = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut load_ui = GcUiState::default();
    loader.handle_command(
        GcUiCommand::LoadGame {
            save_id: "mod_era".into(),
        },
        &mut load_ui,
        &save_dir,
        "ModUser",
    );
    assert_eq!(
        loader.read_only_reason.as_deref(),
        Some("Needs mod old_republic")
    );
    assert_eq!(
        load_ui.status_message.as_deref(),
        Some("Needs mod old_republic")
    );
    // Mutating action is refused in read-only mode.
    let turn_before = loader.state.as_ref().unwrap().turn;
    loader.handle_command(GcUiCommand::SkipTurn, &mut load_ui, &save_dir, "ModUser");
    assert_eq!(loader.state.as_ref().unwrap().turn, turn_before);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn mod_overlay_and_custom_era_merge_into_session() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_overlay_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let assets_dir = tmp.join("assets");
    let data_dir = tmp.join("openbf_data");
    std::fs::create_dir_all(assets_dir.join("galactic")).unwrap();
    std::fs::create_dir_all(data_dir.join("mods/kotor_mod")).unwrap();
    std::fs::create_dir_all(data_dir.join("galactic/overlays")).unwrap();

    // Build a valid 3-planet triangle so `load_galaxy_def` / `validate` passes (every body >= 2 lanes).
    let mut base_def = test_galaxy_def();
    base_def.bodies.insert(
        "kas".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Kashyyyk".into(),
            name_key: None,
            anchor: Anchor::Entity("kas".into()),
            model: None,
            sky_world: "kas".into(),
            retired_hold_bonus: Default::default(),
            sites: BTreeMap::from([(
                "bf2.kas2".into(),
                Site {
                    map: MapRef {
                        game: "bf2".into(),
                        code: "kas2".into(),
                    },
                    role: SiteRole::Ground,
                    marker: SiteMarker::Ring,
                    values: None,
                    tags: Vec::new(),
                    links: None,
                },
            )]),
        },
    );
    base_def.lanes.push(Lane {
        a: "nab".into(),
        b: "kas".into(),
        eras: LaneEras::All,
    });
    base_def.lanes.push(Lane {
        a: "tat".into(),
        b: "kas".into(),
        eras: LaneEras::All,
    });

    // Write base galaxy.ron so load_from_assets_with_data_dir can also be exercised.
    let base_ron = ron::ser::to_string_pretty(&base_def, Default::default()).unwrap();
    std::fs::write(assets_dir.join("galactic/galaxy.ron"), base_ron).unwrap();

    // Mod overlay adds a site to Tatooine.
    let mod_overlay = r#"(
        bodies: {
            "tat": (
                sites: {
                    "mod.kotor_mod.kor1": (
                        map: (game: "mod:kotor_mod", code: "kor1"),
                        role: Ground,
                    ),
                },
            ),
        },
    )"#;
    std::fs::write(data_dir.join("mods/kotor_mod/galactic.ron"), mod_overlay).unwrap();

    // User overlay adds a new body "cor" linked to nab & tat.
    let user_overlay = r#"(
        bodies: {
            "cor": (
                kind: Some(Planet),
                name: Some("Coruscant"),
                anchor: Some(Entity("cor")),
                sites: {
                    "bf2.cor1": (
                        map: (game: "bf2", code: "cor1"),
                        role: Ground,
                    ),
                },
            ),
        },
        lanes: [
            (a: "cor", b: "nab", eras: All),
            (a: "cor", b: "tat", eras: All),
        ],
    )"#;
    std::fs::write(
        data_dir.join("galactic/overlays/user_extra.ron"),
        user_overlay,
    )
    .unwrap();

    // Malformed user overlay must warn and be skipped without crashing.
    std::fs::write(
        data_dir.join("galactic/overlays/broken.ron"),
        "this is not valid ron (((",
    )
    .unwrap();

    // 1. Test load_from_assets_with_data_dir loads user overlay cleanly.
    let loaded = GcSession::load_from_assets_with_data_dir(&assets_dir, &data_dir, false)
        .expect("load_from_assets_with_data_dir");
    assert!(loaded.def.bodies.contains_key("cor"));

    // 2. Test from_def_and_mods merges mod overlay, user overlay, and custom era.
    let mounted = vec![game::mods_runtime::MountedMod {
        mod_id: "kotor_mod".into(),
        namespace: "kotor_mod".into(),
        folder_name: "kotor_mod".into(),
        display_name: "KOTOR Mod".into(),
        legacy_addon_id: None,
        cache_dir: tmp.join("cache/kotor_mod"),
        source_fingerprint: "fp_kotor_1".into(),
        maps: vec![extensions::mods::ModMapSummary {
            stock_row: None,
            map_key: "kor1".into(),
            legacy_code: "kor1".into(),
            display_name: "Korriban".into(),
            description: String::new(),
            source_lvl: "kor1.lvl".into(),
            variant_title: None,
            modes_cw: Vec::new(),
            modes_gcw: Vec::new(),
            modes_custom_eras: BTreeMap::from([("kotor".into(), vec!["con".into()])]),
            missions: Vec::new(),
            sound_planets: Vec::new(),
            era_overrides: BTreeMap::from([(
                "kotor".into(),
                extensions::mods::ModEraMeta {
                    name: Some("Old Republic".into()),
                    icon: None,
                },
            )]),
        }],
        declared_overrides: Vec::new(),
        replacement_key: String::new(),
        replaces_gameplay: false,
        warnings: Vec::new(),
    }];

    let mut installed = test_installed_maps();
    installed.insert(MapRef {
        game: "bf2".into(),
        code: "kas2".into(),
    });
    installed.insert(MapRef {
        game: "bf2".into(),
        code: "cor1".into(),
    });
    installed.insert(MapRef {
        game: "mod:kotor_mod".into(),
        code: "kor1".into(),
    });

    let mut session = GcSession::from_def_and_mods(
        base_def,
        &data_dir,
        installed,
        &mounted,
        &BTreeMap::new(),
        false,
    );
    assert!(session.def.bodies["tat"]
        .sites
        .contains_key("mod.kotor_mod.kor1"));
    assert!(session.def.bodies.contains_key("cor"));
    assert!(session.def.eras.contains_key("kotor"));

    // Start a custom game in the custom era -> GcSetup.mods and GcSetup.era_mod populated!
    let mut ui = GcUiState::default();
    session.sync_ui(&mut ui);
    let kotor_idx = session
        .def
        .eras
        .keys()
        .position(|k| k == "kotor")
        .expect("kotor era index");
    assert_eq!(ui.custom.eras[kotor_idx], "Old Republic");

    let mut custom = ui.custom.clone();
    custom.era_index = kotor_idx;
    let save_dir = saves_dir(&data_dir, "ModTester");
    session.handle_command(
        GcUiCommand::StartCustom(custom),
        &mut ui,
        &save_dir,
        "ModTester",
    );
    let state = session.state.as_ref().expect("custom era game started");
    assert_eq!(state.galaxy.era_id, "kotor");
    assert_eq!(state.setup.era_mod.as_deref(), Some("kotor_mod"));
    assert_eq!(
        state.setup.mods,
        vec![ModStamp {
            id: "kotor_mod".into(),
            version: "fp_kotor_1".into(),
        }]
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

/// The overlay `bake mod-convert` imports from a PC mod GC (cache `galactic/imported.ron`)
/// gives the session its site, its era's sides and its scenario; a body the galaxy lacks
/// is trimmed instead of sinking the merge, and a hand-written `galactic.ron` replaces it.
#[test]
fn imported_mod_gc_overlay_joins_the_session() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_imported_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let data_dir = tmp.join("openbf_data");
    let cache_dir = tmp.join("cache/kotor_mod");
    std::fs::create_dir_all(cache_dir.join("galactic")).unwrap();

    let mut base_def = test_galaxy_def();
    let mut kas = base_def.bodies["nab"].clone();
    kas.name = "Kashyyyk".into();
    kas.anchor = Anchor::Entity("kas".into());
    kas.sky_world = "kas".into();
    kas.sites = BTreeMap::from([(
        "bf2.kas2".into(),
        Site {
            map: MapRef {
                game: "bf2".into(),
                code: "kas2".into(),
            },
            role: SiteRole::Ground,
            marker: SiteMarker::Ring,
            values: None,
            tags: Vec::new(),
            links: None,
        },
    )]);
    base_def.bodies.insert("kas".into(), kas);
    for other in ["nab", "tat"] {
        base_def.lanes.push(Lane {
            a: "kas".into(),
            b: other.into(),
            eras: LaneEras::All,
        });
    }

    let imported = r#"(
        bodies: {
            "kas": (sites: {
                "mod.kotor_mod.kor1": (map: (game: "mod:kotor_mod", code: "kor1"), role: Ground),
            }),
            "zzz": (sites: {
                "mod.kotor_mod.kor2": (map: (game: "mod:kotor_mod", code: "kor2"), role: Ground),
            }),
        },
        lanes: [(a: "kas", b: "zzz", eras: Only(["k"]))],
        eras: {
            "k": (sides: ("jed", "sit"), side_names: ("Jedi Order", "Sith Empire"),
                  starts: {"jed": ["tat"], "sit": ["kas"]}),
        },
        scenarios: {
            "mod.kotor_mod.kotor": (era: "k", name_key: "kotor", human_side: "sit", holds: ["kas"]),
        },
    )"#;
    std::fs::write(
        cache_dir.join(extensions::mods::MOD_CACHE_GC_OVERLAY),
        imported,
    )
    .unwrap();

    let map = |key: &str| extensions::mods::ModMapSummary {
        stock_row: None,
        map_key: key.into(),
        legacy_code: key.into(),
        display_name: key.into(),
        description: String::new(),
        source_lvl: format!("{key}.lvl"),
        variant_title: None,
        modes_cw: Vec::new(),
        modes_gcw: Vec::new(),
        // The mission files would give other sides; the overlay's win.
        modes_custom_eras: BTreeMap::from([("k".into(), vec!["con".into()])]),
        missions: Vec::new(),
        sound_planets: Vec::new(),
        era_overrides: BTreeMap::new(),
    };
    let mounted = vec![game::mods_runtime::MountedMod {
        mod_id: "kotor_mod".into(),
        namespace: "kotor_mod".into(),
        folder_name: "kotor_mod".into(),
        display_name: "KOTOR Mod".into(),
        legacy_addon_id: None,
        cache_dir: cache_dir.clone(),
        source_fingerprint: "fp".into(),
        maps: vec![map("kor1"), map("kor2")],
        declared_overrides: Vec::new(),
        replacement_key: String::new(),
        replaces_gameplay: false,
        warnings: Vec::new(),
    }];
    let mut installed = test_installed_maps();
    for code in ["kor1", "kor2"] {
        installed.insert(MapRef {
            game: "mod:kotor_mod".into(),
            code: code.into(),
        });
    }
    installed.insert(MapRef {
        game: "bf2".into(),
        code: "kas2".into(),
    });

    let session = GcSession::from_def_and_mods(
        base_def.clone(),
        &data_dir,
        installed.clone(),
        &mounted,
        &BTreeMap::new(),
        false,
    );
    assert!(session.def.bodies["kas"]
        .sites
        .contains_key("mod.kotor_mod.kor1"));
    assert!(
        !session.def.bodies.contains_key("zzz"),
        "the unknown body is trimmed"
    );
    let era = &session.def.eras["k"];
    assert_eq!(era.sides, ["jed".to_owned(), "sit".to_owned()]);
    assert_eq!(era.starts["sit"], ["kas"]);
    assert_eq!(
        session.era_mod_map.get("k").map(String::as_str),
        Some("kotor_mod")
    );
    let scenario = &session.def.scenarios["mod.kotor_mod.kotor"];
    assert_eq!(scenario.human_side, "sit");
    let mut ui = GcUiState::default();
    session.sync_ui(&mut ui);
    assert!(ui.scenarios.iter().any(|s| s.id == "mod.kotor_mod.kotor"));

    // A hand-written overlay beside the mod replaces the import.
    std::fs::create_dir_all(data_dir.join("mods/kotor_mod")).unwrap();
    std::fs::write(data_dir.join("mods/kotor_mod/galactic.ron"), "()").unwrap();
    let session = GcSession::from_def_and_mods(
        base_def,
        &data_dir,
        installed,
        &mounted,
        &BTreeMap::new(),
        false,
    );
    assert!(!session.def.scenarios.contains_key("mod.kotor_mod.kotor"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn victory_movie_queues_once_for_decided_winner() {
    assert_eq!(victory_movie_name("rep"), "gcwinrep1");
    assert_eq!(victory_movie_name("CIS"), "gcwincis1");
    assert_eq!(victory_movie_name("all"), "gcwinall1");
    assert_eq!(victory_movie_name("imp"), "gcwinimp1");

    let tmp = std::env::temp_dir().join(format!("openbf_gc_movie_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "MovieTester");

    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut ui = GcUiState::default();
    session.handle_command(
        GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        },
        &mut ui,
        &save_dir,
        "MovieTester",
    );
    assert_eq!(session.take_victory_movie(), None);

    session.state.as_mut().unwrap().winner = Some(0);
    assert_eq!(session.take_victory_movie().as_deref(), Some("gcwinrep1"));
    assert_eq!(session.take_victory_movie(), None);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn site_map_keys_look_in_the_session_assets_dir() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_map_key_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "Keys");
    let assets = tmp.join("assets");
    std::fs::create_dir_all(&assets).unwrap();

    let tat2_key = |session: &mut GcSession| {
        let mut ui = GcUiState::default();
        session.handle_command(
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
            &mut ui,
            &save_dir,
            "Keys",
        );
        ui.bodies
            .iter()
            .flat_map(|b| &b.sites)
            .find(|s| s.id == "bf2.tat2")
            .map(|s| s.map_key.clone())
            .expect("tat2 site")
    };
    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    session.assets_dir = assets.clone();
    // Legacy layout: the folder is plain `tat2`.
    assert_eq!(tat2_key(&mut session), "tat2");
    // The prefixed folder in the assets dir wins.
    std::fs::create_dir_all(assets.join("bf2_tat2")).unwrap();
    assert_eq!(tat2_key(&mut session), "bf2_tat2");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn autosave_writes_its_own_slot_after_a_manual_save_or_load() {
    let tmp = std::env::temp_dir().join(format!(
        "openbf_gc_autosave_slot_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "Slots");
    let turn_in = |id: &str| {
        read_save(&save_dir.join(format!("{id}.gcs")))
            .expect("save on disk")
            .turn
    };

    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut ui = GcUiState::default();
    let run = |session: &mut GcSession, ui: &mut GcUiState, cmd| {
        session.handle_command(cmd, ui, &save_dir, "Slots")
    };
    run(
        &mut session,
        &mut ui,
        GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        },
    );
    assert_eq!(turn_in("cw_rep_auto"), 1);

    // Save As New, then end turns: the named save stays at turn 1.
    run(
        &mut session,
        &mut ui,
        GcUiCommand::SaveGame {
            save_id: None,
            replace: None,
        },
    );
    let named = session.save_id.clone().expect("named save");
    assert_eq!(named, "Slots_1");
    assert_eq!(turn_in(&named), 1);
    run(&mut session, &mut ui, GcUiCommand::SkipTurn);
    let turn_after_skip = session.state.as_ref().unwrap().turn;
    assert!(turn_after_skip > 1);
    assert_eq!(turn_in(&named), 1);
    assert_eq!(turn_in("cw_rep_auto"), turn_after_skip);

    // Save As New again never reuses the first name.
    run(
        &mut session,
        &mut ui,
        GcUiCommand::SaveGame {
            save_id: None,
            replace: None,
        },
    );
    let second = session.save_id.clone().expect("second save");
    assert_ne!(second, named);
    assert_eq!(turn_in(&second), turn_after_skip);
    assert_eq!(turn_in(&named), 1);

    // Load the named save and play on: still only the autosave moves.
    run(
        &mut session,
        &mut ui,
        GcUiCommand::LoadGame {
            save_id: named.clone(),
        },
    );
    assert_eq!(session.state.as_ref().unwrap().turn, 1);
    run(&mut session, &mut ui, GcUiCommand::SkipTurn);
    assert_eq!(turn_in(&named), 1);
    assert_eq!(turn_in("cw_rep_auto"), session.state.as_ref().unwrap().turn);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn pad_square_ends_the_turn_on_the_galaxy_overview() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_end_turn_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "Pad");
    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut ui = GcUiState::default();
    // Pad only: A starts the first scenario, then Square ends the turn.
    let press = |session: &mut GcSession, ui: &mut GcUiState, edges: u32| {
        let input = MenuInput {
            confirm: edges & 16 != 0,
            ..Default::default()
        };
        let (cmd, _, _) =
            ui::shell_ps2::galactic::step_state(ui, input, false, gc_extra_input(edges));
        cmd.map(|cmd| session.handle_command(cmd, ui, &save_dir, "Pad"))
    };
    ui.scenarios.retain(|s| s.id == "cw_rep");
    press(&mut session, &mut ui, 16);
    assert_eq!(ui.screen, GcScreen::GalaxyOverview);
    let turn = session.state.as_ref().expect("campaign").turn;
    // A frame without Square does nothing.
    assert_eq!(press(&mut session, &mut ui, 0), None);
    assert_eq!(session.state.as_ref().unwrap().turn, turn);

    // Square opens the turn summary: the turn has not ended yet.
    assert_eq!(press(&mut session, &mut ui, game::kbm::MENU_SQUARE), None);
    assert_eq!(ui.screen, GcScreen::TurnSummary);
    assert_eq!(session.state.as_ref().unwrap().turn, turn);
    // Its End Turn (Accept) ends it.
    assert_eq!(
        press(&mut session, &mut ui, 16),
        Some(GcCommandResult::Stay)
    );
    // The human side passed and the AI side took its turn: back to the
    // human, or the card pick for a battle the AI started.
    let state = session.state.as_ref().unwrap();
    assert!(state.turn > turn, "turn {} -> {}", turn, state.turn);
    match &state.pending {
        Some(p) => {
            assert_eq!(p.attacker, 1);
            assert_eq!(ui.screen, GcScreen::CardPick);
        }
        None => {
            assert_eq!(state.active_side, 0);
            assert_eq!(ui.screen, GcScreen::GalaxyOverview);
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

// Splitscreen focus (section 4.9): which seat's pad drives each GC screen.

use ui::shell_ps2::{Page, ShellCommand, ShellMenus};

/// A splitscreen custom campaign with `pairs` (seat, side) confirmed on the sides screen,
/// on the galaxy overview, with the shell's menus on the GC page.
fn split_campaign(pairs: &[(u8, u8)], tag: &str) -> (GcSession, ShellMenus, PathBuf) {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_split_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let save_dir = saves_dir(&tmp, "Host");
    let mut session = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        true,
    );
    let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
    menus.page = Page::GalacticConquest;
    menus.galactic.from_split = true;
    menus.galactic.seats = pairs
        .iter()
        .map(|&(seat, side)| ui::shell_ps2::galactic::GcSeatAssignment {
            seat,
            name: format!("P{}", seat + 1),
            side,
            editable: true,
            ready: false,
        })
        .collect();
    session.sync_ui(&mut menus.galactic);
    session.handle_command(
        GcUiCommand::ConfirmSides(pairs.to_vec()),
        &mut menus.galactic,
        &save_dir,
        "Host",
    );
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    (session, menus, save_dir)
}

fn seat_press(seat: u8, f: impl FnOnce(&mut GcSeatPress)) -> GcSeatPress {
    let mut p = GcSeatPress {
        seat,
        ..Default::default()
    };
    f(&mut p);
    p
}

/// Step the split GC screen with `presses` and apply any command; the command, if any.
fn split_step(
    session: &mut GcSession,
    menus: &mut ShellMenus,
    save_dir: &Path,
    presses: &[GcSeatPress],
) -> Option<GcUiCommand> {
    let cmd = step_gc_seats(menus, Some(session), presses);
    match cmd {
        Some(ShellCommand::Galactic(c)) => {
            session.handle_command(c.clone(), &mut menus.galactic, save_dir, "Host");
            Some(c)
        }
        _ => None,
    }
}

fn end_turn(seat: u8) -> GcSeatPress {
    seat_press(seat, |p| p.extra.end_turn = true)
}

/// `seat` presses Skip, then End Turn on the summary it opened (if it did).
fn end_turn_step(
    s: &mut GcSession,
    m: &mut ShellMenus,
    dir: &Path,
    seat: u8,
) -> Option<GcUiCommand> {
    split_step(s, m, dir, &[end_turn(seat)]);
    let accept = seat_press(seat, |p| p.input.confirm = true);
    (m.galactic.screen == GcScreen::TurnSummary).then(|| split_step(s, m, dir, &[accept]))?
}

#[test]
fn gc_split_coop_two_seats_only_the_commander_pad_drives_the_galaxy() {
    let (mut session, mut menus, save_dir) = split_campaign(&[(0, 0), (1, 0)], "coop2");
    let state = session.state.as_ref().unwrap();
    assert_eq!(side_commander(state, 0), Some(0));
    assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(0));
    assert_eq!(menus.galactic.commander.as_deref(), Some("P1"));
    let turn = state.turn;
    let body = menus.galactic.selected_body;
    // P2 presses: no turn end, no cursor move, no shop, no menu.
    let p2 = [
        end_turn(1),
        seat_press(1, |p| p.input.down = true),
        seat_press(1, |p| p.extra.shop = true),
        seat_press(1, |p| p.start = true),
    ];
    for p in p2 {
        assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[p]), None);
    }
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    assert_eq!(menus.galactic.selected_body, body);
    assert_eq!(session.state.as_ref().unwrap().turn, turn);
    // P1 ends the turn.
    assert_eq!(
        end_turn_step(&mut session, &mut menus, &save_dir, 0),
        Some(GcUiCommand::SkipTurn)
    );
    assert!(session.state.as_ref().unwrap().turn > turn);
}

#[test]
fn gc_split_versus_four_seats_focus_passes_with_the_active_side() {
    // P1 and P3 on side 0, P2 and P4 on side 1.
    let (mut session, mut menus, save_dir) =
        split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "vs4");
    let state = session.state.as_ref().unwrap();
    assert_eq!(state.active_side, 0);
    assert_eq!(side_commander(state, 1), Some(1));
    assert_eq!(menus.galactic.commander.as_deref(), Some("P1"));
    let turn = state.turn;
    // The other side's commander and the active side's second seat do nothing.
    for seat in [1, 2, 3] {
        assert_eq!(
            end_turn_step(&mut session, &mut menus, &save_dir, seat),
            None
        );
    }
    assert_eq!(session.state.as_ref().unwrap().turn, turn);
    // P1 ends side 0's turn: side 1 is active and P2 commands it.
    end_turn_step(&mut session, &mut menus, &save_dir, 0);
    let state = session.state.as_ref().unwrap();
    assert_eq!(state.active_side, 1);
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(1));
    assert_eq!(menus.galactic.commander.as_deref(), Some("P2"));
    for seat in [0, 2, 3] {
        assert_eq!(
            end_turn_step(&mut session, &mut menus, &save_dir, seat),
            None
        );
    }
    assert_eq!(session.state.as_ref().unwrap().active_side, 1);
    // P2's shop opens; P1's Back there does nothing, P2's closes it.
    split_step(
        &mut session,
        &mut menus,
        &save_dir,
        &[seat_press(1, |p| p.extra.shop = true)],
    );
    assert_eq!(menus.galactic.screen, GcScreen::Purchase);
    split_step(
        &mut session,
        &mut menus,
        &save_dir,
        &[seat_press(0, |p| p.input.back = true)],
    );
    assert_eq!(menus.galactic.screen, GcScreen::Purchase);
    split_step(
        &mut session,
        &mut menus,
        &save_dir,
        &[seat_press(1, |p| p.input.back = true)],
    );
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
}

#[test]
fn gc_split_sides_each_seat_readies_its_own_row_and_all_ready_starts() {
    for seats in [2u8, 4] {
        let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
        menus.page = Page::GalacticConquest;
        menus.galactic.from_split = true;
        menus.galactic.seats = (0..seats)
            .map(|seat| ui::shell_ps2::galactic::GcSeatAssignment {
                seat,
                name: format!("P{}", seat + 1),
                editable: true,
                ..Default::default()
            })
            .collect();
        menus.galactic.set_screen(GcScreen::Sides);
        assert_eq!(gc_focus(&menus.galactic, None), GcFocus::EachSeat);
        let last = seats - 1;
        // The last seat moves its own row only.
        let cmd = step_gc_seats(
            &mut menus,
            None,
            &[seat_press(last, |p| p.input.right = true)],
        );
        assert!(matches!(
            cmd,
            Some(ShellCommand::Galactic(GcUiCommand::SetSeats(_)))
        ));
        let sides: Vec<u8> = menus.galactic.seats.iter().map(|s| s.side).collect();
        let mut want = vec![0; usize::from(seats)];
        want[usize::from(last)] = 1;
        assert_eq!(sides, want);
        // Its Start and Back neither start nor leave.
        let cmd = step_gc_seats(
            &mut menus,
            None,
            &[seat_press(last, |p| {
                p.start = true;
                p.input.back = true;
            })],
        );
        assert!(cmd.is_none());
        assert_eq!(menus.galactic.screen, GcScreen::Sides);
        // P1 moves; then every seat readies in one frame, every pick in one command.
        step_gc_seats(&mut menus, None, &[seat_press(0, |p| p.input.right = true)]);
        let all: Vec<_> = (0..seats)
            .map(|s| seat_press(s, |p| p.input.confirm = true))
            .collect();
        match step_gc_seats(&mut menus, None, &all) {
            Some(ShellCommand::Galactic(GcUiCommand::SetSeats(v))) => {
                assert_eq!(v.len(), usize::from(seats));
                assert!(v.iter().all(|p| p.ready));
            }
            other => panic!("{other:?}"),
        }
        // A second later the campaign starts with everyone's picks.
        assert_eq!(menus.tick_galactic_sides(0.5), None);
        let mut pairs: Vec<(u8, u8)> = (0..seats).map(|s| (s, 0)).collect();
        pairs[0].1 = 1;
        pairs[usize::from(last)].1 = 1;
        assert_eq!(
            menus.tick_galactic_sides(0.6),
            Some(ShellCommand::Galactic(GcUiCommand::ConfirmSides(pairs)))
        );
    }
}

#[test]
fn gc_split_card_pick_belongs_to_the_picking_sides_commander() {
    let (session, mut menus, _save_dir) =
        split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "cards");
    menus.galactic.set_screen(GcScreen::CardPick);
    menus.galactic.card_pick_choices.clear();
    for (side, commander) in [(0u8, 0u8), (1, 1)] {
        menus.galactic.card_pick_side = side;
        let state = Some(&session);
        assert_eq!(gc_focus(&menus.galactic, state), GcFocus::Seat(commander));
        for seat in (0..4).filter(|&s| s != commander) {
            let cmd = step_gc_seats(
                &mut menus,
                state,
                &[seat_press(seat, |p| p.input.confirm = true)],
            );
            assert_eq!(cmd, None, "seat {seat} picked side {side}'s card");
        }
        let cmd = step_gc_seats(
            &mut menus,
            state,
            &[seat_press(commander, |p| p.input.confirm = true)],
        );
        assert_eq!(
            cmd,
            Some(ShellCommand::Galactic(GcUiCommand::PickCard {
                side,
                card_id: None
            }))
        );
    }
    // Co-op against the AI: the AI side's card is nobody's to pick.
    let (session, mut menus, _) = split_campaign(&[(0, 0), (1, 0)], "cards_ai");
    menus.galactic.set_screen(GcScreen::CardPick);
    menus.galactic.card_pick_side = 1;
    assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Nobody);
    menus.galactic.card_pick_side = 0;
    assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(0));
}

#[test]
fn gc_split_setup_screens_hear_only_the_host_seat() {
    let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
    menus.page = Page::GalacticConquest;
    menus.galactic.from_split = true;
    menus.galactic.seats = (0..2)
        .map(|seat| ui::shell_ps2::galactic::GcSeatAssignment {
            seat,
            name: format!("P{}", seat + 1),
            side: 0,
            editable: true,
            ready: false,
        })
        .collect();
    for screen in [
        GcScreen::ScenarioSelect,
        GcScreen::CustomSetup,
        GcScreen::Saves,
    ] {
        menus.galactic.set_screen(screen);
        assert_eq!(gc_focus(&menus.galactic, None), GcFocus::Seat(0));
    }
    menus.galactic.set_screen(GcScreen::ScenarioSelect);
    let cmd = step_gc_seats(
        &mut menus,
        None,
        &[seat_press(1, |p| p.input.confirm = true)],
    );
    assert_eq!(cmd, None);
    let cmd = step_gc_seats(&mut menus, None, &[seat_press(1, |p| p.input.down = true)]);
    assert_eq!((cmd, menus.galactic.cursor), (None, 0));
    let cmd = step_gc_seats(
        &mut menus,
        None,
        &[seat_press(0, |p| p.input.confirm = true)],
    );
    assert!(matches!(
        cmd,
        Some(ShellCommand::Galactic(GcUiCommand::StartScenario { .. }))
    ));
}

#[test]
fn gc_split_pads_and_keyboard_act_for_their_own_seats() {
    use game::local_seats::PartyPress;
    let mut owners = input::owners::PadOwners::<u32>::default();
    owners.join_pad(10);
    owners.join_keyboard();
    let a = PartyPress {
        join: true,
        ..Default::default()
    };
    let presses = gc_seat_presses(&owners, &[(0, 0), (1, 1)], &[(10, a), (99, a)], 16);
    let seats: Vec<(u8, bool)> = presses.iter().map(|p| (p.seat, p.input.confirm)).collect();
    // Pad 10 is P1's; pad 99 holds no seat; the keyboard is P2's.
    assert_eq!(seats, vec![(0, true), (1, true)]);
    assert_eq!(gc_keyboard_seat(&owners), 1);
    // A free keyboard acts for the host.
    let mut free = input::owners::PadOwners::<u32>::default();
    free.join_pad(10);
    free.join_pad(11);
    assert_eq!(gc_keyboard_seat(&free), 0);
    // Y is the shop, Square ends the turn, L1 / R1 cycle fleets.
    let y = PartyPress {
        north: true,
        west: true,
        r1: true,
        ..Default::default()
    };
    let p = gc_seat_presses(&free, &[(0, 0), (1, 1)], &[(11, y)], 0)[0];
    assert_eq!(p.seat, 1);
    assert!(p.extra.shop && p.extra.end_turn && p.extra.next_fleet && !p.input.back);
    // The keyboard's P is its shop, for the keyboard's seat.
    let k = gc_seat_presses::<u32>(&owners, &[(0, 0), (1, 1)], &[], game::kbm::MENU_SHOP)[0];
    assert!(k.keyboard && k.seat == 1 && k.extra.shop && !k.input.back);
    assert!(gc_extra_input(game::kbm::MENU_SHOP).shop);
    // L2 / R2 and the keyboard's Minus / Equal zoom the map.
    assert!(gc_extra_input(game::kbm::MENU_ZOOM_OUT).zoom_out);
    assert!(gc_extra_input(game::kbm::MENU_ZOOM_IN).zoom_in);
    let keys = game::kbm::menu_key(winit::keyboard::KeyCode::Minus)
        | game::kbm::menu_key(winit::keyboard::KeyCode::Equal);
    let edges = game::kbm::menu_bits(keys, true);
    assert!(gc_extra_input(edges).zoom_out && gc_extra_input(edges).zoom_in);
    assert!(!gc_extra_input(32).shop);
}

/// The seats with an open view-only menu.
fn view_seats(menus: &ShellMenus) -> Vec<u8> {
    menus.galactic.view_menus.iter().map(|m| m.seat).collect()
}

#[test]
fn gc_split_view_menu_opens_for_seats_without_focus_and_leaves_the_commander_acting() {
    use ui::shell_ps2::galactic::{gc_view_menu_reason, gc_view_menu_rows};
    for pairs in [&[(0u8, 0u8), (1, 0)][..], &[(0, 0), (1, 1), (2, 0), (3, 1)]] {
        let (mut session, mut menus, save_dir) =
            split_campaign(pairs, &format!("view{}", pairs.len()));
        let others: Vec<u8> = (1..pairs.len() as u8).collect();
        // Every other seat's Start opens its own menu, the screens stay on the overview.
        for &seat in &others {
            let p = seat_press(seat, |p| p.start = true);
            assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[p]), None);
        }
        assert_eq!(view_seats(&menus), others);
        assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
        // Shown with the GC menu's rows: only Resume can be chosen; Save and Quit name P1.
        let rows = gc_view_menu_rows(&menus.galactic);
        assert_eq!(
            rows.iter().filter(|r| r.1).map(|r| r.0).collect::<Vec<_>>(),
            ["Resume Game"]
        );
        assert!(rows.iter().any(|r| r.0 == "Save Game" && !r.1));
        assert!(rows.iter().any(|r| r.0 == "Quit" && !r.1));
        assert_eq!(
            gc_view_menu_reason(&menus.galactic),
            "Only P1 can save or quit"
        );
        // A seat's presses go to its own menu: A there picks nothing that saves or quits.
        let p = seat_press(1, |p| p.input.confirm = true);
        assert_eq!(split_step(&mut session, &mut menus, &save_dir, &[p]), None);
        assert!(!view_seats(&menus).contains(&1), "A on Resume closes it");
        let p = seat_press(1, |p| p.start = true);
        split_step(&mut session, &mut menus, &save_dir, &[p]);
        // The commander still drives while the menus are open, in the same frame too.
        let turn = session.state.as_ref().unwrap().turn;
        split_step(&mut session, &mut menus, &save_dir, &[end_turn(0)]);
        let accept = seat_press(0, |p| p.input.confirm = true);
        let frame = [seat_press(1, |p| p.input.down = true), accept];
        assert_eq!(
            split_step(&mut session, &mut menus, &save_dir, &frame),
            Some(GcUiCommand::SkipTurn)
        );
        assert!(session.state.as_ref().unwrap().turn > turn);
        // B closes one.
        let last = *others.last().unwrap();
        let p = seat_press(last, |p| p.input.back = true);
        split_step(&mut session, &mut menus, &save_dir, &[p]);
        assert!(!view_seats(&menus).contains(&last));
    }
}

#[test]
fn gc_split_view_menu_closes_when_the_turn_passes_to_its_seat() {
    let (mut session, mut menus, save_dir) =
        split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "view_focus");
    for seat in [1, 2] {
        split_step(
            &mut session,
            &mut menus,
            &save_dir,
            &[seat_press(seat, |p| p.start = true)],
        );
    }
    assert_eq!(view_seats(&menus), [1, 2]);
    // P1 ends side 0's turn: P2 commands now and starts on the live screens.
    end_turn_step(&mut session, &mut menus, &save_dir, 0);
    split_step(&mut session, &mut menus, &save_dir, &[]);
    assert_eq!(gc_focus(&menus.galactic, Some(&session)), GcFocus::Seat(1));
    assert_eq!(view_seats(&menus), [2]);
    assert_eq!(menus.galactic.focus_name.as_deref(), Some("P2"));
    assert_eq!(
        end_turn_step(&mut session, &mut menus, &save_dir, 1),
        Some(GcUiCommand::SkipTurn)
    );
    // P1 lost focus: its Start opens its own menu; its Back there closes it.
    split_step(&mut session, &mut menus, &save_dir, &[]);
    let state = session.state.as_ref().unwrap();
    assert_eq!(state.active_side, 0);
    split_step(
        &mut session,
        &mut menus,
        &save_dir,
        &[seat_press(1, |p| p.start = true)],
    );
    assert_eq!(view_seats(&menus), [2, 1]);
}

#[test]
fn gc_split_keyboard_esc_opens_its_seats_view_menu_and_the_mouse_keeps_to_it() {
    let (mut session, mut menus, save_dir) = split_campaign(&[(0, 0), (1, 0)], "view_kbm");
    // The keyboard is P2's: Esc (Back) opens P2's menu, the screens stay put.
    let esc = seat_press(1, |p| {
        p.keyboard = true;
        p.input.back = true;
    });
    assert_eq!(
        split_step(&mut session, &mut menus, &save_dir, &[esc]),
        None
    );
    assert_eq!(view_seats(&menus), [1]);
    assert_eq!(menus.galactic.screen, GcScreen::GalaxyOverview);
    // Esc again closes it; a pad's B does not open one.
    split_step(&mut session, &mut menus, &save_dir, &[esc]);
    split_step(
        &mut session,
        &mut menus,
        &save_dir,
        &[seat_press(1, |p| p.input.back = true)],
    );
    assert!(view_seats(&menus).is_empty());
    // The mouse drives the live screens only for the commander.
    assert!(!gc_mouse_drives(&menus.galactic, Some(&session), 1));
    assert!(gc_mouse_drives(&menus.galactic, Some(&session), 0));
    // P1's Esc on the keyboard opens the commander's own menu.
    let esc0 = seat_press(0, |p| {
        p.keyboard = true;
        p.input.back = true;
    });
    split_step(&mut session, &mut menus, &save_dir, &[esc0]);
    assert_eq!(menus.galactic.screen, GcScreen::GcPause);
    assert!(view_seats(&menus).is_empty());
}

#[test]
fn gc_split_a_pointer_from_a_seat_that_may_not_drive_changes_nothing() {
    use ui::shell_ps2::galactic::GcTarget;
    let (mut session, mut menus, save_dir) = split_campaign(&[(0, 0), (1, 0)], "ptr");
    let before = menus.galactic.clone();
    // P2 holds the mouse: hovering or clicking a marker neither highlights nor selects.
    for click in [false, true] {
        let p = gc_pointer_press(
            &mut menus.galactic,
            Some(&session),
            1,
            1,
            GcTarget::Body(1),
            click,
        );
        assert!(p.is_none());
    }
    assert_eq!(menus.galactic, before);
    // P1's mouse selects, through the same seat press path as its pad.
    let p = gc_pointer_press(
        &mut menus.galactic,
        Some(&session),
        0,
        0,
        GcTarget::Body(1),
        true,
    )
    .expect("the commander's click");
    assert_eq!(menus.galactic.hover_body, Some(1));
    let id = menus.galactic.bodies[1].id.clone();
    assert_eq!(
        split_step(&mut session, &mut menus, &save_dir, &[p]),
        Some(GcUiCommand::SelectBody(id))
    );
}

#[test]
fn gc_split_sides_a_click_acts_on_the_mouse_seats_own_row_only() {
    use ui::shell_ps2::galactic::GcTarget;
    let mut menus = ShellMenus::new(&|_k, en| en.to_owned());
    menus.page = Page::GalacticConquest;
    menus.galactic.from_split = true;
    menus.galactic.seats = (0..2)
        .map(|seat| ui::shell_ps2::galactic::GcSeatAssignment {
            seat,
            name: format!("P{}", seat + 1),
            editable: true,
            ..Default::default()
        })
        .collect();
    menus.galactic.set_screen(GcScreen::Sides);
    let change = GcTarget::Step {
        row: 1,
        right: true,
    };
    let state = |m: &ShellMenus| -> Vec<(u8, bool)> {
        m.galactic.seats.iter().map(|s| (s.side, s.ready)).collect()
    };
    // P1 (the host seat) may not touch P2's row.
    for t in [change, GcTarget::Row(1)] {
        assert!(gc_pointer_press(&mut menus.galactic, None, 0, 0, t, true).is_none());
    }
    // P2's click beside its row changes its side; on its row it readies, then deselects.
    let p = gc_pointer_press(&mut menus.galactic, None, 1, 1, change, true).unwrap();
    step_gc_seats(&mut menus, None, &[p]);
    assert_eq!(state(&menus), [(0, false), (1, false)]);
    let p = gc_pointer_press(&mut menus.galactic, None, 1, 1, GcTarget::Row(1), true).unwrap();
    step_gc_seats(&mut menus, None, &[p]);
    assert_eq!(state(&menus), [(0, false), (1, true)]);
    let p = gc_pointer_press(&mut menus.galactic, None, 1, 1, GcTarget::Row(1), true).unwrap();
    step_gc_seats(&mut menus, None, &[p]);
    assert_eq!(state(&menus), [(0, false), (1, false)]);
    // A hover presses nothing.
    assert!(gc_pointer_press(&mut menus.galactic, None, 1, 1, GcTarget::Row(1), false).is_none());
}

#[test]
fn gc_split_quit_counts_against_the_quitting_seats_side() {
    let (session, _, _) = split_campaign(&[(0, 0), (1, 1), (2, 0), (3, 1)], "quit4");
    // A versus battle: P2 and P4 quitting lose for side 1, P1 and P3 for side 0, whatever
    // the team-0 fallback says.
    for (seat, side) in [(0u8, 0u8), (1, 1), (2, 0), (3, 1)] {
        assert_eq!(session.human_side_for_quit(Some(seat), 0), side);
        assert_eq!(session.human_side_for_quit(Some(seat), 1), side);
    }
    let (session, _, _) = split_campaign(&[(0, 1), (1, 0)], "quit2");
    assert_eq!(session.human_side_for_quit(Some(0), 0), 1);
    assert_eq!(session.human_side_for_quit(Some(1), 1), 0);
    // Co-op: nobody named, the one human side still loses.
    let (session, _, _) = split_campaign(&[(0, 1), (1, 1)], "quit_coop");
    assert_eq!(session.human_side_for_quit(None, 0), 1);
    assert_eq!(session.human_side_for_quit(Some(1), 0), 1);
}

#[test]
fn baked_scenario_keys_list_in_the_ps2_order_then_mods() {
    // The bake writes the scenarios as all/cis/imp/rep, which never match
    // the stock ids (gcw_all, ...). The list must still follow the PS2
    // Configs order, with a mod scenario after the stock four.
    let mut def = test_galaxy_def();
    def.scenarios.clear();
    for (key, era, side) in [
        ("all", "gcw", "all"),
        ("cis", "cw", "cis"),
        ("imp", "gcw", "imp"),
        ("rep", "cw", "rep"),
        ("mod.kotor_mod.kotor", "k", "sit"),
    ] {
        def.scenarios.insert(
            key.into(),
            Scenario {
                era: era.into(),
                name_key: format!("ifs.freeform.{key}"),
                human_side: side.into(),
                holds: Vec::new(),
            },
        );
    }
    let session = GcSession::new_with_def(def, test_installed_maps(), BTreeSet::new(), false);
    let mut ui = GcUiState::default();
    session.sync_ui(&mut ui);
    let ids: Vec<&str> = ui.scenarios.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["all", "cis", "rep", "imp", "mod.kotor_mod.kotor"]);
    let labels: Vec<&str> = ui.scenarios.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Rebels - Galactic Civil War",
            "CIS - Clone Wars",
            "Republic - Clone Wars",
            "Empire - Galactic Civil War",
            "SIT - k",
        ]
    );
    // Custom / Versus Setup and Load follow the scenarios in the ui stack
    // (ui view_tests every_screen_is_a_shared_component_view).
}

#[test]
fn profile_difficulty_maps_to_the_gc_tier() {
    use core::skill::Difficulty::*;
    let tiers: Vec<u8> = [Easy, Normal, Hard, Elite]
        .into_iter()
        .map(gc_tier_from_profile)
        .collect();
    assert_eq!(tiers, [1, 2, 3, 4]);
}

/// Two names of one file (a change of case only, on Windows and macOS; a link
/// here): the save just written is not removed as the old one.
#[cfg(unix)]
#[test]
fn a_replaced_save_that_is_the_same_file_stays() {
    use super::commands::remove_replaced;
    let dir = std::env::temp_dir().join(format!("openbf_gc_same_file_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let [new, same, other] = ["hoth", "Hoth", "Endor"].map(|n| dir.join(format!("{n}.gcs")));
    std::fs::write(&new, b"save").unwrap();
    std::fs::write(&other, b"save").unwrap();
    std::os::unix::fs::symlink(&new, &same).unwrap();
    remove_replaced(&same, &new).unwrap();
    assert!(new.exists() && same.exists());
    remove_replaced(&other, &new).unwrap();
    assert!(new.exists() && !other.exists());
    remove_replaced(&other, &new).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Renaming the profile keeps its saves listed.
#[test]
fn a_renamed_profile_keeps_its_saves() {
    let tmp = std::env::temp_dir().join(format!("openbf_gc_rename_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let store = game::profile::Store::new(tmp.clone());
    let mut profile = store.create("Rex", Default::default()).unwrap();
    let mut gc = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let mut ui = GcUiState::default();
    let start = GcUiCommand::StartScenario {
        scenario_id: "cw_rep".into(),
        difficulty: 2,
    };
    let dir = saves_dir(&tmp, &profile.gc_folder());
    gc.handle_command(start, &mut ui, &dir, "Rex");
    let ids = |dir: &std::path::Path| -> Vec<String> {
        let saves = galactic::list_saves(dir).unwrap();
        saves
            .iter()
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    let before = ids(&dir);
    assert_eq!(before.len(), 1);

    profile.rename("Cody").unwrap();
    assert_eq!(ids(&saves_dir(&tmp, &profile.gc_folder())), before);
    let mut gc = GcSession::new_with_def(
        test_galaxy_def(),
        test_installed_maps(),
        BTreeSet::new(),
        false,
    );
    let load = GcUiCommand::LoadGame {
        save_id: before[0].clone(),
    };
    let dir = saves_dir(&tmp, &profile.gc_folder());
    gc.handle_command(load, &mut ui, &dir, &profile.name);
    assert_eq!(gc.save_id.as_deref(), Some(before[0].as_str()));
    let _ = std::fs::remove_dir_all(&tmp);
}
