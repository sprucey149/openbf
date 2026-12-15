//! Round trips of the galaxy definition (`galactic.rs`).

use std::collections::BTreeMap;

use super::to_ron;
use crate::galactic::*;

#[test]
fn galaxy_def_round_trips_with_every_variant() {
    let values = SiteValues {
        victory: 50,
        defeat: 20,
        turn: 2,
    };
    let site = |game: &str, code: &str, role, marker| Site {
        map: MapRef {
            game: game.into(),
            code: code.into(),
        },
        role,
        marker,
        values: Some(values),
        tags: vec!["vehicles".into()],
        links: (role == SiteRole::Orbital).then(|| vec!["bf1.tat1".into()]),
    };
    let mut sites = BTreeMap::new();
    sites.insert(
        "bf1.tat1".into(),
        site("bf1", "tat1", SiteRole::Ground, SiteMarker::Ring),
    );
    sites.insert(
        "bf2.tan1".into(),
        site(
            "bf2",
            "tan1",
            SiteRole::Orbital,
            SiteMarker::Entity("tantive".into()),
        ),
    );
    sites.insert(
        "bf2.spa9".into(),
        site("bf2", "spa9", SiteRole::Space, SiteMarker::Ring),
    );
    let mut bodies = BTreeMap::new();
    for (id, kind, anchor) in [
        ("tat", BodyKind::Planet, Anchor::Entity("tat".into())),
        ("bes", BodyKind::Planet, Anchor::Slot("star01".into())),
        ("dea", BodyKind::Station, Anchor::Pos([26.7, 0.0, -116.0])),
        ("star02", BodyKind::Star, Anchor::Entity("star02".into())),
    ] {
        bodies.insert(
            id.to_owned(),
            Body {
                kind,
                name: id.into(),
                name_key: Some(format!("planetname.{id}")),
                anchor,
                model: None,
                sky_world: DEFAULT_SKY_WORLD.into(),
                retired_hold_bonus: Retired::ABSENT,
                sites: if id == "tat" {
                    sites.clone()
                } else {
                    BTreeMap::new()
                },
            },
        );
    }
    let side = SideDef {
        name_key: "common.sides.all.name".into(),
        fleet_name_key: "ifs.freeform.fleet.all".into(),
        base_name_key: "ifs.freeform.base.all".into(),
        fleet_class: "gal_prp_moncalamaricruiser".into(),
        fleet_icon: "all_fleet_normal_icon".into(),
        fleet_stroke: "all_fleet_normal_stroke".into(),
        fleet_explosion: "gal_sfx_x".into(),
    };
    let def = GalaxyDef {
        format: GALAXY_FORMAT,
        scene: "bf2_gal1".into(),
        bodies,
        lanes: vec![
            Lane {
                a: "bes".into(),
                b: "star02".into(),
                eras: LaneEras::All,
            },
            Lane {
                a: "star02".into(),
                b: "tat".into(),
                eras: LaneEras::Only(vec!["cw".into()]),
            },
        ],
        eras: [(
            "gcw".to_owned(),
            EraDef {
                sides: ["all".into(), "imp".into()],
                side_defs: [("all".to_owned(), side)].into(),
                bases: [("all".to_owned(), "bf1.tat1".to_owned())].into(),
                starts: [("all".to_owned(), vec!["tat".to_owned()])].into(),
                site_values: [("bf1.tat1".to_owned(), values)].into(),
            },
        )]
        .into(),
        scenarios: [(
            "all".to_owned(),
            Scenario {
                era: "gcw".into(),
                name_key: "ifs.meta.Configs.1".into(),
                human_side: "all".into(),
                holds: vec!["tat".into()],
            },
        )]
        .into(),
        economy: Economy {
            start_credits: 100,
            fleet_cost_step: 100,
            units: [("assault".to_owned(), 100)].into(),
            cards: [(
                "adrenaline".to_owned(),
                Card {
                    order: 0,
                    bonus: "energy_boost".into(),
                    cost: 20,
                    mesh: "gal_shell_adrenaline".into(),
                    hints: vec![CardHint {
                        tag: "any".into(),
                        weight: 2,
                    }],
                },
            )]
            .into(),
            card_slots: 3,
            site_values: values,
            base_values: values,
            space_values: values,
            retired_hold_bonus: Retired::ABSENT,
            retired_base_hold_bonus: Retired::ABSENT,
        },
        bonuses: [(
            "energy_boost".to_owned(),
            BonusDef {
                params: [("stamina_regen_permille".to_owned(), 3000)].into(),
            },
        )]
        .into(),
        ai: AiTuning {
            turn_count: 5,
            fleet_score: 15,
            enemy_value_scale_permille: 500,
            threat_scale_permille: 500,
            aggression_permille: 1000,
        },
    };
    let text = to_ron(&def);
    let back: GalaxyDef = ron::from_str(&text).expect("deserialize galaxy.ron");
    assert_eq!(back, def);
    assert_eq!(to_ron(&back), text, "byte-stable re-encoding");
    assert!(LaneEras::All.includes("mod_era"));
    assert!(!def.lanes[1].eras.includes("gcw"));
}

/// A save made before issue 215 holds the retired hold bonus fields. They read back and
/// encode to the same text, so the save's galaxy digest still matches; new data leaves
/// them out.
#[test]
fn retired_fields_round_trip_and_are_left_out_of_new_data() {
    let old =
        "(map:(game:\"bf2\",code:\"tat2\"),role:Ground,marker:Ring,values:None,tags:[],links:None)";
    let site: Site = ron::from_str(old).unwrap();
    let body_old = format!(
        "(kind:Planet,name:\"tat\",name_key:None,anchor:Entity(\"tat\"),model:None,\
         sky_world:\"tat\",hold_bonus:None,sites:{{\"bf2.tat2\":{old}}})"
    );
    let body: Body = ron::from_str(&body_old).unwrap();
    assert!(!body.retired_hold_bonus.is_absent());
    assert_eq!(ron::to_string(&body).unwrap(), body_old);
    let new = Body {
        retired_hold_bonus: Retired::ABSENT,
        ..body.clone()
    };
    let text = ron::to_string(&new).unwrap();
    assert!(!text.contains("hold_bonus"), "{text}");
    assert_eq!(ron::from_str::<Body>(&text).unwrap(), new);
    assert_eq!(new.sites["bf2.tat2"], site);

    let v = "(victory:50,defeat:20,turn:2)";
    let economy_old = format!(
        "(start_credits:100,fleet_cost_step:100,units:{{}},cards:{{}},card_slots:3,\
         site_values:{v},base_values:{v},space_values:{v},hold_bonus:2,base_hold_bonus:4)"
    );
    let economy: Economy = ron::from_str(&economy_old).unwrap();
    assert_eq!(ron::to_string(&economy).unwrap(), economy_old);
    let new = Economy {
        retired_hold_bonus: Retired::ABSENT,
        retired_base_hold_bonus: Retired::ABSENT,
        ..economy
    };
    let text = ron::to_string(&new).unwrap();
    assert!(!text.contains("hold_bonus"), "{text}");

    // An era from before the per-era site values reads with none and encodes the same.
    let era_old = "(sides:(\"all\",\"imp\"),side_defs:{},bases:{},starts:{})";
    let era: EraDef = ron::from_str(era_old).unwrap();
    assert!(era.site_values.is_empty());
    assert_eq!(ron::to_string(&era).unwrap(), era_old);
}
