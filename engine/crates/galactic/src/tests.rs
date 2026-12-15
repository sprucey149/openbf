use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use manifest::galactic::{
    AiTuning, Anchor, Body, BodyKind, BonusDef, Card, CardHint, Economy, EraDef, GalaxyDef, Lane,
    LaneEras, MapRef, Scenario, SideDef, Site, SiteMarker, SiteRole, SiteValues, GALAXY_FORMAT,
};

mod mods;
mod rules;
mod save;
mod state;

/// Locate the baked `galactic/galaxy.ron` if present in the workspace.
pub fn baked_galaxy_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets_baked/galactic/galaxy.ron")
}

/// All `MapRef`s present in a `GalaxyDef`.
pub fn all_maps(def: &GalaxyDef) -> BTreeSet<MapRef> {
    def.bodies
        .values()
        .flat_map(|b| b.sites.values().map(|s| s.map.clone()))
        .collect()
}

/// Compact synthetic 18-body-capable or 6-body deterministic test `GalaxyDef`.
pub fn synthetic_def() -> GalaxyDef {
    let mut bodies = BTreeMap::new();
    let make_site = |game: &str, code: &str, role: SiteRole| Site {
        map: MapRef {
            game: game.into(),
            code: code.into(),
        },
        role,
        marker: SiteMarker::Ring,
        values: None,
        tags: Vec::new(),
        links: None,
    };

    // Planet A (base for side 0 in gcw, side 0 in cw): 2 ground sites + 1 space site
    let mut a_sites = BTreeMap::new();
    a_sites.insert(
        "bf2.hot1".into(),
        make_site("bf2", "hot1", SiteRole::Ground),
    );
    a_sites.insert(
        "bf1.hot1".into(),
        make_site("bf1", "hot1", SiteRole::Ground),
    );
    a_sites.insert("bf2.spa8".into(), make_site("bf2", "spa8", SiteRole::Space));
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
            sites: a_sites,
        },
    );

    // Planet B (Tatooine): 2 ground + 1 orbital + 1 space
    let mut b_sites = BTreeMap::new();
    b_sites.insert(
        "bf2.tat2".into(),
        make_site("bf2", "tat2", SiteRole::Ground),
    );
    b_sites.insert(
        "bf1.tat1".into(),
        make_site("bf1", "tat1", SiteRole::Ground),
    );
    b_sites.insert(
        "bf2.tan1".into(),
        make_site("bf2", "tan1", SiteRole::Orbital),
    );
    b_sites.insert("bf2.spa9".into(), make_site("bf2", "spa9", SiteRole::Space));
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
            sites: b_sites,
        },
    );

    // Planet C (Endor, base for side 1): 2 ground sites
    let mut c_sites = BTreeMap::new();
    c_sites.insert(
        "bf2.end1".into(),
        make_site("bf2", "end1", SiteRole::Ground),
    );
    c_sites.insert(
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
            model: Some("gal_prp_endor".into()),
            sky_world: "end".into(),
            retired_hold_bonus: Default::default(),
            sites: c_sites,
        },
    );

    // Planet D (Bespin, BF1-only): 2 ground sites
    let mut d_sites = BTreeMap::new();
    d_sites.insert(
        "bf1.bes1".into(),
        make_site("bf1", "bes1", SiteRole::Ground),
    );
    d_sites.insert(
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
            sky_world: "spa".into(),
            retired_hold_bonus: Default::default(),
            sites: d_sites,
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
            sky_world: "spa".into(),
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
            a: "star02".into(),
            b: "tat".into(),
            eras: LaneEras::Only(vec!["gcw".into()]),
        },
    ];

    let side_def = |code: &str| SideDef {
        name_key: format!("common.sides.{code}.name"),
        fleet_name_key: format!("ifs.freeform.fleet.{code}"),
        base_name_key: format!("ifs.freeform.base.{code}"),
        fleet_class: format!("gal_prp_{code}"),
        fleet_icon: format!("{code}_fleet_normal_icon"),
        fleet_stroke: format!("{code}_fleet_normal_stroke"),
        fleet_explosion: "gal_sfx_explosion".into(),
    };

    let mut eras = BTreeMap::new();
    eras.insert(
        "gcw".into(),
        EraDef {
            sides: ["all".into(), "imp".into()],
            side_defs: BTreeMap::from([
                ("all".into(), side_def("all")),
                ("imp".into(), side_def("imp")),
            ]),
            bases: BTreeMap::from([
                ("all".into(), "bf2.hot1".into()),
                ("imp".into(), "bf2.end1".into()),
            ]),
            starts: BTreeMap::from([
                ("all".into(), vec!["hot".into()]),
                ("imp".into(), vec!["end".into()]),
            ]),
            site_values: BTreeMap::new(),
        },
    );

    let mut scenarios = BTreeMap::new();
    scenarios.insert(
        "all".into(),
        Scenario {
            era: "gcw".into(),
            name_key: "ifs.freeform.start.all".into(),
            human_side: "all".into(),
            holds: vec!["hot".into(), "bes".into()],
        },
    );

    let units = BTreeMap::from([
        ("soldier".into(), 0),
        ("pilot".into(), 0),
        ("assault".into(), 100),
        ("sniper".into(), 100),
        ("engineer".into(), 100),
        ("marine".into(), 80),
        ("officer".into(), 180),
        ("special".into(), 180),
    ]);

    let cards = BTreeMap::from([
        (
            "adrenaline".into(),
            Card {
                order: 0,
                bonus: "energy_boost".into(),
                cost: 20,
                mesh: "gal_shell_adrenaline".into(),
                hints: vec![
                    CardHint {
                        tag: "space".into(),
                        weight: 0,
                    },
                    CardHint {
                        tag: "con".into(),
                        weight: 3,
                    },
                ],
            },
        ),
        (
            "bacta".into(),
            Card {
                order: 1,
                bonus: "bacta_tanks".into(),
                cost: 40,
                mesh: "gal_shell_bacta".into(),
                hints: vec![CardHint {
                    tag: "any".into(),
                    weight: 2,
                }],
            },
        ),
        (
            "leadership".into(),
            Card {
                order: 2,
                bonus: "leader".into(),
                cost: 80,
                mesh: "gal_shell_leader".into(),
                hints: vec![CardHint {
                    tag: "con".into(),
                    weight: 4,
                }],
            },
        ),
    ]);

    let bonuses = BTreeMap::from([
        (
            "energy_boost".into(),
            BonusDef {
                params: BTreeMap::from([("stamina_regen_permille".into(), 3000)]),
            },
        ),
        (
            "bacta_tanks".into(),
            BonusDef {
                params: BTreeMap::from([("regen_permille_per_sec".into(), 10)]),
            },
        ),
        (
            "leader".into(),
            BonusDef {
                params: BTreeMap::from([("unlock_secs".into(), 120)]),
            },
        ),
    ]);

    GalaxyDef {
        format: GALAXY_FORMAT,
        scene: "bf2_gal1".into(),
        bodies,
        lanes,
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
                turn: 3,
            },
            base_values: SiteValues {
                victory: 100,
                defeat: 35,
                turn: 10,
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
            turn_count: 5,
            fleet_score: 15,
            enemy_value_scale_permille: 500,
            threat_scale_permille: 500,
            aggression_permille: 1000,
        },
    }
}
