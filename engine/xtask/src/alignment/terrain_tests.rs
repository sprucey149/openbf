//! Ports of scripts/tests/test_render_terrain_check.py, one test per Python case.
//! Python patched read_ron, reference_data and measure; these ports write real
//! manifests and GLBs instead (see each case comment).

use crate::alignment::port_fixtures::{
    at_mut, glb, ktx, ktx_default, pj, remove_key, s, to_ron, TempDir,
};
use crate::alignment::surface::Tri3;
use crate::alignment::terrain_check::{
    area, coverage_certificate, difference, height, nonempty_3d, partitions, plane, subtract,
    terrain_map, terrain_problems, triangles, vertical_bound, Cutter, Grid, Poly3, MARGIN_M,
};
use crate::version::py_json::PyJson;
use std::fs;
use std::path::{Path, PathBuf};

fn p(v: &[[f64; 3]]) -> Poly3 {
    v.to_vec()
}

// test_polygon_difference_does_not_turn_overlaps_into_missing_ground
#[test]
fn polygon_difference_does_not_turn_overlaps_into_missing_ground() {
    let square = p(&[[0., 0., 0.], [2., 0., 0.], [2., 0., 2.], [0., 0., 2.]]);
    let faces = triangles(std::slice::from_ref(&square));
    let cutters: Vec<Poly3> = faces
        .iter()
        .chain(faces.iter())
        .map(|t| t.to_vec())
        .collect();
    assert!(difference(vec![square.clone()], &cutters).is_empty());
    let half = p(&[[0., 0., 0.], [1., 0., 0.], [1., 0., 2.], [0., 0., 2.]]);
    let total: f64 = difference(vec![square], &[half])
        .iter()
        .map(|x| area(x))
        .sum();
    assert!((total - 2.0).abs() < 1e-7);
}

// test_coplanar_cutter_boundary_survives_once
#[test]
fn coplanar_cutter_boundary_survives_once() {
    let poly = p(&[[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]]);
    let cutter = Cutter {
        planes: vec![[0., 1., 0., 0.], [1., 0., 0., -0.5]],
    };
    let result = subtract(poly, &[cutter]);
    assert_eq!(result.len(), 1);
    assert_eq!(area(&result[0]), 0.5);
}

// test_continuous_partition_finds_an_interior_hill_missed_by_vertices
#[test]
fn continuous_partition_finds_an_interior_hill_missed_by_vertices() {
    let mut positions = Vec::new();
    for z in 0..3 {
        for x in 0..3 {
            let y = if (x, z) == (1, 1) { 2.0 } else { 0.0 };
            positions.push([x as f64, y, z as f64]);
        }
    }
    let mut grid = Grid::new(&positions, None).unwrap();
    let tri: Tri3 = [[0., 0., 0.], [0., 0., 2.], [2., 0., 2.]];
    assert!(tri
        .iter()
        .all(|q| q[1] == grid.point(q[0] as i64, q[2] as i64)[1]));
    let mut worst = 0.0f64;
    for (key, poly) in partitions(&tri, &mut grid) {
        let target = plane(&grid.triangle(key)).unwrap();
        for q in &poly {
            worst = worst.max((height(*q, target) - q[1]).abs());
        }
    }
    assert_eq!(worst, 2.0);
}

// test_split_at_each_alternating_diagonal
#[test]
fn split_at_each_alternating_diagonal() {
    let mut positions = Vec::new();
    for z in 0..3 {
        for x in 0..3 {
            positions.push([x as f64, 0.0, z as f64]);
        }
    }
    let mut grid = Grid::new(&positions, None).unwrap();
    for z in 0..2 {
        for half in [0u8, 1] {
            let key = (0, z, half);
            let tri = grid.triangle(key);
            let result = partitions(&tri, &mut grid);
            assert_eq!(result, vec![(key, tri.to_vec())]);
        }
    }
}

fn rectangle(x0: f64, z0: f64, x1: f64, z1: f64) -> Poly3 {
    p(&[[x0, 0., z0], [x1, 0., z0], [x1, 0., z1], [x0, 0., z1]])
}

