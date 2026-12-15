//! Unit tests for version_collision, version_terrain_play, and version_report
//! (ported from scripts/tests/test_version_collision.py and test_version_terrain_play.py).

use super::collision::{nearest_gap, rigid_offset};
use super::py_json::PyJson;
use super::report::py_fmt_g;
use super::terrain_play::{analyse, is_cut, painted, parse_ron, Cover, Grid, RonVal};
use std::collections::BTreeMap;
use std::path::Path;

fn make_row(n: usize, unit: f64, heights: Option<Vec<f64>>) -> BTreeMap<String, PyJson> {
    let vals = heights.unwrap_or_else(|| vec![0.0; n * n]);
    let mut map = BTreeMap::new();
    map.insert("grid_size".into(), PyJson::Int(n as i64));
    map.insert("grid_unit".into(), PyJson::Float(unit));
    map.insert(
        "_samples".into(),
        PyJson::Arr(vals.into_iter().map(PyJson::Float).collect()),
    );
    map
}

fn make_glb(low: [f64; 3], high: [f64; 3]) -> Vec<u8> {
    let body_str = format!(
        r#"{{"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"accessors":[{{"min":[{},{},{}],"max":[{},{},{}]}}]}}"#,
        low[0], low[1], low[2], high[0], high[1], high[2]
    );
    let mut body = body_str.into_bytes();
    while !body.len().is_multiple_of(4) {
        body.push(b' ');
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((20 + body.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&body);
    out
}

#[test]
fn nearest_gap_finds_the_worst_vertex() {
    let left = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
    let right = [[0.0, 0.0, 0.0], [10.0, 3.0, 4.0], [-7.0, 0.0, 0.0]];
    assert!((nearest_gap(&left, &right) - 5.0).abs() < 1e-12);
    assert!((nearest_gap(&right, &left) - 7.0).abs() < 1e-12);
    assert_eq!(nearest_gap(&left, &left), 0.0);
    assert!(nearest_gap(&[], &left).is_infinite());
}

#[test]
fn rigid_offset_only_for_one_translation() {
    let a = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    assert_eq!(
        rigid_offset(&a, &[[1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]),
        Some([0.0, 1.0, 0.0])
    );
    assert_eq!(rigid_offset(&a, &[[0.0, 1.0, 0.0], [1.0, 3.0, 0.0]]), None);
    assert_eq!(rigid_offset(&a, &a[..1]), None);
}

#[test]
fn ron_reads_what_the_bake_writes() {
    let text = r#"(
        map: "tat1", // a comment
        terrain_name: Some("tat1"), sky: None,
        nodes: [((1.5, -2.0, 3e2), (0.0, -0.0, 1.0, -0.0))],
        props: [(2734521612, "1")], flag: true,
        water: Some((level: -1.0)),
    )"#;
    let value = parse_ron(text).unwrap();
    assert_eq!(value.get("map").and_then(RonVal::as_str), Some("tat1"));
    assert_eq!(
        value.get("terrain_name").and_then(RonVal::as_str),
        Some("tat1")
    );
    assert!(matches!(value.get("sky"), Some(RonVal::Null)));
    let node0 = value.get("nodes").unwrap().as_seq().unwrap()[0]
        .as_seq()
        .unwrap()[0]
        .as_seq()
        .unwrap();
    assert_eq!(node0[0].as_f64(), Some(1.5));
    assert_eq!(node0[1].as_f64(), Some(-2.0));
    assert_eq!(node0[2].as_f64(), Some(300.0));
    let prop_key = value.get("props").unwrap().as_seq().unwrap()[0]
        .as_seq()
        .unwrap()[0]
        .as_f64()
        .unwrap() as u64;
    assert_eq!(prop_key, 2734521612);
    assert_eq!(value.get("flag").and_then(RonVal::as_bool), Some(true));
    assert_eq!(
        value
            .get("water")
            .unwrap()
            .get("level")
            .and_then(RonVal::as_f64),
        Some(-1.0)
    );
}

#[test]
fn ron_non_finite_floats_stay_floats() {
    let value = parse_ron("(a: inf, b: -inf, c: NaN, infinite: true, NaNny: 1.0)").unwrap();
    assert_eq!(value.get("a").and_then(RonVal::as_f64), Some(f64::INFINITY));
    assert_eq!(
        value.get("b").and_then(RonVal::as_f64),
        Some(f64::NEG_INFINITY)
    );
    assert!(value.get("c").and_then(RonVal::as_f64).unwrap().is_nan());
    assert_eq!(value.get("infinite").and_then(RonVal::as_bool), Some(true));
    assert_eq!(value.get("NaNny").and_then(RonVal::as_f64), Some(1.0));
}

#[test]
fn grid_world_frame_has_one_cell_z_offset() {
    let grid = Grid::from_row(&make_row(16, 8.0, None)).unwrap();
    assert_eq!(grid.world(0, 0), (-64.0, -56.0));
    assert_eq!(grid.world(8, 7), (0.0, 0.0));
    assert!(grid.covers(0.0, 0.0));
    assert!(!grid.covers(-65.0, 0.0));
}

#[test]
fn grid_height_query_takes_triangle_of_row_parity() {
    let n = 16usize;
    let mut heights = vec![0.0; n * n];
    heights[n + 1] = 8.0;
    let grid = Grid::from_row(&make_row(n, 8.0, Some(heights))).unwrap();
    let (x0, z0) = grid.world(0, 0);
    assert!((grid.height(x0 + 4.0, z0 + 2.0) - 2.0).abs() < 1e-12);
    assert!((grid.height(x0 + 2.0, z0 + 4.0) - 2.0).abs() < 1e-12);
    let (x1, z1) = grid.world(1, 1);
    assert!((grid.height(x1, z1) - 8.0).abs() < 1e-12);
    assert!((grid.height(x1 + 4.0, z1 + 4.0) - 0.0).abs() < 1e-12);
    assert!((grid.height(x1 + 2.0, z1 + 2.0) - 4.0).abs() < 1e-12);
}

#[test]
fn cutter_needs_every_plane_negative_and_sphere_rejects() {
    let box_planes = vec![
        [1.0, 0.0, 0.0, -1.0],
        [-1.0, 0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0, -1.0],
        [0.0, -1.0, 0.0, -1.0],
        [0.0, 0.0, 1.0, -1.0],
        [0.0, 0.0, -1.0, -1.0],
    ];
    assert!(is_cut(&[([0.0; 4], box_planes.clone())], 0.0, 0.0, 0.0));
    assert!(!is_cut(&[([0.0; 4], box_planes.clone())], 2.0, 0.0, 0.0));
    assert!(!is_cut(
        &[([0.5, 9.0, 9.0, 9.0], box_planes)],
        0.0,
        0.0,
        0.0
    ));
}

#[test]
fn vertex_on_patch_edge_is_painted_by_either_side() {
    let masks = [0u16, 1, 0, 0];
    assert!(painted(&masks, 16, 8, 0));
    assert!(painted(&masks, 16, 12, 2));
    assert!(!painted(&masks, 16, 2, 2));
}

#[test]
fn cover_rotation_uses_columns_of_instance_matrix() {
    let empty = RonVal::Map(BTreeMap::new());
    let mut cover = Cover::new(&empty, Path::new(".")).unwrap();
    let inst =
        parse_ron("(rotation: [[0, 0, -1], [0, 1, 0], [1, 0, 0]], translation: [10, 0, 20])")
            .unwrap();
    cover
        .place(&inst, [2.0, -1.0, 0.0], [4.0, 1.0, 1.0])
        .unwrap();
    assert!(cover.covers(10.5, 17.0, &[0.0]));
    assert!(!cover.covers(9.5, 23.0, &[0.0]));
}

fn test_manifest(
    extra_cutters: &str,
    extra_classes: &str,
    extra_coll: &str,
    extra_insts: &str,
    extra_hubs: &str,
    extra_arcs: &str,
) -> (RonVal, Grid) {
    let grid = Grid::from_row(&make_row(32, 8.0, None)).unwrap();
    let (x, z) = grid.world(16, 16);
    let ron = format!(
        r#"(
            map: "test", source_game: "bf1",
            terrain_cutters: [{extra_cutters}],
            paths: [
                (name: "boundary", nodes: [
                    (({x0}, 0.0, {z0}), (1, 0, 0, 0)),
                    (({x1}, 0.0, {z0}), (1, 0, 0, 0)),
                    (({x1}, 0.0, {z1}), (1, 0, 0, 0)),
                    (({x0}, 0.0, {z1}), (1, 0, 0, 0)),
                ]),
                (name: "CP1SpawnPath", nodes: [(({x}, 0.0, {z}), (1, 0, 0, 0))]),
            ],
            instances: [{extra_insts}],
            regions: [],
            classes: [{extra_classes}],
            collision: [{extra_coll}],
            nav: (plan: (hubs: [(pos: [{x}, 0.0, {z}], radius: 8.0, name: "h", arcs: []){extra_hubs}], arcs: [{extra_arcs}])),
        )"#,
        x0 = x - 40.0,
        x1 = x + 40.0,
        z0 = z - 40.0,
        z1 = z + 40.0,
    );
    (parse_ron(&ron).unwrap(), grid)
}

fn run_play_case(
    changes: &[(usize, usize, f64)],
    manifest: &RonVal,
    masks: Option<&[u16]>,
    folder: &Path,
) -> BTreeMap<String, PyJson> {
    let n = 32usize;
    let left = vec![0.0; n * n];
    let mut right = left.clone();
    for &(ix, iz, delta) in changes {
        right[iz * n + ix] = delta;
    }
    let default_masks = [1u16; 16];
    let lrow = make_row(n, 8.0, Some(left));
    let rrow = make_row(n, 8.0, Some(right));
    analyse(
        "t.lvl",
        (&lrow, Some(masks.unwrap_or(&default_masks))),
        (&rrow, None),
        manifest,
        folder,
    )
    .unwrap()
}

#[test]
fn analyse_exclusions_cutters_cover_arcs_and_no_grid() {
    let tmp = tempfile::tempdir().unwrap();
    let (manifest, grid) = test_manifest("", "", "", "", "", "");
    let report = run_play_case(
        &[(16, 16, 3.0), (17, 16, 0.5), (1, 1, 20.0)],
        &manifest,
        None,
        tmp.path(),
    );
    assert_eq!(report["total_changed"].as_i64(), Some(3));
    assert_eq!(
        report["classes"]
            .get("on_nav")
            .unwrap()
            .get("samples")
            .unwrap()
            .as_i64(),
        Some(2)
    );
    assert_eq!(
        report["outside_boundary"].get("samples").unwrap().as_i64(),
        Some(1)
    );
    assert_eq!(
        report["outside_boundary"]
            .get("max_abs_metres")
            .unwrap()
            .as_f64(),
        Some(20.0)
    );
    assert_eq!(
        report["in_play_exposed"].get("samples").unwrap().as_i64(),
        Some(2)
    );
    assert_eq!(
        report["in_play_exposed"]
            .get("max_abs_metres")
            .unwrap()
            .as_f64(),
        Some(3.0)
    );

    // Undrawn ground
    let unpainted = run_play_case(&[(16, 16, 3.0)], &manifest, Some(&[0u16; 16]), tmp.path());
    assert_eq!(
        unpainted["classes"]
            .get("unpainted")
            .unwrap()
            .get("samples")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        unpainted["in_play_exposed"]
            .get("samples")
            .unwrap()
            .as_i64(),
        Some(0)
    );

    // Cutters: both vs one
    let (x, z) = grid.world(16, 16);
    let cutter = format!(
        "(sphere: [0, 0, 0, 0], planes: [[1, 0, 0, {}], [-1, 0, 0, {}], [0, 1, 0, -2], [0, -1, 0, -5], [0, 0, 1, {}], [0, 0, -1, {}]])",
        -x - 1.0,
        x - 1.0,
        -z - 1.0,
        z - 1.0
    );
    let (cut_manifest, _) = test_manifest(&cutter, "", "", "", "", "");
    let both = run_play_case(&[(16, 16, 1.0)], &cut_manifest, None, tmp.path());
    assert_eq!(
        both["classes"]
            .get("cut_both")
            .unwrap()
            .get("samples")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        both["in_play_exposed"].get("samples").unwrap().as_i64(),
        Some(0)
    );
    let one = run_play_case(&[(16, 16, 3.0)], &cut_manifest, None, tmp.path());
    assert_eq!(
        one["classes"]
            .get("cut_one")
            .unwrap()
            .get("samples")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        one["in_play_exposed"].get("samples").unwrap().as_i64(),
        Some(1)
    );

    // Placed object cover
    let coll_dir = tmp.path().join("collision");
    std::fs::create_dir_all(&coll_dir).unwrap();
    std::fs::write(
        coll_dir.join("b.glb"),
        make_glb([-4.0, -1.0, -4.0], [4.0, 5.0, 4.0]),
    )
    .unwrap();
    let (obj_manifest, _) = test_manifest(
        "",
        r#"(name: "bunker", geometry: "bunker_mesh")"#,
        r#"(geometry: "bunker_mesh", glb: "collision/b.glb", prims: [])"#,
        &format!(
            r#"(class: "Bunker", name: "b", props: [], rotation: [[1, 0, 0], [0, 1, 0], [0, 0, 1]], translation: [{x}, 0.0, {z}])"#
        ),
        "",
        "",
    );
    let obj_rep = run_play_case(&[(16, 16, 3.0)], &obj_manifest, None, tmp.path());
    assert_eq!(
        obj_rep["classes"]
            .get("on_nav")
            .unwrap()
            .get("under_object")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        obj_rep["in_play_exposed"].get("samples").unwrap().as_i64(),
        Some(0)
    );

    // Arcs and points
    let (arc_manifest, _) = test_manifest(
        "",
        "",
        "",
        "",
        &format!(
            r#", (pos: [{}, 0.0, {z}], radius: 8.0, name: "h2", arcs: [])"#,
            x + 16.0
        ),
        r#"(a: 0, b: 1, type_mask: 1, name: "a", flags: 0), (a: 0, b: 1, type_mask: 32, name: "fly", flags: 0)"#,
    );
    let arc_rep = run_play_case(&[(17, 16, 2.0)], &arc_manifest, None, tmp.path());
    let lines = &arc_rep["play_lines"];
    assert_eq!(
        lines
            .get("soldier_arcs")
            .unwrap()
            .get("arcs")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        lines
            .get("soldier_arcs")
            .unwrap()
            .get("above_1m")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        lines
            .get("soldier_arcs")
            .unwrap()
            .get("exposed")
            .unwrap()
            .get("above_1m")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        lines
            .get("vehicle_only_arcs")
            .unwrap()
            .get("arcs")
            .unwrap()
            .as_i64(),
        Some(0)
    );
    assert_eq!(
        arc_rep["instrument"]
            .get("hubs_inside_boundary")
            .unwrap()
            .as_i64(),
        Some(2)
    );

    // Output holds no grid
    let dumped = PyJson::Obj(report).dumps_sorted_indent(1).unwrap();
    assert!(!dumped.contains("_samples"));
    assert!(dumped.len() < 8000);
}

#[test]
fn py_fmt_g_matches_python() {
    assert_eq!(py_fmt_g(0.0), "0");
    assert_eq!(py_fmt_g(150.0), "150");
    assert_eq!(py_fmt_g(0.25), "0.25");
    assert_eq!(py_fmt_g(1e-5), "1e-05");
    assert_eq!(py_fmt_g(1e6), "1e+06");
    assert_eq!(py_fmt_g(123456.0), "123456");
    assert_eq!(py_fmt_g(1234567.0), "1.23457e+06");
}
