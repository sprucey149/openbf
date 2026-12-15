//! Ports of scripts/tests/test_render_alignment_probe.py and
//! test_render_alignment_sweep.py, one test per Python case.
//! Python used a duck-typed FlatContact (three points on y=0, distance |y|).
//! LayerContact is concrete here, so FlatContact is a 2x2 m y=0 collision mesh:
//! its samples lie on y=0 inside the tested planes, distance |y| above it.

use crate::alignment::port_fixtures::{glb, pj, s, TempDir};
use crate::alignment::probe::{measure_layer, LayerContact};
use crate::alignment::scene::Scene;
use crate::alignment::surface::Surface;
use crate::alignment::sweep::{
    local_witnesses, CollisionItem, Collisions, ProviderItem, Providers, Terrain,
};
use crate::alignment::sweep_gate::{gate_problems, GATE_SLACK_M};
use crate::version::py_json::PyJson;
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

// test_uses_ps2_residual_instead_of_zero
#[test]
fn uses_ps2_residual_instead_of_zero() {
    let (result, _) = measure_layer(
        &flat_contact(),
        Some(&plane(1.0)),
        Some(&plane(1.005)),
        Some(&plane(1.005)),
        32,
    )
    .unwrap();
    assert_eq!(s(&result, "status"), "sample_clear");
    let extra = result
        .get("worst")
        .and_then(|w| w.get("extra_gap_m"))
        .and_then(PyJson::as_f64)
        .unwrap();
    assert!(close(extra, 0.005), "{extra}");
}

// test_metres_of_missing_wall_fail
#[test]
fn metres_of_missing_wall_fail() {
    let (result, _) = measure_layer(
        &flat_contact(),
        Some(&plane(1.0)),
        Some(&plane(3.0)),
        Some(&plane(3.0)),
        32,
    )
    .unwrap();
    assert_eq!(s(&result, "status"), "offender");
    let extra = result
        .get("worst")
        .and_then(|w| w.get("extra_gap_m"))
        .and_then(PyJson::as_f64)
        .unwrap();
    assert!(close(extra, 2.0), "{extra}");
    assert!(result.get("samples").and_then(PyJson::as_i64).unwrap() > 0);
}

// test_missing_guaranteed_art_stays_unknown
#[test]
fn missing_guaranteed_art_stays_unknown() {
    let (result, _) = measure_layer(
        &flat_contact(),
        Some(&plane(0.0)),
        None,
        Some(&plane(0.0)),
        32,
    )
    .unwrap();
    assert_eq!(s(&result, "status"), "unknown");
}

// test_layers_do_not_borrow_each_others_bodies
// Python stubbed the scene; this writes a one-instance bake with the same
// prims and class collision list and loads it.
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
            .map(|p| s(p, "name"))
            .collect()
    };
    assert_eq!(names("soldier"), vec!["foot"]);
    assert_eq!(names("ordnance"), vec!["bolt"]);
}

