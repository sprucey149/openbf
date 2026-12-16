//! Tests for alignment terrain checks and terrain receipt validation.

use crate::alignment::port_fixtures::{glb, ktx, ktx_default, TempDir};
use crate::alignment::surface::Tri3;
use crate::alignment::terrain_check::{
    area, coverage_certificate_typed, difference, height, nonempty_3d, partitions, plane, subtract,
    terrain_map_typed, terrain_problems_val, triangles, vertical_bound_typed, Cutter, Grid, Poly3,
    TerrainReceipt, MARGIN_M,
};
use crate::alignment::terrain_deps::to_value;
use crate::json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn p(v: &[[f64; 3]]) -> Poly3 {
    v.to_vec()
}

fn jv(text: &str) -> Value {
    Value::parse(text).unwrap()
}

fn val_to_ron(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::BigInt(s) => s.clone(),
        Value::Float(f) => format!("{f:?}"),
        Value::Str(s) => format!("{s:?}"),
        Value::Arr(a) => {
            let items: Vec<String> = a.iter().map(val_to_ron).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Obj(m) => {
            let items: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{k}: {}", val_to_ron(v)))
                .collect();
            format!("({})", items.join(", "))
        }
    }
}

fn val_at_mut<'a>(root: &'a mut Value, path: &[&str]) -> &'a mut Value {
    let mut cur = root;
    for key in path {
        cur = match cur {
            Value::Obj(entries) => &mut entries.iter_mut().find(|(k, _)| k == key).unwrap().1,
            _ => panic!("expected object for {key}"),
        };
    }
    cur
}

fn val_remove_key(obj: &mut Value, key: &str) {
    if let Value::Obj(entries) = obj {
        entries.retain(|(k, _)| k != key);
    }
}

#[test]
fn polygon_difference_and_coplanar_cutter() {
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

    let poly = p(&[[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]]);
    let cutter = Cutter {
        planes: vec![[0., 1., 0., 0.], [1., 0., 0., -0.5]],
    };
    let result = subtract(poly, &[cutter]);
    assert_eq!(result.len(), 1);
    assert_eq!(area(&result[0]), 0.5);
}

#[test]
fn continuous_partition_hill_and_alternating_diagonals() {
    let mut hill_pos = Vec::new();
    let mut flat_pos = Vec::new();
    for z in 0..3 {
        for x in 0..3 {
            let y = if (x, z) == (1, 1) { 2.0 } else { 0.0 };
            hill_pos.push([x as f64, y, z as f64]);
            flat_pos.push([x as f64, 0.0, z as f64]);
        }
    }
    let mut hill = Grid::new(&hill_pos, None).unwrap();
    let tri: Tri3 = [[0., 0., 0.], [0., 0., 2.], [2., 0., 2.]];
    assert!(tri
        .iter()
        .all(|q| q[1] == hill.point(q[0] as i64, q[2] as i64)[1]));
    let mut worst = 0.0f64;
    for (key, poly) in partitions(&tri, &mut hill) {
        let target = plane(&hill.triangle(key)).unwrap();
        for q in &poly {
            worst = worst.max((height(*q, target) - q[1]).abs());
        }
    }
    assert_eq!(worst, 2.0);

    let mut flat = Grid::new(&flat_pos, None).unwrap();
    for z in 0..2 {
        for half in [0u8, 1] {
            let key = (0, z, half);
            let tri = flat.triangle(key);
            assert_eq!(partitions(&tri, &mut flat), vec![(key, tri.to_vec())]);
        }
    }
}

fn rectangle(x0: f64, z0: f64, x1: f64, z1: f64) -> Poly3 {
    p(&[[x0, 0., z0], [x1, 0., z0], [x1, 0., z1], [x0, 0., z1]])
}

#[test]
fn coverage_certificate_hole_and_micron_seam() {
    let r = 0.012;
    let hole = p(&[[-r, 0., -r], [r, 0., -r], [r, 0., r], [-r, 0., r]]);
    assert!(area(&hole) < 8.0 * 8.0 * 1e-5);
    let candidates = triangles(&[
        rectangle(-1., -1., -r, 1.),
        rectangle(r, -1., 1., 1.),
        rectangle(-r, -1., r, -r),
        rectangle(-r, r, r, 1.),
    ]);
    let proof = coverage_certificate_typed(&[hole], &candidates, MARGIN_M);
    assert!(!proof.complete);

    let seam = p(&[
        [0., 0., -0.00002],
        [8., 0., -0.00002],
        [8., 0., 0.],
        [0., 0., 0.],
    ]);
    let seam_cands: Vec<Tri3> = vec![[[0., 0., 0.], [8., 0., 0.], [8., 0., 8.]]];
    let proof = coverage_certificate_typed(&[seam], &seam_cands, MARGIN_M);
    assert!(proof.complete);
    assert!(proof.upper_bound_m.unwrap() <= 0.00002);
}