// test_a_small_area_cannot_hide_a_hole_wider_than_the_margin
#[test]
fn a_small_area_cannot_hide_a_hole_wider_than_the_margin() {
    let r = 0.012;
    let hole = p(&[[-r, 0., -r], [r, 0., -r], [r, 0., r], [-r, 0., r]]);
    assert!(area(&hole) < 8.0 * 8.0 * 1e-5);
    let candidates = triangles(&[
        rectangle(-1., -1., -r, 1.),
        rectangle(r, -1., 1., 1.),
        rectangle(-r, -1., r, -r),
        rectangle(-r, r, r, 1.),
    ]);
    let proof = coverage_certificate(&[hole], &candidates, MARGIN_M);
    assert_eq!(proof.get("complete").and_then(PyJson::as_bool), Some(false));
}

// test_long_micron_seam_is_certified_by_convex_distance_not_area
#[test]
fn long_micron_seam_is_certified_by_convex_distance_not_area() {
    let seam = p(&[
        [0., 0., -0.00002],
        [8., 0., -0.00002],
        [8., 0., 0.],
        [0., 0., 0.],
    ]);
    let candidates: Vec<Tri3> = vec![[[0., 0., 0.], [8., 0., 0.], [8., 0., 8.]]];
    let proof = coverage_certificate(&[seam], &candidates, MARGIN_M);
    assert_eq!(proof.get("complete").and_then(PyJson::as_bool), Some(true));
    assert!(proof.get("upper_bound_m").and_then(PyJson::as_f64).unwrap() <= 0.00002);
}

// test_vertical_reference_facet_has_a_continuous_3d_bound
#[test]
fn vertical_reference_facet_has_a_continuous_3d_bound() {
    let positions = [[0., 0., 0.], [1., 0., 0.], [0., 0., 1.], [1., 0., 1.]];
    let mut grid = Grid::new(&positions, None).unwrap();
    let tri: Tri3 = [[0., 0.005, 0.], [0., 0.005, 1.], [0., 0.004, 0.5]];
    assert!(plane(&tri).is_none());
    assert!(nonempty_3d(&tri));
    let proof = vertical_bound(&tri, &mut grid, &[]).unwrap();
    assert_eq!(proof.get("complete").and_then(PyJson::as_bool), Some(true));
    assert!(proof.get("fragments").and_then(PyJson::as_f64).unwrap() > 0.0);
    assert!((proof.get("upper_bound_m").and_then(PyJson::as_f64).unwrap() - 0.005).abs() < 5e-8);
}

// test_uniform_grid_rejects_nan_and_missing_vertices
#[test]
fn uniform_grid_rejects_nan_and_missing_vertices() {
    assert!(Grid::new(&[[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]], None).is_err());
    assert!(Grid::new(
        &[[0., 0., 0.], [1., 0., 0.], [0., f64::NAN, 1.], [1., 0., 1.]],
        None
    )
    .is_err());
}

// test_truthy_string_cannot_exempt_a_large_donor_gap
#[test]
fn truthy_string_cannot_exempt_a_large_donor_gap() {
    let receipt = pj(
        r#"{"schema":1,"status":"pass","complete":true,"reference":{"kind":"heightfield"},
        "margin_m":0.01,"worst_excess_m":0.0,"surfaces":[{"name":"terrain_base","status":"pass",
        "complete":true,"triangles":1,"worst_m":100.0,"baseline_m":100.0,"excess_m":0.0,
        "missing_area_m2":0.0,"overcut_area_m2":0.0,"reference_bytes_identical":"false",
        "coverage_complete":true,"coverage_upper_bound_m":0.0}]}"#,
    );
    assert!(!terrain_problems(&receipt).is_empty());
}

// test_receipt_structure_does_not_turn_unknown_status_into_pass
#[test]
fn receipt_structure_does_not_turn_unknown_status_into_pass() {
    let receipt = pj(
        r#"{"schema":1,"complete":true,"status":"not_checked","reference":{},"margin_m":0.01,"surfaces":[]}"#,
    );
    assert!(!terrain_problems(&receipt).is_empty());
}

/// TerrainDrawIntegrationTests.setUp: real manifest.ron files replace the read_ron patch.
struct Draw {
    _tmp: TempDir,
    reference: PathBuf,
    source: PathBuf,
    manifest: PyJson,
}

