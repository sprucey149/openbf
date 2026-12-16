//! Alignment probe, scene-composition sweep, and regression gate tests.

use crate::alignment::port_fixtures::{glb, s_val, val, TempDir};
use crate::alignment::probe::{measure_layer, LayerContact};
use crate::alignment::scene::Scene;
use crate::alignment::surface::Surface;
use crate::alignment::sweep::{
    local_witnesses, CollisionItem, Collisions, ProviderItem, Providers, Terrain,
};
use crate::alignment::sweep_gate::{
    default_gate_known, default_gate_unmeasured, gate_problems, GATE_CEILING_M, GATE_SLACK_M,
};
use crate::json::value::Value;
use std::collections::HashMap;
use std::fs;
use std::sync::Arc;

fn plane_at(y: f64, half: f64, x: f64) -> Arc<Surface> {
    let v = [
        [x - half, y, -half],
        [x + half, y, -half],
        [x + half, y, half],
        [x - half, y, half],
    ];
    Arc::new(Surface::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap())
}

fn plane(y: f64) -> Arc<Surface> {
    plane_at(y, 2.0, 0.0)
}

fn flat_contact() -> LayerContact {
    LayerContact {
        mesh: Some(plane_at(0.0, 1.0, 0.0)),
        primitives: Vec::new(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 5e-8
}

#[test]
fn probe_measure_layer_residuals_offender_and_missing_art() {
    let (result, _) = measure_layer(
        &flat_contact(),
        Some(&plane(1.0)),
        Some(&plane(1.005)),
        Some(&plane(1.005)),
        32,
    )
    .unwrap();
    assert_eq!(result.status(), "sample_clear");
    let extra = result.worst_extra_gap_m().unwrap();
    assert!(close(extra, 0.005), "{extra}");

    let (result, _) = measure_layer(
        &flat_contact(),
        Some(&plane(1.0)),
        Some(&plane(3.0)),
        Some(&plane(3.0)),
        32,
    )
    .unwrap();
    assert_eq!(result.status(), "offender");
    let extra = result.worst_extra_gap_m().unwrap();
    assert!(close(extra, 2.0), "{extra}");
    assert!(result.samples() > 0);

    let (result, _) = measure_layer(
        &flat_contact(),
        Some(&plane(0.0)),
        None,
        Some(&plane(0.0)),
        32,
    )
    .unwrap();
    assert_eq!(result.status(), "unknown");
}

#[test]
fn layers_do_not_borrow_each_others_bodies() {
    let tmp = TempDir::new("layers");
    let root = &tmp.0;
    let m = root.join("m1");
    fs::create_dir_all(m.join("models")).unwrap();
    fs::create_dir_all(root.join("common_bf1")).unwrap();
    fs::write(
        root.join("common_bf1/common.ron"),
        "(classes: [], geometries: [], models: [], textures: [])",
    )
    .unwrap();
    fs::write(
        m.join("models/geo.glb"),
        glb("ground", 0.0, 0.0, None, true),
    )
    .unwrap();
    fs::write(
        m.join("manifest.ron"),
        r#"(
            source_game: "bf1",
            models: ["geo"],
            textures: [],
            classes: [(name: "prop_cls", base: "prop", geometry: Some("geo"),
                       collision: [("soldier", "foot"), ("ordnance", "bolt")])],
            geometries: [(name: "geo", model: "geo", lods: [])],
            collision: [(
                geometry: "geo",
                prims: [
                    (name: "foot", mask: 1.0, kind: "sphere", dims: [1.0, 0.0, 0.0],
                     rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], translation: [0.0, 0.0, 0.0]),
                    (name: "bolt", mask: 16.0, kind: "sphere", dims: [2.0, 0.0, 0.0],
                     rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], translation: [4.0, 0.0, 0.0]),
                ]
            )],
            instances: [(name: "p0", class: "prop_cls",
                rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                translation: [0.0, 0.0, 0.0], props: [])],
            layers: []
        )"#,
    )
    .unwrap();
    let scene = Scene::load(root, "m1", true).unwrap();
    let inst = scene.instances[0].1.clone();
    let names = |layer: &str| -> Vec<String> {
        LayerContact::build(&scene, &inst, layer)
            .unwrap()
            .primitives
            .iter()
            .map(|p| s_val(p, "name"))
            .collect()
    };
    assert_eq!(names("soldier"), vec!["foot"]);
    assert_eq!(names("ordnance"), vec!["bolt"]);
}

fn placed(x: f64) -> Value {
    val(&format!(
        r#"{{"rotation":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]],"translation":[{x:?},0.0,0.0]}}"#
    ))
}

fn providers<'a>(items: &[(f64, Arc<Surface>)], terrain: &'a Terrain) -> Providers<'a> {
    let items = items
        .iter()
        .enumerate()
        .map(|(n, (x, art))| {
            let b = art.bounds;
            ProviderItem {
                identity: (0, n),
                inst: placed(*x),
                potential: art.clone(),
                covered: Some(art.clone()),
                box_: [x + b[0], b[1], b[2], x + b[3], b[4], b[5]],
                geometry: format!("g{n}"),
            }
        })
        .collect();
    Providers {
        items,
        unknown: Vec::new(),
        terrain,
    }
}

