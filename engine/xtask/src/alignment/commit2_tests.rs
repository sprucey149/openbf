//! Unit tests for query_frame, class_inputs, input_stability, surface,
//! terrain_deps, terrain_check, model_deps, and attachment_check.

use crate::alignment::attachment_check::{attachment_map, attachment_problems};
use crate::alignment::class_inputs::ClassInputs;
use crate::alignment::fingerprint::read_ron;
use crate::alignment::input_stability::{
    capture_with, finish_with, problems_with, scan, source_snapshot_at,
};
use crate::alignment::model_deps::{
    coverage, dependency_problems as model_dep_problems, model_dependencies, route, DrawSceneCache,
    DrawSceneContext,
};
use crate::alignment::query_frame::{f32_checked, query_frame, Transform3};
use crate::alignment::surface::{
    art_certificate, primitive_distance, primitive_patches, require_rigid, Surface,
};
use crate::alignment::terrain_check::{
    area, difference, measure, split, terrain_map, terrain_problems, Grid, MARGIN_M,
};
use crate::alignment::terrain_deps::{
    alpha_info, dependency_problems as terrain_dep_problems, ktx_descriptor, policy,
    terrain_dependencies, KTX2_MAGIC,
};
use crate::version::py_json::PyJson;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn make_tmp_dir(tag: &str) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("xtask_align_c2_{tag}_{pid}_{n}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_glb(path: &Path, positions: &[[f32; 3]], indices: &[u32], mat_name: &str, mode: &str) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let mut bin = Vec::new();
    for p in positions {
        for &v in p {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    let pos_len = bin.len();
    for &i in indices {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    let idx_len = bin.len() - pos_len;
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let json_text = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":1,"componentType":5125,"count":{},"type":"SCALAR"}}],"materials":[{{"name":"{}","alphaMode":"{}"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}]}}"#,
        bin.len(),
        pos_len,
        pos_len,
        idx_len,
        positions.len(),
        indices.len(),
        mat_name,
        mode
    );
    let mut json_bytes = json_text.into_bytes();
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    fs::write(path, out).unwrap();
}

fn write_ktx2(path: &Path, width: u32, height: u32, alpha_byte: u8) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let pixels_len = (width as usize) * (height as usize) * 4;
    let dfd_offset = 80u32 + 24;
    let dfd_len = 8u32;
    let data_offset = u64::from(dfd_offset + dfd_len);
    let mut out = Vec::new();
    out.extend_from_slice(KTX2_MAGIC);
    out.extend_from_slice(&37u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&dfd_offset.to_le_bytes());
    out.extend_from_slice(&dfd_len.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&data_offset.to_le_bytes());
    out.extend_from_slice(&(pixels_len as u64).to_le_bytes());
    out.extend_from_slice(&(pixels_len as u64).to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    for _ in 0..(width * height) {
        out.extend_from_slice(&[128, 128, 128, alpha_byte]);
    }
    fs::write(path, out).unwrap();
}

#[test]
fn query_frame_and_ray_frame_bounds() {
    assert_eq!(f32_checked(1.5).unwrap(), 1.5);
    assert!(f32_checked(f64::NAN).is_err());

    let inst = Transform3 {
        rotation: [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
        translation: [10.0, 2.0, -5.0],
    };
    let qf = query_frame(&inst, None).unwrap();
    assert!((qf.rotation_error_per_unit - 3.064397648406898e-5).abs() < 1e-12);
    assert!((qf.translation_error_m - 0.00010200915916070938).abs() < 1e-12);
    assert_eq!(
        qf.to_json()
            .get("ray_frame_included")
            .and_then(|v| v.as_bool()),
        Some(true)
    );

    let bad = Transform3 {
        rotation: [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0, 0.0, 0.0],
    };
    assert!(query_frame(&bad, None).is_err());
    assert!(require_rigid(&bad).is_err());
}

#[test]
fn input_stability_detects_mutations() {
    let dir = make_tmp_dir("stab");
    let ref_dir = dir.join("ref");
    let src_dir = dir.join("src");
    fs::create_dir_all(&ref_dir).unwrap();
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(ref_dir.join("a.ron"), "(x: 1)").unwrap();
    fs::write(src_dir.join("a.ron"), "(x: 1)").unwrap();

    let src_dir_for_fake = dir.join("fake_repo");
    fs::create_dir_all(src_dir_for_fake.join("scripts")).unwrap();
    fs::write(src_dir_for_fake.join("scripts/dummy.rs"), "// ok\n").unwrap();
    let fake_src = || source_snapshot_at(&src_dir_for_fake);
    let cases = vec![("c".to_string(), src_dir.clone())];
    let before = capture_with(&ref_dir, &cases, fake_src);
    let clean = finish_with(&before, &ref_dir, &cases, fake_src);
    assert_eq!(clean.get("status").and_then(|v| v.as_str()), Some("pass"));
    assert!(problems_with(&clean, &ref_dir, &cases, fake_src).is_empty());

    fs::write(src_dir.join("a.ron"), "(x: 222)").unwrap();
    let dirty = finish_with(&before, &ref_dir, &cases, fake_src);
    assert_eq!(
        dirty.get("status").and_then(|v| v.as_str()),
        Some("unmeasured")
    );
    assert!(!problems_with(&dirty, &ref_dir, &cases, fake_src).is_empty());

    let scanned = scan(&ref_dir, &[".ron"]).unwrap();
    assert_eq!(
        scanned
            .get("files")
            .and_then(|v| v.as_arr())
            .map(|a| a.len()),
        Some(1)
    );
    let _ = fs::remove_dir_all(&dir);
}

// A real repo has several source parts. The receipt must still validate
// after it is written and read back, as validate-report does.
#[test]
fn multi_part_source_receipt_survives_json_round_trip() {
    let dir = make_tmp_dir("stab_rt");
    let ref_dir = dir.join("ref");
    let src_dir = dir.join("src");
    let repo = dir.join("repo");
    for d in [
        ref_dir.clone(),
        src_dir.clone(),
        repo.join("scripts"),
        repo.join("engine/crates/a"),
        repo.join("engine/xtask/src"),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(ref_dir.join("a.ron"), "(x: 1)").unwrap();
    fs::write(src_dir.join("a.ron"), "(x: 1)").unwrap();
    fs::write(repo.join("scripts/gates.py"), "# ok\n").unwrap();
    fs::write(repo.join("engine/crates/a/lib.rs"), "// a\n").unwrap();
    fs::write(repo.join("engine/xtask/src/main.rs"), "// x\n").unwrap();
    fs::write(repo.join("engine/Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(repo.join("engine/Cargo.lock"), "# lock\n").unwrap();
    let src = || source_snapshot_at(&repo);
    let cases = vec![("c".to_string(), src_dir.clone())];
    let before = capture_with(&ref_dir, &cases, src);
    let done = finish_with(&before, &ref_dir, &cases, src);
    assert_eq!(done.get("status").and_then(|v| v.as_str()), Some("pass"));
    let text = done.dumps_indent(2).unwrap();
    let read = PyJson::parse_ordered(&text).unwrap();
    assert_eq!(
        problems_with(&read, &ref_dir, &cases, src),
        Vec::<String>::new()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn class_inputs_chain_and_lifetime() {
    let dir = make_tmp_dir("cls");
    fs::create_dir_all(dir.join("classes")).unwrap();
    fs::create_dir_all(dir.join("map1")).unwrap();
    fs::write(
        dir.join("classes/bf1_props.ron"),
        r#"[
            (name: "base_prop", base: "prop", props: []),
            (name: "child_prop", base: "base_prop", props: []),
            (name: "destructible_prop", base: "base_prop", props: [(1956455267, "100")])
        ]"#,
    )
    .unwrap();
    let ci = ClassInputs::load(&dir, &dir.join("map1"), "bf1").unwrap();
    let (chain, _sha) = ci.chain("child_prop").unwrap();
    assert_eq!(chain.len(), 2);
    let ok = ci.static_lifetime(&["child_prop"]).unwrap();
    assert_eq!(ok.get("eligible").and_then(|v| v.as_bool()), Some(true));
    let missing = ci.missing_direct_class_consumers("base_prop").unwrap();
    assert_eq!(missing.get("skip").and_then(|v| v.as_bool()), Some(true));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn surface_primitive_and_art_certificate() {
    let verts = vec![
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 0.0, 2.0],
        [0.0, 0.0, 2.0],
    ];
    let idx = vec![0, 1, 2, 0, 2, 3];
    let s1 = Surface::new(&verts, &idx).unwrap();
    let verts2: Vec<[f64; 3]> = verts.iter().map(|p| [p[0], p[1] + 0.005, p[2]]).collect();
    let s2 = Surface::new(&verts2, &idx).unwrap();
    let cert_ok = art_certificate(&s1, &s2, 0.01, 2000).unwrap();
    assert_eq!(cert_ok.get("status").and_then(|v| v.as_str()), Some("pass"));
    let cert_fail = art_certificate(&s1, &s2, 0.001, 2000).unwrap();
    assert_eq!(
        cert_fail.get("status").and_then(|v| v.as_str()),
        Some("offender")
    );

    let box_prim = PyJson::obj_ord([
        ("kind", PyJson::Str("box".to_string())),
        ("name", PyJson::Str("b".to_string())),
        (
            "dims",
            PyJson::Arr(vec![
                PyJson::Float(1.0),
                PyJson::Float(1.0),
                PyJson::Float(1.0),
            ]),
        ),
        (
            "rotation",
            PyJson::Arr(vec![
                PyJson::Arr(vec![
                    PyJson::Float(1.0),
                    PyJson::Float(0.0),
                    PyJson::Float(0.0),
                ]),
                PyJson::Arr(vec![
                    PyJson::Float(0.0),
                    PyJson::Float(1.0),
                    PyJson::Float(0.0),
                ]),
                PyJson::Arr(vec![
                    PyJson::Float(0.0),
                    PyJson::Float(0.0),
                    PyJson::Float(1.0),
                ]),
            ]),
        ),
        (
            "translation",
            PyJson::Arr(vec![
                PyJson::Float(0.0),
                PyJson::Float(0.0),
                PyJson::Float(0.0),
            ]),
        ),
    ]);
    assert_eq!(primitive_patches(&box_prim, 0).unwrap().len(), 12);
    assert!((primitive_distance([2.0, 0.0, 0.0], &box_prim).unwrap() - 1.0).abs() < 1e-12);
}

#[test]
fn terrain_check_and_dependencies() {
    let dir = make_tmp_dir("terr");
    let ref_root = dir.join("ref");
    let src_root = dir.join("src");
    for root in [&ref_root, &src_root] {
        let map_dir = root.join("m1");
        fs::create_dir_all(map_dir.join("textures")).unwrap();
        let common_dir = root.join("common_bf1");
        fs::create_dir_all(&common_dir).unwrap();
        fs::write(common_dir.join("common.ron"), "(models: [], textures: [])").unwrap();
        write_ktx2(&map_dir.join("textures/ground.ktx2"), 2, 2, 255);
        let pos = vec![
            [0.0f32, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
        ];
        let idx = vec![0, 2, 3, 0, 3, 1];
        write_glb(&map_dir.join("terrain.glb"), &pos, &idx, "ground", "OPAQUE");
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

    let rm = read_ron(&ref_root.join("m1/manifest.ron")).unwrap();
    let pol = policy(&rm, false, false).unwrap();
    assert_eq!(pol.get("base").and_then(|v| v.as_bool()), Some(true));

    let deps = terrain_dependencies(&ref_root, &src_root, "m1", &rm, &rm);
    assert_eq!(deps.get("status").and_then(|v| v.as_str()), Some("pass"));
    assert!(terrain_dep_problems(&deps).is_empty());

    let receipt = terrain_map(&ref_root, &src_root, "m1");
    assert_eq!(receipt.get("status").and_then(|v| v.as_str()), Some("pass"));
    assert!(terrain_problems(&receipt).is_empty());

    // Raise source terrain above 1 cm margin -> offender.
    let raised_pos = vec![
        [0.0f32, 0.05, 0.0],
        [1.0, 0.05, 0.0],
        [0.0, 0.05, 1.0],
        [1.0, 0.05, 1.0],
    ];
    write_glb(
        &src_root.join("m1/terrain.glb"),
        &raised_pos,
        &[0, 2, 3, 0, 3, 1],
        "ground",
        "OPAQUE",
    );
    let bad_receipt = terrain_map(&ref_root, &src_root, "m1");
    assert_eq!(
        bad_receipt.get("status").and_then(|v| v.as_str()),
        Some("offender")
    );
    assert!(terrain_problems(&bad_receipt).is_empty());

    // Grid + polygon math checks.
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
    let (m_res, _) = measure(
        &src_root.join("m1/terrain.glb"),
        &mut grid,
        &[],
        true,
        MARGIN_M,
    )
    .unwrap();
    assert!(
        m_res
            .get("height_worst_m")
            .and_then(|v| v.as_f64())
            .unwrap()
            > MARGIN_M
    );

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
    let _ = fs::remove_dir_all(&dir);
}

struct StubScene {
    assets: PathBuf,
    folder: PathBuf,
    doc: PyJson,
    reference_art: bool,
    cache: DrawSceneCache,
}

impl DrawSceneContext for StubScene {
    fn assets(&self) -> &Path {
        &self.assets
    }
    fn folder(&self) -> &Path {
        &self.folder
    }
    fn doc(&self) -> &PyJson {
        &self.doc
    }
    fn reference_art(&self) -> bool {
        self.reference_art
    }
    fn draw_cache_mut(&mut self) -> &mut DrawSceneCache {
        &mut self.cache
    }
    fn world_instance_consumers(&self, _expected: &Path) -> Vec<PyJson> {
        Vec::new()
    }
}

#[test]
fn model_dependencies_routes_coverage_and_validation() {
    assert_eq!(route("foo", true), "textured");
    assert_eq!(route("", false), "disc_untextured_skip");
    assert_eq!(route("noicon", false), "dangling_skip");
    assert_eq!(route("missing", false), "lookup_failed_gray");
    assert_eq!(
        coverage("OPAQUE", "lit", 255, 255, Some((0, 0)), "textured"),
        "full"
    );
    assert_eq!(
        coverage("MASK", "lit", 255, 255, Some((255, 255)), "textured"),
        "full"
    );
    assert_eq!(
        coverage("MASK", "lit", 255, 255, Some((0, 0)), "textured"),
        "absent"
    );
    assert_eq!(
        coverage("BLEND", "glow", 255, 255, Some((0, 0)), "textured"),
        "full"
    );

    let dir = make_tmp_dir("mdeps");
    let map_dir = dir.join("m1");
    fs::create_dir_all(map_dir.join("models")).unwrap();
    fs::create_dir_all(map_dir.join("textures")).unwrap();
    fs::create_dir_all(dir.join("common_bf1")).unwrap();
    fs::write(
        dir.join("common_bf1/common.ron"),
        "(models: [], textures: [])",
    )
    .unwrap();
    write_ktx2(&map_dir.join("textures/wall.ktx2"), 2, 2, 255);
    let glb_path = map_dir.join("models/box.glb");
    write_glb(
        &glb_path,
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        &[0, 1, 2],
        "wall",
        "OPAQUE",
    );
    let doc = PyJson::obj_ord([
        ("source_game", PyJson::Str("bf1".to_string())),
        ("models", PyJson::Arr(vec![PyJson::Str("box".to_string())])),
        (
            "textures",
            PyJson::Arr(vec![PyJson::Str("wall".to_string())]),
        ),
    ]);
    let mut ref_scene = StubScene {
        assets: dir.clone(),
        folder: map_dir.clone(),
        doc: doc.clone(),
        reference_art: true,
        cache: DrawSceneCache::default(),
    };
    let mut src_scene = StubScene {
        assets: dir.clone(),
        folder: map_dir,
        doc,
        reference_art: false,
        cache: DrawSceneCache::default(),
    };
    let receipt = model_dependencies(
        &mut ref_scene,
        &mut src_scene,
        std::slice::from_ref(&glb_path),
        std::slice::from_ref(&glb_path),
    )
    .unwrap();
    assert_eq!(receipt.get("status").and_then(|v| v.as_str()), Some("pass"));
    assert!(model_dep_problems(&receipt).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn attachment_check_pass_and_water_offender() {
    let dir = make_tmp_dir("att");
    let ref_root = dir.join("ref");
    let src_root = dir.join("src");
    for root in [&ref_root, &src_root] {
        fs::create_dir_all(root.join("m1/textures")).unwrap();
        fs::create_dir_all(root.join("common_bf1/models")).unwrap();
        fs::create_dir_all(root.join("common_bf1/textures")).unwrap();
        fs::create_dir_all(root.join("side_bf1/vehicles/rep/models")).unwrap();
        fs::create_dir_all(root.join("side_bf1/soldiers")).unwrap();
        fs::create_dir_all(root.join("classes")).unwrap();
        fs::write(
            root.join("common_bf1/common.ron"),
            "(classes: [], geometries: [], textures: [])",
        )
        .unwrap();
        fs::write(
            root.join("side_bf1/vehicles/rep/vehicles.ron"),
            "(textures: [])",
        )
        .unwrap();
        fs::write(root.join("side_bf1/soldiers/rep.ron"), "()").unwrap();
        write_glb(
            &root.join("m1/water.glb"),
            &[[0.0, 2.0, 0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 1.0]],
            &[0, 1, 2],
            "water",
            "OPAQUE",
        );
        fs::write(
            root.join("m1/manifest.ron"),
            r#"(
                source_game: "bf1",
                textures: [],
                classes: [],
                geometries: [],
                instances: [],
                layers: [],
                water: Some((glb: "water.glb", height: 2.0))
            )"#,
        )
        .unwrap();
    }
    let ok = attachment_map(&ref_root, &src_root, "m1");
    assert_eq!(ok.get("status").and_then(|v| v.as_str()), Some("pass"));
    assert!(attachment_problems(&ok).is_empty());

    // Shift source water vertex above reference plane residual -> offender.
    write_glb(
        &src_root.join("m1/water.glb"),
        &[[0.0, 2.05, 0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 1.0]],
        &[0, 1, 2],
        "water",
        "OPAQUE",
    );
    let bad = attachment_map(&ref_root, &src_root, "m1");
    assert_eq!(bad.get("status").and_then(|v| v.as_str()), Some("offender"));
    assert!(attachment_problems(&bad).is_empty());
    let _ = fs::remove_dir_all(&dir);
}