#[test]
fn vertical_facet_bound_and_grid_validation() {
    let positions = [[0., 0., 0.], [1., 0., 0.], [0., 0., 1.], [1., 0., 1.]];
    let mut grid = Grid::new(&positions, None).unwrap();
    let tri: Tri3 = [[0., 0.005, 0.], [0., 0.005, 1.], [0., 0.004, 0.5]];
    assert!(plane(&tri).is_none());
    assert!(nonempty_3d(&tri));
    let proof = vertical_bound_typed(&tri, &mut grid, &[]).unwrap();
    assert!(proof.complete);
    assert!(proof.fragments > 0);
    assert!((proof.upper_bound_m.unwrap() - 0.005).abs() < 5e-8);

    assert!(Grid::new(&[[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]], None).is_err());
    assert!(Grid::new(
        &[[0., 0., 0.], [1., 0., 0.], [0., f64::NAN, 1.], [1., 0., 1.]],
        None
    )
    .is_err());
}

struct Draw {
    _tmp: TempDir,
    reference: PathBuf,
    source: PathBuf,
    manifest: Value,
}

impl Draw {
    fn new() -> Self {
        let tmp = TempDir::new("terrain_draw");
        let reference = tmp.0.join("ref");
        let source = tmp.0.join("src");
        let manifest = jv(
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

    fn check(&self, source: Option<&Value>) -> TerrainReceipt {
        write_manifest(&self.reference, &self.manifest);
        write_manifest(&self.source, source.unwrap_or(&self.manifest));
        terrain_map_typed(&self.reference, &self.source, "map")
    }
}

fn write_manifest(root: &Path, manifest: &Value) {
    fs::write(root.join("map/manifest.ron"), val_to_ron(manifest)).unwrap();
}

#[test]
fn terrain_problems_rejects_forged_fields_and_missing_deps() {
    let forged_ident = jv(
        r#"{"schema":1,"status":"pass","complete":true,"reference":{"kind":"heightfield"},
        "margin_m":0.01,"worst_excess_m":0.0,"surfaces":[{"name":"terrain_base","status":"pass",
        "complete":true,"triangles":1,"worst_m":100.0,"baseline_m":100.0,"excess_m":0.0,
        "missing_area_m2":0.0,"overcut_area_m2":0.0,"reference_bytes_identical":"false",
        "coverage_complete":true,"coverage_upper_bound_m":0.0}]}"#,
    );
    assert!(!terrain_problems_val(&forged_ident).is_empty());

    let unknown_status = jv(
        r#"{"schema":1,"complete":true,"status":"not_checked","reference":{},"margin_m":0.01,"surfaces":[]}"#,
    );
    assert!(!terrain_problems_val(&unknown_status).is_empty());

    let d = Draw::new();
    let receipt = d.check(None);
    assert_eq!(receipt.status, "pass");
    let mut val = to_value(&receipt);
    assert!(terrain_problems_val(&val).is_empty());
    val_remove_key(&mut val, "dependencies");
    assert!(!terrain_problems_val(&val).is_empty());
}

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
    let far = receipt
        .surfaces
        .iter()
        .find(|r| r.name == "terrain_far")
        .unwrap();
    assert!(far.measure.worst_m > 0.0);
    assert_eq!(far.excess_m, 0.0);
    assert_eq!(receipt.status, "pass");
    assert!(terrain_problems_val(&to_value(&receipt)).is_empty());
}

