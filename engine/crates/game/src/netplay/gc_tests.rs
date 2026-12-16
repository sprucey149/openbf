use std::collections::{BTreeMap, BTreeSet};

use galactic::{
    actions, apply, new_game, next_battle, read_save, CustomSetup, Galaxy, GcAction, GcDifficulty,
    GcSetup, GcSetupKind, LayoutKind, SideController, VictoryRule,
};
use manifest::galactic::{
    AiTuning, Anchor, Body, BodyKind, BonusDef, Card, CardHint, Economy, EraDef, GalaxyDef, Lane,
    LaneEras, MapRef, Scenario, SideDef, Site, SiteMarker, SiteRole, SiteValues, DEFAULT_SKY_WORLD,
    GALAXY_FORMAT,
};

use super::*;

fn make_site(game: &str, code: &str, role: SiteRole) -> Site {
    Site {
        map: MapRef {
            game: game.into(),
            code: code.into(),
        },
        role,
        marker: SiteMarker::Ring,
        values: None,
        tags: Vec::new(),
        links: None,
    }
}

fn test_economy() -> Economy {
    let mut units = BTreeMap::new();
    units.insert("soldier".into(), 0);
    units.insert("pilot".into(), 0);
    units.insert("assault".into(), 40);
    units.insert("sniper".into(), 60);

    let mut cards = BTreeMap::new();
    cards.insert(
        "adrenaline".into(),
        Card {
            order: 0,
            bonus: "energy_boost".into(),
            cost: 20,
            mesh: "card_adrenaline".into(),
            hints: vec![CardHint {
                tag: "any".into(),
                weight: 10,
            }],
        },
    );
    cards.insert(
        "bacta".into(),
        Card {
            order: 1,
            bonus: "bacta_tanks".into(),
            cost: 40,
            mesh: "card_bacta".into(),
            hints: vec![CardHint {
                tag: "con".into(),
                weight: 20,
            }],
        },
    );

    Economy {
        start_credits: 200,
        fleet_cost_step: 100,
        units,
        cards,
        card_slots: 3,
        site_values: SiteValues {
            victory: 50,
            defeat: 20,
            turn: 2,
        },
        base_values: SiteValues {
            victory: 100,
            defeat: 35,
            turn: 6,
        },
        space_values: SiteValues {
            victory: 30,
            defeat: 10,
            turn: 0,
        },
        retired_hold_bonus: Default::default(),
        retired_base_hold_bonus: Default::default(),
    }
}

fn test_bonuses() -> BTreeMap<String, BonusDef> {
    let mut bonuses = BTreeMap::new();
    let mut p1 = BTreeMap::new();
    p1.insert("stamina_mult".into(), 3000);
    bonuses.insert("energy_boost".into(), BonusDef { params: p1 });

    let mut p2 = BTreeMap::new();
    p2.insert("regen_per_sec".into(), 50);
    bonuses.insert("bacta_tanks".into(), BonusDef { params: p2 });
    bonuses
}

fn test_side_def(code: &str) -> SideDef {
    SideDef {
        name_key: format!("common.sides.{code}.name"),
        fleet_name_key: format!("common.sides.{code}.fleet"),
        base_name_key: format!("common.sides.{code}.base"),
        fleet_class: format!("{code}_fleet"),
        fleet_icon: format!("{code}_fleet_icon"),
        fleet_stroke: format!("{code}_fleet_stroke"),
        fleet_explosion: format!("{code}_fleet_exp"),
    }
}