fn placed(x: f64) -> PyJson {
    pj(&format!(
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

// test_neighbour_covers_a_local_gap
#[test]
fn neighbour_covers_a_local_gap() {
    let t = no_terrain(None);
    let ps2 = providers(&[(0.0, plane(0.0)), (1.0, plane_at(0.0, 3.0, 0.0))], &t);
    let source = providers(&[(0.0, plane(2.0)), (1.0, plane_at(0.0, 3.0, 0.0))], &t);
    assert!(close(source.nearest([0.0; 3], 0, true, None).0, 0.0));
    assert!(close(ps2.nearest([0.0; 3], 0, true, None).0, 0.0));
}

// test_uncovered_gap_survives_composition
#[test]
fn uncovered_gap_survives_composition() {
    let t = no_terrain(None);
    let ps2 = providers(&[(0.0, plane(0.0)), (20.0, plane(0.0))], &t);
    let source = providers(&[(0.0, plane(2.0)), (20.0, plane(0.0))], &t);
    let (gap, by) = source.nearest([0.0; 3], 0, true, None);
    assert!(close(gap - ps2.nearest([0.0; 3], 0, true, None).0, 2.0));
    assert_eq!(by, "g0");
}

// test_terrain_draw_counts_as_cover
#[test]
fn terrain_draw_counts_as_cover() {
    let t = no_terrain(Some(plane_at(0.0, 50.0, 0.0)));
    let source = providers(&[(0.0, plane(2.0))], &t);
    assert_eq!(
        source.nearest([0.0; 3], 0, true, None),
        (0.0, "terrain".to_string())
    );
}

// test_other_mode_layers_never_cover
#[test]
fn other_mode_layers_never_cover() {
    let t = no_terrain(None);
    let mut p = providers(&[(0.0, plane(2.0)), (0.0, plane(0.0))], &t);
    p.items[1].identity = (2, 0);
    assert!(close(p.nearest([0.0; 3], 1, true, None).0, 2.0));
    assert!(close(p.nearest([0.0; 3], 2, true, None).0, 0.0));
}

// test_ps2_residual_is_the_baseline
#[test]
fn ps2_residual_is_the_baseline() {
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
}

// test_reverse_uses_the_whole_scene_collision
#[test]
fn reverse_uses_the_whole_scene_collision() {
    let t = no_terrain(Some(plane_at(-5.0, 50.0, 0.0)));
    let c = Collisions {
        items: vec![CollisionItem {
            identity: (0, 0),
            inst: placed(0.0),
            contact: flat_contact(),
            box_: [-2.0, 0.0, -2.0, 2.0, 0.0, 2.0],
            geometry: "g".into(),
        }],
        terrain: &t,
    };
    assert!(close(c.nearest([0.0, 3.0, 0.0], 0).0, 3.0));
    assert_eq!(c.nearest([0.0, -4.0, 0.0], 0), (1.0, "terrain".to_string()));
}

type Known = HashMap<(String, String, String), (f64, String)>;

fn key(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.into(), b.into(), c.into())
}

fn gate(report: &PyJson, known: &Known) -> Vec<String> {
    gate_problems(report, 0.25, known, &HashMap::new(), GATE_SLACK_M)
}

fn witness(geometry: &str, extra: f64, playable: bool) -> String {
    format!(
        r#"{{"geometry":"{geometry}","scene_extra_m":{extra:?},"in_playable_boundary":{playable},"below_all_ps2_terrain":false,"world":[0,0,0]}}"#
    )
}

fn report(source: &str, map: &str, witnesses: &[String]) -> PyJson {
    pj(&format!(
        r#"{{"maps":[{{"source":"{source}","map":"{map}","objects":{{"witnesses":[{}],"unknown":[]}},"terrain":{{"worst_excess_m":0.0}}}}]}}"#,
        witnesses.join(",")
    ))
}

// test_gate_reports_only_unlisted_offenders_above_the_ceiling
#[test]
fn gate_reports_only_unlisted_offenders_above_the_ceiling() {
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
}

// test_gate_fails_a_listed_offender_that_grew
#[test]
fn gate_fails_a_listed_offender_that_grew() {
    let known: Known = [(key("xbox", "bf2_pol1", "k"), (0.9, "listed".into()))].into();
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
}

fn state_witness(geometry: &str, state: &str, extra: f64) -> String {
    format!(
        r#"{{"geometry":"{geometry}","state":"{state}","scene_extra_m":{extra:?},"in_playable_boundary":true,"below_all_ps2_terrain":false,"world":[0,0,0]}}"#
    )
}

// test_near_repair_limit_cannot_hide_below_the_general_ceiling
#[test]
fn near_repair_limit_cannot_hide_below_the_general_ceiling() {
    // A broad known exception must not mask a repaired near model either.
    let known: Known = [(
        key("xbox", "bf2_fel1", "fel1_bldg_bladder"),
        (1.0, "distant model".into()),
    )]
    .into();
    let r = |state: &str, extra: f64| {
        report(
            "xbox",
            "bf2_fel1",
            &[state_witness("fel1_bldg_bladder", state, extra)],
        )
    };
    assert_eq!(gate(&r("model", 0.20), &known).len(), 1);
    assert!(gate(&r("model", 0.14), &known).is_empty());
    assert!(gate(&r("lowd", 0.20), &known).is_empty());
}

// test_new_maps_allow_only_five_mm_growth_of_an_outstanding_row
#[test]
fn new_maps_allow_only_five_mm_growth_of_an_outstanding_row() {
    let known: Known = [(
        key("xbox", "bf1_rhn2", "remaining"),
        (0.5, "outstanding".into()),
    )]
    .into();
    let r = |extra: f64| {
        report(
            "xbox",
            "bf1_rhn2",
            &[state_witness("remaining", "model", extra)],
        )
    };
    assert!(gate(&r(0.504), &known).is_empty());
    assert_eq!(gate(&r(0.506), &known).len(), 1);
}

// test_gate_fails_an_unlisted_unmeasured_placement
#[test]
fn gate_fails_an_unlisted_unmeasured_placement() {
    let r = pj(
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
}

// test_gate_maps_have_no_new_scene_offender
// Opt-in like Python: runs only when OPENBF_ALIGNMENT_REFERENCE and
// OPENBF_ALIGNMENT_CASES (space-separated NAME=DIR) name real gate-map bakes.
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
    let report = PyJson::parse(&fs::read_to_string(&out).unwrap()).unwrap();
    let mut maps: Vec<String> = report
        .get("maps")
        .and_then(PyJson::as_arr)
        .unwrap()
        .iter()
        .map(|r| s(r, "map"))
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