#[test]
fn draw_integration_disabled_unregistered_and_transparent_far() {
    let d = Draw::new();
    let mut source = d.manifest.clone();
    *val_at_mut(&mut source, &["sky", "terrain_enable"]) = Value::Int(0);
    let result = d.check(Some(&source));
    assert_eq!(result.status, "offender");
    assert_eq!(result.dependencies.status, "offender");

    let mut source = d.manifest.clone();
    *val_at_mut(&mut source, &["textures"]) = jv(r#"["far_tex"]"#);
    assert!(d.src("textures/ground.ktx2").is_file());
    assert_eq!(d.check(Some(&source)).status, "offender");

    fs::write(d.src("textures/far_tex.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    assert_eq!(d.check(None).status, "offender");
}

#[test]
fn polygon_split_area_and_difference() {
    use crate::alignment::terrain_check::{area, difference, split};
    let sq = vec![
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ];
    let (a, b) = split(&sq, [1.0, 0.0, 0.0, -0.5]);
    assert!((area(&a) - 0.5).abs() < 1e-12);
    assert!((area(&b) - 0.5).abs() < 1e-12);
    assert!(difference(vec![sq.clone()], &[sq]).is_empty());
}

// Restored from commit2_tests.rs (dropped in 057b4c46c).
#[test]
fn terrain_check_and_dependencies() {
    use crate::alignment::fingerprint::read_ron_value;
    use crate::alignment::port_fixtures::{write_raw_glb, write_rgba_ktx2};
    use crate::alignment::terrain_check::measure_typed;
    use crate::alignment::terrain_deps::{
        alpha_info, ktx_descriptor, policy_typed, terrain_dependencies_typed,
    };
    use crate::alignment::terrain_deps_validate::dependency_problems_val;

    let tmp = TempDir::new("terr_c2");
    let ref_root = tmp.0.join("ref");
    let src_root = tmp.0.join("src");
    let flat = [
        [0.0f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
    ];
    for root in [&ref_root, &src_root] {
        let map_dir = root.join("m1");
        fs::create_dir_all(map_dir.join("textures")).unwrap();
        fs::create_dir_all(root.join("common_bf1")).unwrap();
        fs::write(
            root.join("common_bf1/common.ron"),
            "(models: [], textures: [])",
        )
        .unwrap();
        write_rgba_ktx2(&map_dir.join("textures/ground.ktx2"), 2, 2, 128, 255);
        write_raw_glb(
            &map_dir.join("terrain.glb"),
            &flat,
            &[0, 2, 3, 0, 3, 1],
            "ground",
            "OPAQUE",
        );
        fs::write(
            map_dir.join("manifest.ron"),
            r#"(
                source_game: "bf1",
                terrain_glb: Some("terrain.glb"),
                textures: ["ground"],
                terrain_cutters: []
            )"#,
        )
        .unwrap();
    }
    let ktx = ktx_descriptor(&ref_root.join("m1/textures/ground.ktx2")).unwrap();
    assert_eq!((ktx.width, ktx.height, ktx.levels), (2, 2, 1));
    let alpha = alpha_info(&ref_root.join("m1/textures/ground.ktx2")).unwrap();
    assert_eq!((alpha.min_alpha, alpha.max_alpha), (255, 255));

    let rm = read_ron_value(&ref_root.join("m1/manifest.ron")).unwrap();
    let pol = policy_typed(&rm, false, false).unwrap();
    assert!(pol.base);

    let deps = terrain_dependencies_typed(&ref_root, &src_root, "m1", &rm, &rm);
    assert_eq!(deps.status, "pass");
    assert!(dependency_problems_val(&to_value(&deps)).is_empty());

    let receipt = terrain_map_typed(&ref_root, &src_root, "m1");
    assert_eq!(receipt.status, "pass");
    assert!(terrain_problems_val(&to_value(&receipt)).is_empty());

    // Raise source terrain above the 1 cm margin: offender, still a valid receipt.
    let raised = flat.map(|p| [p[0], 0.05, p[2]]);
    write_raw_glb(
        &src_root.join("m1/terrain.glb"),
        &raised,
        &[0, 2, 3, 0, 3, 1],
        "ground",
        "OPAQUE",
    );
    let bad = terrain_map_typed(&ref_root, &src_root, "m1");
    assert_eq!(bad.status, "offender");
    assert!(terrain_problems_val(&to_value(&bad)).is_empty());

    let mut grid = Grid::new(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
        ],
        None,
    )
    .unwrap();
    let (m_res, _) = measure_typed(
        &src_root.join("m1/terrain.glb"),
        &mut grid,
        &[],
        true,
        MARGIN_M,
    )
    .unwrap();
    assert!(m_res.height_worst_m > MARGIN_M);
}