/// Synthetic galaxy with BF2 + BF1 sites including Bespin (`bes`) and Rhen Var (`rhn`).
fn bf1_bf2_galaxy_def() -> GalaxyDef {
    let mut bodies = BTreeMap::new();

    // Hoth (BF1 + BF2 + Space)
    let mut hot_sites = BTreeMap::new();
    hot_sites.insert(
        "bf2.hot1".into(),
        make_site("bf2", "hot1", SiteRole::Ground),
    );
    hot_sites.insert(
        "bf1.hot1".into(),
        make_site("bf1", "hot1", SiteRole::Ground),
    );
    hot_sites.insert("bf2.spa8".into(), make_site("bf2", "spa8", SiteRole::Space));
    bodies.insert(
        "hot".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Hoth".into(),
            name_key: Some("planetname.hot".into()),
            anchor: Anchor::Entity("hot".into()),
            model: Some("gal_prp_hoth".into()),
            sky_world: "hot".into(),
            retired_hold_bonus: Default::default(),
            sites: hot_sites,
        },
    );

    // Tatooine (BF1 + BF2 + Orbital + Space)
    let mut tat_sites = BTreeMap::new();
    tat_sites.insert(
        "bf2.tat2".into(),
        make_site("bf2", "tat2", SiteRole::Ground),
    );
    tat_sites.insert(
        "bf1.tat1".into(),
        make_site("bf1", "tat1", SiteRole::Ground),
    );
    tat_sites.insert(
        "bf2.tan1".into(),
        make_site("bf2", "tan1", SiteRole::Orbital),
    );
    tat_sites.insert("bf2.spa9".into(), make_site("bf2", "spa9", SiteRole::Space));
    bodies.insert(
        "tat".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Tatooine".into(),
            name_key: Some("planetname.tat".into()),
            anchor: Anchor::Entity("tat".into()),
            model: Some("gal_prp_tatooine".into()),
            sky_world: "tat".into(),
            retired_hold_bonus: Default::default(),
            sites: tat_sites,
        },
    );

    // Endor (BF1 + BF2)
    let mut end_sites = BTreeMap::new();
    end_sites.insert(
        "bf2.end1".into(),
        make_site("bf2", "end1", SiteRole::Ground),
    );
    end_sites.insert(
        "bf1.end1".into(),
        make_site("bf1", "end1", SiteRole::Ground),
    );
    bodies.insert(
        "end".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Endor".into(),
            name_key: Some("planetname.end".into()),
            anchor: Anchor::Entity("end".into()),
            model: Some("gal_prp_endormoon".into()),
            sky_world: "end".into(),
            retired_hold_bonus: Default::default(),
            sites: end_sites,
        },
    );

    // Yavin 4 (BF1 + BF2 + Space)
    let mut yav_sites = BTreeMap::new();
    yav_sites.insert(
        "bf2.yav1".into(),
        make_site("bf2", "yav1", SiteRole::Ground),
    );
    yav_sites.insert(
        "bf1.yav1".into(),
        make_site("bf1", "yav1", SiteRole::Ground),
    );
    yav_sites.insert("bf2.spa1".into(), make_site("bf2", "spa1", SiteRole::Space));
    bodies.insert(
        "yav".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Yavin 4".into(),
            name_key: Some("planetname.yav".into()),
            anchor: Anchor::Entity("yav".into()),
            model: Some("gal_prp_yavin".into()),
            sky_world: "yav".into(),
            retired_hold_bonus: Default::default(),
            sites: yav_sites,
        },
    );

    // Bespin (BF1-only)
    let mut bes_sites = BTreeMap::new();
    bes_sites.insert(
        "bf1.bes1".into(),
        make_site("bf1", "bes1", SiteRole::Ground),
    );
    bes_sites.insert(
        "bf1.bes2".into(),
        make_site("bf1", "bes2", SiteRole::Ground),
    );
    bodies.insert(
        "bes".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Bespin".into(),
            name_key: None,
            anchor: Anchor::Slot("star01".into()),
            model: None,
            sky_world: DEFAULT_SKY_WORLD.into(),
            retired_hold_bonus: Default::default(),
            sites: bes_sites,
        },
    );

    // Rhen Var (BF1-only)
    let mut rhn_sites = BTreeMap::new();
    rhn_sites.insert(
        "bf1.rhn1".into(),
        make_site("bf1", "rhn1", SiteRole::Ground),
    );
    rhn_sites.insert(
        "bf1.rhn2".into(),
        make_site("bf1", "rhn2", SiteRole::Ground),
    );
    bodies.insert(
        "rhn".into(),
        Body {
            kind: BodyKind::Planet,
            name: "Rhen Var".into(),
            name_key: None,
            anchor: Anchor::Slot("star16".into()),
            model: None,
            sky_world: DEFAULT_SKY_WORLD.into(),
            retired_hold_bonus: Default::default(),
            sites: rhn_sites,
        },
    );

    // Star node
    bodies.insert(
        "star02".into(),
        Body {
            kind: BodyKind::Star,
            name: "Star 02".into(),
            name_key: None,
            anchor: Anchor::Entity("star02".into()),
            model: None,
            sky_world: DEFAULT_SKY_WORLD.into(),
            retired_hold_bonus: Default::default(),
            sites: BTreeMap::new(),
        },
    );

    let lanes = vec![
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
            b: "star02".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "tat".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "hot".into(),
            b: "star02".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "hot".into(),
            b: "tat".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "rhn".into(),
            b: "yav".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "rhn".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "tat".into(),
            b: "yav".into(),
            eras: LaneEras::All,
        },
        Lane {
            a: "end".into(),
            b: "yav".into(),
            eras: LaneEras::All,
        },
    ];

    let mut side_defs = BTreeMap::new();
    side_defs.insert("all".into(), test_side_def("all"));
    side_defs.insert("imp".into(), test_side_def("imp"));

    let mut bases = BTreeMap::new();
    bases.insert("all".into(), "bf2.hot1".into());
    bases.insert("imp".into(), "bf2.end1".into());

    let mut starts = BTreeMap::new();
    starts.insert("all".into(), vec!["hot".into()]);
    starts.insert("imp".into(), vec!["end".into()]);

    let mut eras = BTreeMap::new();
    eras.insert(
        "gcw".into(),
        EraDef {
            sides: ["all".into(), "imp".into()],
            side_defs,
            bases,
            starts,
            site_values: BTreeMap::new(),
        },
    );

    let mut scenarios = BTreeMap::new();
    scenarios.insert(
        "all".into(),
        Scenario {
            era: "gcw".into(),
            name_key: "gc.all".into(),
            human_side: "all".into(),
            holds: vec!["hot".into()],
        },
    );

    GalaxyDef {
        format: GALAXY_FORMAT,
        scene: "bf2_gal1".into(),
        bodies,
        lanes,
        eras,
        scenarios,
        economy: test_economy(),
        bonuses: test_bonuses(),
        ai: AiTuning {
            turn_count: 1,
            fleet_score: 10,
            enemy_value_scale_permille: 1000,
            threat_scale_permille: 500,
            aggression_permille: 1000,
        },
    }
}

