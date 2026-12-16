//! Unit tests for version_collision, version_terrain_play, and version_report
//! (ported from scripts/tests/test_version_collision.py and test_version_terrain_play.py).

use super::collision::{nearest_gap, rigid_offset};
use super::geometry::TerrainRow;
use super::terrain_play::{analyse, is_cut, painted, Cover, Grid, TerrainPlayReport};
use crate::alignment::fingerprint::parse_ron_value;
use crate::json::{self, Style, Value};
use std::path::Path;

fn make_row(n: usize, unit: f64, heights: Option<Vec<f64>>) -> TerrainRow {
    TerrainRow {
        samples_data: Some(heights.unwrap_or_else(|| vec![0.0; n * n])),
        cutters: None,
        cutters_sha256: None,
        file: None,
        grid_size: Some(n as i64),
        grid_unit: Some(unit),
        height_scale: None,
        heightfield: 1,
        heights_sha256: None,
        max_height: None,
        min_height: None,
        name: String::new(),
        ordinal: None,
        samples: None,
        scope: None,
    }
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
fn ron_reads_bake_syntax_and_non_finite_floats() {
    let text = r#"(
        map: "tat1", // a comment
        terrain_name: Some("tat1"), sky: None,
        nodes: [((1.5, -2.0, 3e2), (0.0, -0.0, 1.0, -0.0))],
        props: [(2734521612, "1")], flag: true,
        water: Some((level: -1.0)),
    )"#;
    let value = parse_ron_value(text).unwrap();
    assert_eq!(value.get("map").and_then(Value::as_str), Some("tat1"));
    assert_eq!(
        value.get("terrain_name").and_then(Value::as_str),
        Some("tat1")
    );
    assert!(matches!(value.get("sky"), Some(Value::Null)));
    let node0 = value.get("nodes").unwrap().as_arr().unwrap()[0]
        .as_arr()
        .unwrap()[0]
        .as_arr()
        .unwrap();
    assert_eq!(node0[0].as_f64(), Some(1.5));
    assert_eq!(node0[1].as_f64(), Some(-2.0));
    assert_eq!(node0[2].as_f64(), Some(300.0));
    let prop_key = value.get("props").unwrap().as_arr().unwrap()[0]
        .as_arr()
        .unwrap()[0]
        .as_f64()
        .unwrap() as u64;
    assert_eq!(prop_key, 2734521612);
    assert_eq!(value.get("flag").and_then(Value::as_bool), Some(true));
    assert_eq!(
        value
            .get("water")
            .unwrap()
            .get("level")
            .and_then(Value::as_f64),
        Some(-1.0)
    );

    let nf = parse_ron_value("(a: inf, b: -inf, c: NaN, infinite: true, NaNny: 1.0)").unwrap();
    assert_eq!(nf.get("a").and_then(Value::as_f64), Some(f64::INFINITY));
    assert_eq!(
        nf.get("b").and_then(Value::as_f64),
        Some(f64::NEG_INFINITY)
    );
    assert!(nf.get("c").and_then(Value::as_f64).unwrap().is_nan());
    assert_eq!(nf.get("infinite").and_then(Value::as_bool), Some(true));
    assert_eq!(nf.get("NaNny").and_then(Value::as_f64), Some(1.0));
}

#[test]
fn grid_frame_and_triangle_height_query() {
    let n = 16usize;
    let mut heights = vec![0.0; n * n];
    heights[n + 1] = 8.0;
    let grid = Grid::from_terrain(&make_row(n, 8.0, Some(heights))).unwrap();
    assert_eq!(grid.world(0, 0), (-64.0, -56.0));
    assert_eq!(grid.world(8, 7), (0.0, 0.0));
    assert!(grid.covers(0.0, 0.0));
    assert!(!grid.covers(-65.0, 0.0));

    let (x0, z0) = grid.world(0, 0);
    assert!((grid.height(x0 + 4.0, z0 + 2.0) - 2.0).abs() < 1e-12);
    assert!((grid.height(x0 + 2.0, z0 + 4.0) - 2.0).abs() < 1e-12);
    let (x1, z1) = grid.world(1, 1);
    assert!((grid.height(x1, z1) - 8.0).abs() < 1e-12);
    assert!((grid.height(x1 + 4.0, z1 + 4.0) - 0.0).abs() < 1e-12);
    assert!((grid.height(x1 + 2.0, z1 + 2.0) - 4.0).abs() < 1e-12);
}

#[test]
fn cutter_paint_and_cover_primitives() {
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

    let masks = [0u16, 1, 0, 0];
    assert!(painted(&masks, 16, 8, 0));
    assert!(painted(&masks, 16, 12, 2));
    assert!(!painted(&masks, 16, 2, 2));

    let empty = Value::Obj(Vec::new());
    let mut cover = Cover::new(&empty, Path::new(".")).unwrap();
    let inst =
        parse_ron_value("(rotation: [[0, 0, -1], [0, 1, 0], [1, 0, 0]], translation: [10, 0, 20])")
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
) -> (Value, Grid) {
    let grid = Grid::from_terrain(&make_row(32, 8.0, None)).unwrap();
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
    (parse_ron_value(&ron).unwrap(), grid)
}

fn run_play_case(
    changes: &[(usize, usize, f64)],
    manifest: &Value,
    masks: Option<&[u16]>,
    folder: &Path,
) -> TerrainPlayReport {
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
    assert_eq!(report.total_changed, 3);
    assert_eq!(report.classes["on_nav"].samples, 2);
    assert_eq!(report.outside_boundary.samples, 1);
    assert_eq!(report.outside_boundary.max_abs_metres, 20.0);
    assert_eq!(report.in_play_exposed.samples, 2);
    assert_eq!(report.in_play_exposed.max_abs_metres, 3.0);

    // Undrawn ground
    let unpainted = run_play_case(&[(16, 16, 3.0)], &manifest, Some(&[0u16; 16]), tmp.path());
    assert_eq!(unpainted.classes["unpainted"].samples, 1);
    assert_eq!(unpainted.in_play_exposed.samples, 0);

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
    assert_eq!(both.classes["cut_both"].samples, 1);
    assert_eq!(both.in_play_exposed.samples, 0);
    let one = run_play_case(&[(16, 16, 3.0)], &cut_manifest, None, tmp.path());
    assert_eq!(one.classes["cut_one"].samples, 1);
    assert_eq!(one.in_play_exposed.samples, 1);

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
    assert_eq!(obj_rep.classes["on_nav"].under_object, 1);
    assert_eq!(obj_rep.in_play_exposed.samples, 0);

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
    let lines = &arc_rep.play_lines;
    assert_eq!(lines.soldier_arcs.arcs, 1);
    assert_eq!(lines.soldier_arcs.above_1m, 1);
    assert_eq!(lines.soldier_arcs.exposed.above_1m, 1);
    assert_eq!(lines.vehicle_only_arcs.arcs, 0);
    assert_eq!(arc_rep.instrument.hubs_inside_boundary, Some(2));

    // Output holds no grid
    let dumped = json::to_string(&report, Style::indent(1).sorted()).unwrap();
    assert!(!dumped.contains("_samples"));
    assert!(dumped.len() < 8000);
}