fn no_terrain(surface: Option<Arc<Surface>>) -> Terrain {
    Terrain {
        surface,
        cutters: false,
    }
}

#[test]
fn scene_provider_composition_terrain_and_layer_isolation() {
    // Neighbour covers a local gap.
    let t = no_terrain(None);
    let ps2 = providers(&[(0.0, plane(0.0)), (1.0, plane_at(0.0, 3.0, 0.0))], &t);
    let source = providers(&[(0.0, plane(2.0)), (1.0, plane_at(0.0, 3.0, 0.0))], &t);
    assert!(close(source.nearest([0.0; 3], 0, true, None).0, 0.0));
    assert!(close(ps2.nearest([0.0; 3], 0, true, None).0, 0.0));

    // Uncovered gap survives composition.
    let ps2 = providers(&[(0.0, plane(0.0)), (20.0, plane(0.0))], &t);
    let source = providers(&[(0.0, plane(2.0)), (20.0, plane(0.0))], &t);
    let (gap, by) = source.nearest([0.0; 3], 0, true, None);
    assert!(close(gap - ps2.nearest([0.0; 3], 0, true, None).0, 2.0));
    assert_eq!(by, "g0");

    // Terrain draw counts as cover.
    let terr = no_terrain(Some(plane_at(0.0, 50.0, 0.0)));
    let source = providers(&[(0.0, plane(2.0))], &terr);
    assert_eq!(
        source.nearest([0.0; 3], 0, true, None),
        (0.0, "terrain".to_string())
    );

    // Other mode layers never cover.
    let mut p = providers(&[(0.0, plane(2.0)), (0.0, plane(0.0))], &t);
    p.items[1].identity = (2, 0);
    assert!(close(p.nearest([0.0; 3], 1, true, None).0, 2.0));
    assert!(close(p.nearest([0.0; 3], 2, true, None).0, 0.0));

    // PS2 residual is the baseline and reverse uses whole-scene collision.
    let all = local_witnesses(
        &flat_contact(),
        &plane(1.0),
        &plane(1.005),
        Some(&plane(1.005)),
        8,
    )
    .unwrap();
    let forward_max = all
        .iter()
        .filter(|w| w.direction == "forward")
        .map(|w| w.extra_m)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(close(forward_max, 0.005), "{forward_max}");
    assert!(all
        .iter()
        .filter(|w| w.direction == "reverse")
        .all(|w| w.opaque));

    let terr_low = no_terrain(Some(plane_at(-5.0, 50.0, 0.0)));
    let c = Collisions {
        items: vec![CollisionItem {
            identity: (0, 0),
            inst: placed(0.0),
            contact: flat_contact(),
            box_: [-2.0, 0.0, -2.0, 2.0, 0.0, 2.0],
            geometry: "g".into(),
        }],
        terrain: &terr_low,
    };
    assert!(close(c.nearest([0.0, 3.0, 0.0], 0).0, 3.0));
    assert_eq!(c.nearest([0.0, -4.0, 0.0], 0), (1.0, "terrain".to_string()));
}

type Known = HashMap<(String, String, String), (f64, String)>;

fn key(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.into(), b.into(), c.into())
}

fn gate(report: &Value, known: &Known) -> Vec<String> {
    gate_problems(report, 0.25, known, &HashMap::new(), GATE_SLACK_M)
}

fn witness(geometry: &str, extra: f64, playable: bool) -> String {
    format!(
        r#"{{"geometry":"{geometry}","scene_extra_m":{extra:?},"in_playable_boundary":{playable},"below_all_ps2_terrain":false,"world":[0,0,0]}}"#
    )
}

fn state_witness(geometry: &str, state: &str, extra: f64) -> String {
    format!(
        r#"{{"geometry":"{geometry}","state":"{state}","scene_extra_m":{extra:?},"in_playable_boundary":true,"below_all_ps2_terrain":false,"world":[0,0,0]}}"#
    )
}

fn report(source: &str, map: &str, witnesses: &[String]) -> Value {
    val(&format!(
        r#"{{"maps":[{{"source":"{source}","map":"{map}","objects":{{"witnesses":[{}],"unknown":[]}},"terrain":{{"worst_excess_m":0.0}}}}]}}"#,
        witnesses.join(",")
    ))
}