fn bf2_only_manifest() -> ContentManifest {
    ContentManifest {
        maps: [
            "bf2_hot1", "bf2_tat2", "bf2_tan1", "bf2_end1", "bf2_yav1", "bf2_spa1", "bf2_spa8",
            "bf2_spa9",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        games: ["bf2"].into_iter().map(String::from).collect(),
        addon_heroes: false,
        active_mods: Vec::new(),
        override_digest: String::new(),
        target: "linux-x86_64".into(),
    }
}

fn bf1_and_bf2_manifest() -> ContentManifest {
    let mut m = bf2_only_manifest();
    m.games.insert("bf1".into());
    for k in [
        "bf1_bes1", "bf1_bes2", "bf1_rhn1", "bf1_rhn2", "bf1_hot1",
        "tat1", // legacy BF1 Dune Sea key
        "bf1_end1", "bf1_yav1",
    ] {
        m.maps.insert(k.into());
    }
    m
}

fn default_setup() -> GcSetup {
    GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 42,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    }
}

#[test]
fn bf1_plus_bf2_host_intersected_with_bf2_only_peer_drops_bespin_rhen_var_and_bf1_sites() {
    let def = bf1_bf2_galaxy_def();
    let host_content = bf1_and_bf2_manifest();
    let peer_content = bf2_only_manifest();

    // Confirm host alone DOES include Bespin, Rhen Var, and BF1 sites.
    let host_maps = installed_maps_from_content(&host_content);
    let host_only_galaxy = Galaxy::build(&def, "gcw", &host_maps).expect("host galaxy");
    assert!(host_only_galaxy.bodies.contains_key("bes"));
    assert!(host_only_galaxy.bodies.contains_key("rhn"));
    assert!(host_only_galaxy.find_site("bf1.tat1").is_some());

    // Intersect host (BF1+BF2) with peer (BF2-only).
    let common = ContentManifest::intersect([&host_content, &peer_content]);
    let installed = installed_maps_from_content(&common);
    assert!(installed.iter().all(|m| m.game != "bf1"));

    let galaxy = Galaxy::build(&def, "gcw", &installed).expect("intersected galaxy");
    assert!(!galaxy.bodies.contains_key("bes"), "Bespin must be dropped");
    assert!(
        !galaxy.bodies.contains_key("rhn"),
        "Rhen Var must be dropped"
    );
    for body in galaxy.bodies.values() {
        for (site_id, site) in &body.sites {
            assert_ne!(
                site.map.game, "bf1",
                "BF1 site {site_id} must not exist in intersected galaxy"
            );
        }
    }

    // Start a campaign on the intersected galaxy and verify no legal move can launch on BF1 content.
    let mut state = new_game(&def, &installed, default_setup(), "test-build").expect("new_game");
    let legal = actions(&state);
    for action in &legal {
        if let GcAction::Move {
            land: Some(site_id),
            ..
        } = action
        {
            let (_, _, site) = state.galaxy.find_site(site_id).expect("site exists");
            assert_ne!(
                site.map.game, "bf1",
                "legal move must never target BF1 site"
            );
        }
    }
    let attack = legal
        .into_iter()
        .find(|a| matches!(a, GcAction::Move { land: Some(_), .. }))
        .expect("should have a landing move");
    apply(&mut state, attack).expect("apply attack");
    let battle = next_battle(&state).expect("battle queued");
    assert_ne!(battle.map.game, "bf1");
    assert!(peer_can_play_battle(&peer_content, &battle));
}

#[test]
fn late_joiner_missing_site_map_is_benched() {
    let def = bf1_bf2_galaxy_def();
    let full_maps = installed_maps_from_content(&bf1_and_bf2_manifest());
    let mut state = new_game(&def, &full_maps, default_setup(), "test-build").expect("new_game");

    // Move fleet from hot -> bes and land on bf1.bes1.
    apply(
        &mut state,
        GcAction::Move {
            from: "hot".into(),
            to: "bes".into(),
            land: Some("bf1.bes1".into()),
        },
    )
    .expect("attack Bespin");
    let battle = next_battle(&state).expect("pending battle on bf1.bes1");
    assert_eq!(battle.map.game, "bf1");
    assert_eq!(battle.map.code, "bes1");

    let late_joiner = bf2_only_manifest();
    assert!(
        !peer_can_play_battle(&late_joiner, &battle),
        "BF2-only late joiner must be benched for a Bespin battle"
    );
    assert!(bench_notice_text(&battle).contains("bf1_bes1"));
}