impl Draw {
    fn new() -> Self {
        let tmp = TempDir::new("terrain_draw");
        let reference = tmp.0.join("ref");
        let source = tmp.0.join("src");
        let manifest = pj(
            r#"{"source_game":"bf1","terrain_glb":"base.glb","lowres_glb":"far.glb",
            "terrain_cutters":[],"textures":["ground","far_tex"],
            "sky":{"terrain_enable":1.0,"low_res_terrain":"far_tex","low_res_max_distance":2000.0},
            "lighting":{"near_scene_range":[0.0,100.0,150.0],"far_scene_range":1000.0}}"#,
        );
        for root in [&reference, &source] {
            let folder = root.join("map");
            fs::create_dir_all(folder.join("textures")).unwrap();
            fs::write(folder.join("base.glb"), glb("ground", 0.0, 0.0, None, true)).unwrap();
            fs::write(
                folder.join("far.glb"),
                glb("ignored_far_binding", 0.0, 0.0, None, true),
            )
            .unwrap();
            for name in ["ground", "far_tex"] {
                fs::write(folder.join(format!("textures/{name}.ktx2")), ktx_default()).unwrap();
            }
        }
        Self {
            _tmp: tmp,
            reference,
            source,
            manifest,
        }
    }

    fn src(&self, rel: &str) -> PathBuf {
        self.source.join("map").join(rel)
    }

    fn check(&self, source: Option<&PyJson>) -> PyJson {
        write_manifest(&self.reference, &self.manifest);
        write_manifest(&self.source, source.unwrap_or(&self.manifest));
        terrain_map(&self.reference, &self.source, "map")
    }
}

fn write_manifest(root: &Path, manifest: &PyJson) {
    fs::write(root.join("map/manifest.ron"), to_ron(manifest)).unwrap();
}

// test_an_improvement_has_zero_excess_and_a_valid_receipt
// Python patched measure/reference_data to give a 0.01 m reference residual and
// a 0.001 m source residual on terrain_base. Here the same rule runs on real
// geometry through the far terrain row: the reference far sheet sits 0.01 m off
// the heightfield and the source far sheet 0.001 m.
#[test]
fn an_improvement_has_zero_excess_and_a_valid_receipt() {
    let d = Draw::new();
    fs::write(
        d.reference.join("map/far.glb"),
        glb("ignored_far_binding", 0.0, 0.01, None, true),
    )
    .unwrap();
    fs::write(
        d.src("far.glb"),
        glb("ignored_far_binding", 0.0, 0.001, None, true),
    )
    .unwrap();
    let receipt = d.check(None);
    let rows = receipt.get("surfaces").and_then(PyJson::as_arr).unwrap();
    let far = rows.iter().find(|r| s(r, "name") == "terrain_far").unwrap();
    assert!(far.get("worst_m").and_then(PyJson::as_f64).unwrap() > 0.0);
    assert_eq!(far.get("excess_m").and_then(PyJson::as_f64), Some(0.0));
    assert_eq!(s(&receipt, "status"), "pass");
    assert!(terrain_problems(&receipt).is_empty());
}

// test_identical_geometry_cannot_hide_disabled_terrain
#[test]
fn identical_geometry_cannot_hide_disabled_terrain() {
    let d = Draw::new();
    let mut source = d.manifest.clone();
    *at_mut(&mut source, &["sky", "terrain_enable"]) = PyJson::Int(0);
    let result = d.check(Some(&source));
    assert_eq!(s(&result, "status"), "offender");
    assert_eq!(s(result.get("dependencies").unwrap(), "status"), "offender");
}

// test_existing_texture_file_must_be_in_the_loaded_registry
#[test]
fn existing_texture_file_must_be_in_the_loaded_registry() {
    let d = Draw::new();
    let mut source = d.manifest.clone();
    *at_mut(&mut source, &["textures"]) = pj(r#"["far_tex"]"#);
    assert!(d.src("textures/ground.ktx2").is_file());
    assert_eq!(s(&d.check(Some(&source)), "status"), "offender");
}

// test_opaque_far_geometry_can_disappear_through_texture_alpha
#[test]
fn opaque_far_geometry_can_disappear_through_texture_alpha() {
    let d = Draw::new();
    fs::write(d.src("textures/far_tex.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    assert_eq!(s(&d.check(None), "status"), "offender");
}

// test_passing_terrain_receipt_requires_render_dependencies
#[test]
fn passing_terrain_receipt_requires_render_dependencies() {
    let d = Draw::new();
    let mut receipt = d.check(None);
    assert_eq!(s(&receipt, "status"), "pass");
    assert!(terrain_problems(&receipt).is_empty());
    remove_key(&mut receipt, "dependencies");
    assert!(!terrain_problems(&receipt).is_empty());
}