#[test]
fn gate_ceiling_known_slack_near_limits_and_unmeasured() {
    // Only unlisted offenders above ceiling fail.
    let r = report(
        "xbox",
        "bf2_pol1",
        &[
            witness("a", 0.6, true),
            witness("b", 0.6, false),
            witness("c", 0.2, true),
            witness("k", 0.9, true),
        ],
    );
    let known: Known = [(key("xbox", "bf2_pol1", "k"), (0.9, "listed".into()))].into();
    let problems = gate(&r, &known);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains(" a "), "{problems:?}");

    // Listed offender that grew past slack fails.
    assert!(gate(
        &report("xbox", "bf2_pol1", &[witness("k", 0.94, true)]),
        &known
    )
    .is_empty());
    let problems = gate(
        &report("xbox", "bf2_pol1", &[witness("k", 3.0, true)]),
        &known,
    );
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].contains("past its listed 0.900 m"),
        "{problems:?}"
    );

    // Near repair limit cannot hide below general ceiling.
    let near_known: Known = [(
        key("xbox", "bf2_fel1", "fel1_bldg_bladder"),
        (1.0, "distant model".into()),
    )]
    .into();
    let nr = |state: &str, extra: f64| {
        report(
            "xbox",
            "bf2_fel1",
            &[state_witness("fel1_bldg_bladder", state, extra)],
        )
    };
    assert_eq!(gate(&nr("model", 0.20), &near_known).len(), 1);
    assert!(gate(&nr("model", 0.14), &near_known).is_empty());
    assert!(gate(&nr("lowd", 0.20), &near_known).is_empty());

    // New maps allow only 5 mm growth of an outstanding row.
    let rhn_known: Known = [(
        key("xbox", "bf1_rhn2", "remaining"),
        (0.5, "outstanding".into()),
    )]
    .into();
    let rr = |extra: f64| {
        report(
            "xbox",
            "bf1_rhn2",
            &[state_witness("remaining", "model", extra)],
        )
    };
    assert!(gate(&rr(0.504), &rhn_known).is_empty());
    assert_eq!(gate(&rr(0.506), &rhn_known).len(), 1);

    // Unlisted unmeasured placement or provider drawing fails.
    let r = val(
        r#"{"maps":[{"source":"pc1","map":"bf1_bes2","objects":{"witnesses":[],"unknown":[
        {"identity":[0,1],"name":"listed","reason":"source placement differs from PS2"},
        {"identity":[0,2],"name":"new","reason":"source placement differs from PS2"}],
        "provider_unknown":{"reference":[],"source":[{"identity":[0,3],"name":"drawn","reason":"missing configured draw model"}]}},
        "terrain":{"worst_excess_m":0.0}}]}"#,
    );
    let unmeasured: HashMap<(String, String, String), String> =
        [(key("pc1", "bf1_bes2", "listed"), "why".to_string())].into();
    let problems = gate_problems(&r, 0.25, &HashMap::new(), &unmeasured, GATE_SLACK_M);
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].contains("placement new"));
    assert!(problems[1].contains("source drawing drawn"));

    // Default gate tables allow known bes2_bldg_mall and flag unlisted_wall.
    let def_known = default_gate_known();
    let def_unm = default_gate_unmeasured();
    let sweep_rep = val(
        r#"{"maps":[{"source":"xbox","map":"bf1_bes2","objects":{"witnesses":[
        {"geometry":"bes2_bldg_mall","state":"model","scene_extra_m":0.45,
         "in_playable_boundary":true,"below_all_ps2_terrain":false,"instant_action":true,"world":[1.0,2.0,3.0]},
        {"geometry":"unlisted_wall","state":"model","scene_extra_m":0.50,
         "in_playable_boundary":true,"below_all_ps2_terrain":false,"instant_action":true,"world":[4.0,5.0,6.0]}
    ]},"terrain":{"worst_excess_m":0.0}}]}"#,
    );
    let probs = gate_problems(
        &sweep_rep,
        GATE_CEILING_M,
        &def_known,
        &def_unm,
        GATE_SLACK_M,
    );
    assert_eq!(probs.len(), 1);
    assert!(probs[0].contains("unlisted_wall"));
    assert!(gate_problems(
        &val(r#"{"maps":[]}"#),
        GATE_CEILING_M,
        &HashMap::new(),
        &HashMap::new(),
        GATE_SLACK_M,
    )
    .is_empty());
}

#[test]
fn gate_maps_have_no_new_scene_offender() {
    let (Ok(reference), Ok(cases)) = (
        std::env::var("OPENBF_ALIGNMENT_REFERENCE"),
        std::env::var("OPENBF_ALIGNMENT_CASES"),
    ) else {
        return;
    };
    if reference.is_empty() || cases.is_empty() {
        return;
    }
    let tmp = TempDir::new("gate_maps");
    let out = tmp.0.join("sweep.json");
    let mut args: Vec<String> = [
        "--reference",
        &reference,
        "--gate",
        "--no-vehicles",
        "--out",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();
    args.push(out.display().to_string());
    for case in cases.split_whitespace() {
        args.push("--case".into());
        args.push(case.into());
    }
    assert_eq!(crate::alignment::sweep_gate::run_sweep(args).unwrap(), 0);
    let report = Value::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    let mut maps: Vec<String> = report
        .get("maps")
        .and_then(Value::as_arr)
        .unwrap()
        .iter()
        .map(|r| s_val(r, "map"))
        .collect();
    maps.sort();
    maps.dedup();
    let mut want: Vec<String> = crate::alignment::sweep_gate::GATE_MAPS
        .iter()
        .map(|x| x.to_string())
        .collect();
    want.sort();
    assert_eq!(maps, want);
}