/// The P7 worst case: 18 stock bodies plus 141 mod frontier bodies, started.
fn max_galaxy_state() -> GcState {
    let mut def = bf1_bf2_galaxy_def();
    let mut installed = installed_maps_from_content(&bf1_and_bf2_manifest());

    // Expand stock bodies to 18 total (bf1_bf2_galaxy_def has 7; add 11 more).
    let mut prev = "yav".to_owned();
    for i in 0..11 {
        let body_id = format!("stk{i:02}");
        let code = format!("stk{i:02}");
        let site_id = format!("bf2.{code}");
        let mut sites = BTreeMap::new();
        sites.insert(site_id, make_site("bf2", &code, SiteRole::Ground));
        def.bodies.insert(
            body_id.clone(),
            Body {
                kind: BodyKind::Planet,
                name: format!("Stock Planet {i:02}"),
                name_key: Some(format!("planetname.{body_id}")),
                anchor: Anchor::Pos([i as f32 * 2.0, 0.0, 1.0]),
                model: Some(format!("gal_prp_stk{i:02}")),
                sky_world: DEFAULT_SKY_WORLD.into(),
                retired_hold_bonus: Default::default(),
                sites,
            },
        );
        installed.insert(MapRef {
            game: "bf2".into(),
            code,
        });
        let (a, b) = if prev < body_id {
            (prev.clone(), body_id.clone())
        } else {
            (body_id.clone(), prev.clone())
        };
        def.lanes.push(Lane {
            a,
            b,
            eras: LaneEras::All,
        });
        prev = body_id;
    }

    // Add 141 mod frontier bodies (total 18 + 141 = 159 bodies).
    for i in 0..141 {
        let mod_id = format!("modpack_{i:03}");
        let code = format!("m{i:03}");
        let body_id = format!("frontier_{i:03}");
        let site_id = format!("mod.{mod_id}.{code}");
        let mut sites = BTreeMap::new();
        sites.insert(
            site_id,
            make_site(&format!("mod:{mod_id}"), &code, SiteRole::Ground),
        );
        def.bodies.insert(
            body_id.clone(),
            Body {
                kind: BodyKind::Planet,
                name: format!("Frontier World {i:03}"),
                name_key: None,
                anchor: Anchor::Pos([
                    24.0 * (i as f32 * 0.7).cos(),
                    0.0,
                    24.0 * (i as f32 * 0.7).sin(),
                ]),
                model: None,
                sky_world: DEFAULT_SKY_WORLD.into(),
                retired_hold_bonus: Default::default(),
                sites,
            },
        );
        installed.insert(MapRef {
            game: format!("mod:{mod_id}"),
            code,
        });
        let (a, b) = if prev < body_id {
            (prev.clone(), body_id.clone())
        } else {
            (body_id.clone(), prev.clone())
        };
        def.lanes.push(Lane {
            a,
            b,
            eras: LaneEras::All,
        });
        prev = body_id;
    }

    assert_eq!(def.bodies.len(), 18 + 141);

    let setup = GcSetup {
        kind: GcSetupKind::Custom(CustomSetup {
            era: "gcw".into(),
            layout: LayoutKind::Fixed,
            victory: VictoryRule::TotalConquest,
            include_mod_sites: true,
        }),
        victory: VictoryRule::TotalConquest,
        difficulty: GcDifficulty::Normal,
        seed: 99,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    let state = new_game(&def, &installed, setup, "max-test").expect("max galaxy new_game");
    assert_eq!(state.galaxy.bodies.len(), 18 + 141);
    state
}

#[test]
fn lan_gc_needs_the_explicit_opt_in() {
    assert_eq!(LAN_GC_ENV, "OPENBF_LAN_GC");
    assert!(!lan_gc_flag(None));
    assert!(!lan_gc_flag(Some("")));
    assert!(!lan_gc_flag(Some("0")));
    assert!(!lan_gc_flag(Some("true")));
    assert!(lan_gc_flag(Some("1")));
}

#[test]
fn a_lan_battle_without_an_outcome_is_lost_by_the_side_that_ended_it() {
    // A decided round maps the winning mission team to its GC side.
    assert_eq!(lan_battle_winner(Some(0), [1, 0], Some(0)), 1);
    assert_eq!(lan_battle_winner(Some(1), [1, 0], Some(0)), 0);
    // No outcome: the host's side loses, attacker or defender.
    assert_eq!(lan_battle_winner(None, [0, 1], Some(0)), 1);
    assert_eq!(lan_battle_winner(None, [0, 1], Some(1)), 0);
    // A host on no side: mission team 0's side loses, as in single player.
    assert_eq!(lan_battle_winner(None, [1, 0], None), 0);
    assert_eq!(lan_battle_winner(None, [0, 1], None), 1);
}

fn seat(slot: u8, machine: u8, name: &str, side: u8) -> GcLanSeat {
    GcLanSeat {
        slot,
        machine,
        name: name.into(),
        side,
        ready: false,
    }
}

/// A small deterministic generator for the lossy links below.
struct Lcg(u64);

impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A realistic lobby DTO: 181 map keys (stock plus mods) and 16 players.
fn big_lobby_state() -> crate::netplay::lobby::LobbyState {
    let ia = ui::shell::InstantAction::new(
        Vec::new(),
        ui::shell::IaTexts::new(&|_, e| e.to_owned()),
        ui::shell::SessionOptions::default(),
    );
    let mut s = crate::netplay::lobby::LobbyState::from_ia(&ia);
    s.maps = (0..181)
        .map(|i| format!("mod_modpack_{i:03}__m{i:03}"))
        .collect();
    s.roster = (0..16)
        .map(|i| crate::netplay::lobby::LobbyPlayer {
            slot: i,
            machine: i,
            name: format!("Player With A Long Name {i:02}"),
            ping_ms: Some(40),
            addon: true,
            team: None,
        })
        .collect();
    s.message = Some("x".repeat(120));
    s
}

/// The host's envelope for `state`, the chunk `sender` puts in it at `now_s`.
fn envelope_for(state: &GcState, sender: &mut GalaxySender, now_s: f64) -> GcEnvelope {
    let (m, tally) = wire_state(state);
    GcEnvelope {
        phase: GcLanPhase::Playing,
        digest: sender.digest().to_owned(),
        chunks: sender.total(),
        chunk: sender.chunk_at(now_s),
        seats: (0..16)
            .map(|i| GcLanSeat {
                ready: true,
                ..seat(i, i, &format!("Player {i}"), i % 2)
            })
            .collect(),
        seq: 1,
        state: Some(Box::new(m)),
        tally,
        card_picked: [false, false],
        result: None,
    }
}

#[test]
fn bf1_host_and_bf2_only_peer_launch_no_battle_on_bf1_content() {
    // The intersected galaxy has no BF1 site, so the AI and the rules never
    // queue a battle the BF2-only peer lacks, across a long campaign.
    let def = bf1_bf2_galaxy_def();
    let common = ContentManifest::intersect([&bf1_and_bf2_manifest(), &bf2_only_manifest()]);
    let installed = installed_maps_from_content(&common);
    let mut state = new_game(&def, &installed, default_setup(), "test-build").expect("new_game");
    state.sides[0].controller = SideController::Ai;
    let mut rng = Lcg(5);
    for _ in 0..200 {
        if state.winner.is_some() {
            break;
        }
        if let Some(battle) = next_battle(&state) {
            assert_ne!(battle.map.game, "bf1");
            assert!(peer_can_play_battle(&bf2_only_manifest(), &battle));
            let winner = u8::from(rng.unit() < 0.5);
            galactic::apply_outcome(&mut state, galactic::GcOutcome { winner }).expect("outcome");
        } else {
            galactic::ai_turn(&mut state).expect("ai turn");
        }
    }
}

#[test]
fn the_lowest_human_on_a_side_commands_and_a_leaving_machine_hands_over_or_to_the_ai() {
    let def = bf1_bf2_galaxy_def();
    let maps = installed_maps_from_content(&bf2_only_manifest());
    let mut state = new_game(&def, &maps, default_setup(), "test-build").expect("new_game");
    // Host (slot 0) and guest machine 2's second player (slot 3) on side 0;
    // guest machine 2's first player (slot 2) on side 1.
    let mut host = GcLanHost::new(vec![
        seat(3, 2, "Guest B", 0),
        seat(0, 0, "Host", 0),
        seat(2, 2, "Guest A", 1),
    ]);
    assert_eq!(host.commanders(), [Some(0), Some(2)]);
    host.apply_controllers(&mut state);
    assert_eq!(state.sides[0].controller, SideController::LanCommander(0));
    assert_eq!(state.sides[1].controller, SideController::LanCommander(2));
    assert_eq!(state.seats.get("Guest A"), Some(&1));

    // Side 0's turn: only the host's machine may act; machine 2 holds side
    // 1's command (and a non-commander seat on side 0) and is refused.
    assert_eq!(state.active_side, 0);
    assert!(host.authorize(&state, 0, &GcAction::Skip).is_ok());
    assert!(host.authorize(&state, 2, &GcAction::Skip).is_err());
    // Card picks go by the card's side, so both commanders pick at once.
    let pick1 = GcAction::PlayCard {
        side: 1,
        slot: None,
    };
    assert!(host.authorize(&state, 2, &pick1).is_ok());
    assert!(host.authorize(&state, 0, &pick1).is_err());
    assert!(host
        .authorize(
            &state,
            0,
            &GcAction::PlayCard {
                side: 2,
                slot: None
            }
        )
        .is_err());

    // Machine 2 leaves: side 1 has no human left and goes to the AI.
    assert_eq!(host.remove_machine(2), BTreeSet::from([0, 1]));
    host.apply_controllers(&mut state);
    assert_eq!(host.commanders(), [Some(0), None]);
    assert_eq!(state.sides[1].controller, SideController::Ai);
    assert!(host.authorize(&state, 2, &pick1).is_err());

    // A second human on the host's side takes command when the first goes.
    host.seat(seat(5, 5, "Guest C", 0));
    host.seat(seat(1, 0, "Host P2", 0));
    assert_eq!(host.commanders(), [Some(0), None]);
    assert!(host.set_side(0, 1));
    assert_eq!(host.commanders(), [Some(1), Some(0)]);
    host.apply_controllers(&mut state);
    assert_eq!(state.sides[1].controller, SideController::LanCommander(0));
}

#[test]
fn peer_saves_one_fork_copy_per_campaign_and_reloads_it_solo() {
    let def = bf1_bf2_galaxy_def();
    let maps = installed_maps_from_content(&bf2_only_manifest());
    let mut state = new_game(&def, &maps, default_setup(), "test-build").expect("new_game");
    let host = GcLanHost::new(vec![seat(0, 0, "Host", 1), seat(1, 1, "Guest", 0)]);
    host.apply_controllers(&mut state);
    let mut sender = GalaxySender::new(&state.galaxy).expect("sender");
    sender.add_machine(1);
    let mut peer = GcLanPeer::new("test-build");
    let mut t = 0.0;
    while !peer.has_galaxy() {
        peer.on_envelope(envelope_for(&state, &mut sender, t))
            .expect("envelope");
        if let Some(GcRequest::GcGalaxy { digest, missing }) = peer.due_report(t) {
            sender.on_report(1, &digest, &missing);
        }
        t += 0.2;
        assert!(t < 60.0, "galaxy never arrived");
    }
    galactic::apply(&mut state, GcAction::Skip).expect("skip");
    peer.on_envelope(envelope_for(&state, &mut sender, t))
        .expect("state");

    let dir = std::env::temp_dir().join(format!("openbf_gc_lan_peer_fork_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = peer
        .save_fork_copy(&dir, "Host Alpha", Some(0))
        .expect("fork");
    // A later turn overwrites the same file: one per host and campaign.
    galactic::apply(&mut state, GcAction::Skip).expect("skip");
    peer.on_envelope(envelope_for(&state, &mut sender, t))
        .expect("state");
    let again = peer
        .save_fork_copy(&dir, "Host Alpha", Some(0))
        .expect("fork");
    assert_eq!(path, again);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(
        path.file_name().and_then(|n| n.to_str()),
        Some("lan_host_alpha_all.gcs")
    );

    let reloaded = read_save(&path).expect("reload fork copy solo");
    assert_eq!(reloaded.galaxy.digest, state.galaxy.digest);
    assert_eq!(reloaded.turn, state.turn);
    assert_eq!(reloaded.sides[0].controller, SideController::Local(vec![0]));
    assert_eq!(reloaded.sides[1].controller, SideController::Ai);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn galaxy_reaches_every_guest_over_a_lossy_coalescing_lobby_link() {
    // The net core sends the latest lobby state at most every 100 ms; here
    // a third of those sends and of the guests' reports are lost as well, a
    // guest joins late, and the host's frames come every 16 ms. Every guest
    // must end with the galaxy and the host must stop sending chunks.
    let mut state = max_galaxy_state();
    // Real mod bodies carry varied names and paths; give the synthetic ones
    // text that does not compress away, so the galaxy spans several chunks.
    let mut noise = Lcg(99);
    for body in state.galaxy.bodies.values_mut() {
        body.name = (0..48)
            .map(|_| format!("{:x}", (noise.unit() * 16.0) as u8))
            .collect();
    }
    state.galaxy.digest = state.galaxy.compute_digest().expect("digest");
    state.header.galaxy_digest = state.galaxy.digest.clone();
    let mut sender = GalaxySender::new(&state.galaxy).expect("sender");
    assert!(sender.total() > 1, "the galaxy spans several chunks");
    let mut peers = [GcLanPeer::new("b"), GcLanPeer::new("b")];
    let join_ms = [0u64, 4000];
    let mut joined = [false, false];
    let mut rng = Lcg(17);
    let mut last_send = 0u64;
    let mut done_at = None;
    let base = big_lobby_state();
    let mut now_ms = 0u64;
    while now_ms < 120_000 {
        let now_s = now_ms as f64 / 1000.0;
        for (i, p) in joined.iter_mut().enumerate() {
            if !*p && now_ms >= join_ms[i] {
                *p = true;
                sender.add_machine(i as u8 + 1);
            }
        }
        // The host's frame: its whole lobby state, the latest only.
        let mut lobby = base.clone();
        lobby.gc = Some(envelope_for(&state, &mut sender, now_s));
        let bytes = lobby.encode();
        assert!(
            bytes.len() <= net::msg::MAX_LOBBY,
            "lobby {} bytes",
            bytes.len()
        );
        // The net core's 100 ms send of the latest state, lossy here.
        if now_ms >= last_send + 100 {
            last_send = now_ms;
            {
                for (i, peer) in peers.iter_mut().enumerate() {
                    if !joined[i] || rng.unit() < 0.33 {
                        continue;
                    }
                    let lobby =
                        crate::netplay::lobby::LobbyState::decode(&bytes).expect("decode lobby");
                    peer.on_envelope(lobby.gc.expect("envelope"))
                        .expect("envelope");
                }
            }
        }
        for (i, peer) in peers.iter_mut().enumerate() {
            if let Some(req) = peer.due_report(now_s) {
                let wire = req.encode().expect("report fits a request");
                if rng.unit() < 0.33 {
                    continue;
                }
                if let GcRequest::GcGalaxy { digest, missing } =
                    GcRequest::decode(&wire).expect("decode")
                {
                    sender.on_report(i as u8 + 1, &digest, &missing);
                }
            }
        }
        if peers.iter().all(GcLanPeer::has_galaxy) && sender.complete() && done_at.is_none() {
            done_at = Some(now_ms);
        }
        if done_at.is_some_and(|t| now_ms > t + 1000) {
            break;
        }
        now_ms += 16;
    }
    let done = done_at.expect("every guest gets the galaxy and says so");
    assert!(done < 60_000, "took {done} ms");
    for p in &peers {
        assert_eq!(p.galaxy(), Some(&state.galaxy));
    }
    // Delivered: the host sends no more chunks.
    assert_eq!(sender.chunk_at(now_ms as f64 / 1000.0 + 1.0), None);
}

#[test]
fn a_restarted_delivery_stops_once_a_guest_that_holds_the_galaxy_says_so() {
    let def = bf1_bf2_galaxy_def();
    let maps = installed_maps_from_content(&bf2_only_manifest());
    let state = new_game(&def, &maps, default_setup(), "test-build").expect("new_game");
    let mut sender = GalaxySender::new(&state.galaxy).expect("sender");
    sender.add_machine(1);
    let mut peer = GcLanPeer::new("b");
    let mut t = 0.0;
    while !peer.has_galaxy() {
        peer.on_envelope(envelope_for(&state, &mut sender, t))
            .unwrap();
        if let Some(GcRequest::GcGalaxy { digest, missing }) = peer.due_report(t) {
            sender.on_report(1, &digest, &missing);
        }
        t += 0.2;
    }
    // A fresh sender (the host resumed the same campaign) knows nothing: it
    // sends chunks again until the guest's repeated report arrives.
    let mut sender = GalaxySender::new(&state.galaxy).expect("sender");
    sender.add_machine(1);
    let mut sent = 0;
    for _ in 0..50 {
        let env = envelope_for(&state, &mut sender, t);
        sent += usize::from(env.chunk.is_some());
        peer.on_envelope(env).unwrap();
        if let Some(GcRequest::GcGalaxy { digest, missing }) = peer.due_report(t) {
            assert!(missing.is_empty());
            sender.on_report(1, &digest, &missing);
        }
        t += 0.2;
    }
    assert!(sender.complete());
    assert!(sent <= 10, "{sent} chunks after the guest held the galaxy");
}

#[test]
fn reassembler_takes_chunks_in_any_order_and_refuses_bad_ones() {
    let state = max_galaxy_state();
    let chunks = galaxy_chunks(&state.galaxy).expect("chunks");
    let total = chunks.len() as u16;
    let mut r = GalaxyReassembler::new();
    r.expect(&state.galaxy.digest, total).unwrap();
    let mut got = None;
    for c in chunks.iter().rev() {
        assert!(got.is_none());
        got = r.push(c).expect("push");
        // A repeat is ignored.
        if got.is_none() {
            assert_eq!(r.push(c).expect("repeat"), None);
        }
    }
    assert_eq!(got.as_ref(), Some(&state.galaxy));

    // A count past the cap is refused before anything is stored.
    assert!(r.expect("d", MAX_GALAXY_CHUNKS + 1).is_err());
    assert!(r.expect("d", 0).is_err());
    // An oversized or out-of-range chunk is refused.
    r.expect("d", 2).unwrap();
    let big = GalaxyChunk {
        index: 0,
        data: "00".repeat(MAX_GALAXY_CHUNK_BYTES + 1),
    };
    assert!(r.push(&big).is_err());
    let far = GalaxyChunk {
        index: 2,
        data: "00".into(),
    };
    assert!(r.push(&far).is_err());
    let bad_hex = GalaxyChunk {
        index: 0,
        data: "zz".into(),
    };
    assert!(r.push(&bad_hex).is_err());

    // The right chunks announced under another digest are refused.
    let mut r = GalaxyReassembler::new();
    r.expect(&"0".repeat(64), total).unwrap();
    let mut last = Ok(None);
    for c in &chunks {
        last = r.push(c);
    }
    assert!(last.is_err(), "corrupted digest must be rejected");
}

#[test]
fn a_long_campaign_on_the_largest_galaxy_fits_one_lobby_state() {
    let mut state = max_galaxy_state();
    state.sides[0].controller = SideController::Ai;
    state.sides[1].controller = SideController::Ai;
    let mut rng = Lcg(3);
    let mut turns = 0;
    while turns < 300 && state.winner.is_none() {
        if state.pending.is_some() {
            for side in 0..2u8 {
                let slot = galactic::choose_battle_card(&mut state, side);
                let _ = galactic::apply(&mut state, GcAction::PlayCard { side, slot });
            }
            let winner = u8::from(rng.unit() < 0.5);
            galactic::apply_outcome(&mut state, galactic::GcOutcome { winner }).expect("outcome");
        } else {
            galactic::ai_turn(&mut state).expect("ai turn");
            turns += 1;
        }
    }
    // However the campaign went, its log grows to hundreds of battles.
    while state.log.len() < 600 {
        state.log.push(galactic::state::BattleLogEntry {
            turn: 900 + state.log.len() as u32,
            kind: galactic::BattleKind::Ground,
            body: "frontier_140".into(),
            site: Some("mod.modpack_140.m140".into()),
            attacker: 0,
            winner: (state.log.len() % 2) as u8,
        });
    }
    let mut sender = GalaxySender::new(&state.galaxy).expect("sender");
    sender.add_machine(1);
    let env = envelope_for(&state, &mut sender, 0.0);
    assert!(env.chunk.is_some(), "a chunk rides beside the state");
    let st = env.state.as_deref().unwrap();
    assert_eq!(st.log.len(), LAN_LOG_KEEP);
    assert_eq!(st.log.last(), state.log.last());
    assert_eq!(env.tally.battles, 600);
    assert_eq!(env.tally.wins[0] + env.tally.wins[1], 600);
    let mut lobby = big_lobby_state();
    lobby.gc = Some(env.clone());
    let bytes = lobby.encode();
    assert!(
        bytes.len() <= net::msg::MAX_LOBBY,
        "lobby state with a long campaign is {} bytes (max {})",
        bytes.len(),
        net::msg::MAX_LOBBY
    );
    let back = crate::netplay::lobby::LobbyState::decode(&bytes).expect("decode");
    assert_eq!(back.gc, Some(env));
}

#[test]
fn every_gc_request_fits_a_request_and_none_reads_as_a_game_request() {
    let variants = [
        GcRequest::GcAction(GcAction::BuyUnit {
            unit: "assault".into(),
        }),
        GcRequest::GcAction(GcAction::BuyCard {
            card: "adrenaline".into(),
        }),
        GcRequest::GcAction(GcAction::BuildFleet {
            body: "frontier_140".into(),
        }),
        GcRequest::GcAction(GcAction::Move {
            from: "frontier_139".into(),
            to: "frontier_140".into(),
            land: Some("mod.modpack_140.m140".into()),
        }),
        GcRequest::GcAction(GcAction::Land {
            body: "frontier_140".into(),
            site: "mod.modpack_140.m140".into(),
        }),
        GcRequest::GcAction(GcAction::Push {
            from_site: "bf2.tat2".into(),
            to_site: "bf2.tan1".into(),
        }),
        GcRequest::GcAction(GcAction::Skip),
        GcRequest::GcAction(GcAction::PlayCard {
            side: 0,
            slot: Some(2),
        }),
        GcRequest::GcGalaxy {
            digest: "f".repeat(64),
            missing: (0..GcRequest::MAX_MISSING as u16)
                .map(|i| i + 190)
                .collect(),
        },
        GcRequest::GcSide {
            slot: 7,
            side: 1,
            ready: true,
        },
    ];
    for req in variants {
        let wire = req.encode().expect("encode");
        assert!(
            wire.len() < net::msg::MAX_REQUEST,
            "{req:?}: {} bytes",
            wire.len()
        );
        assert_eq!(GcRequest::decode(&wire).expect("decode"), req);
        assert!(crate::netplay::GameRequest::decode(&wire).is_none());
    }
    let game = crate::netplay::GameRequest::CheatToggle {
        slot: 1,
        id: 2,
        on: true,
    };
    assert!(GcRequest::decode(&game.encode()).is_err());
}

#[test]
fn each_machine_readies_its_own_seats_and_the_host_may_start_once_all_are_ready() {
    let mut host = GcLanHost::new(vec![
        seat(0, 0, "Host", 0),
        seat(2, 2, "Guest A", 0),
        seat(3, 2, "Guest B", 0),
    ]);
    assert!(!host.all_ready());
    // A guest's pick for its own seat, through the wire: moved, then ready.
    let wire = GcRequest::GcSide {
        slot: 2,
        side: 1,
        ready: true,
    }
    .encode()
    .expect("encode");
    let GcRequest::GcSide { slot, side, ready } = GcRequest::decode(&wire).expect("decode") else {
        panic!("not a side pick");
    };
    assert!(host.pick(2, slot, side, ready));
    assert_eq!(host.side_of(2), Some(1));
    // Another machine's seat is not its to move or ready.
    assert!(!host.pick(2, 0, 1, true));
    assert!(!host.pick(0, 3, 1, true));
    assert_eq!(host.side_of(0), Some(0));
    // A ready seat's side is fixed until it deselects.
    assert!(!host.set_side(2, 0));
    assert!(host.pick(2, 2, 0, false));
    assert_eq!(host.side_of(2), Some(0));
    assert!(host.pick(2, 2, 1, true));
    // Not all ready: the host does not start.
    assert!(host.pick(2, 3, 1, true));
    assert!(!host.all_ready());
    assert!(host.pick(0, 0, 0, true));
    assert!(host.all_ready());
    // The seats and their ready reach every guest in the envelope.
    let env = GcEnvelope {
        phase: GcLanPhase::Sides,
        seats: host.seats().to_vec(),
        ..GcEnvelope::setup()
    };
    let mut lobby = big_lobby_state();
    lobby.gc = Some(env.clone());
    let back = crate::netplay::lobby::LobbyState::decode(&lobby.encode()).expect("decode");
    assert_eq!(back.gc, Some(env));
    // A late machine is not ready; the sides screen opening again clears everyone.
    host.seat(seat(5, 5, "Late", 1));
    assert!(!host.all_ready());
    host.clear_ready();
    assert!(host.seats().iter().all(|s| !s.ready));
}
