//! Unit tests for scene, gpu_identity, contact, collision_check, and probe_sweep
//! (ports of test_render_gpu_bounds.py, test_render_identity_baseline.py,
//! test_render_contact_check.py, test_render_collision_check.py,
//! test_render_alignment_probe.py, test_render_alignment_sweep.py).

use crate::alignment::collision_check::{
    certificate_problems, compare_map, continuous_alignment, DEFAULT_TOLERANCE_M, MARGIN_REASON,
    METHOD, SCHEMA,
};
use crate::alignment::collision_cli::report_problems;
use crate::alignment::contact::{
    absolute_contact, analytic_proxy, axis_frame, contact_problems, layer_bodies, ContactSurface,
};
use crate::alignment::gpu_identity::{
    bounds_problems, draw_envelope, envelope_problems, group_bounds, identity_problems,
    native_anomaly_identity,
};
use crate::alignment::probe::measure_map;
use crate::alignment::query_frame::Transform3;
use crate::alignment::scene::{
    camera_descriptor, camera_problems, camera_visibility_certificate, load_surface, Scene,
};
use crate::alignment::sweep::{sweep_objects, sweep_terrain};
use crate::alignment::sweep_gate::{
    default_gate_known, default_gate_unmeasured, gate_problems, GATE_CEILING_M, GATE_SLACK_M,
};
use crate::alignment::terrain_deps::KTX2_MAGIC;
use crate::version::py_json::PyJson;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn make_tmp_dir(tag: &str) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("xtask_align_c3_{tag}_{pid}_{n}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_box_glb(path: &Path, half: f32, shift_y: f32, mat_name: &str, mode: &str) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let h = half;
    let y0 = -h + shift_y;
    let y1 = h + shift_y;
    let positions: [[f32; 3]; 8] = [
        [-h, y0, -h],
        [h, y0, -h],
        [h, y1, -h],
        [-h, y1, -h],
        [-h, y0, h],
        [h, y0, h],
        [h, y1, h],
        [-h, y1, h],
    ];
    let indices: [u32; 36] = [
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    let mut bin = Vec::new();
    for p in positions {
        for v in p {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    let pos_len = bin.len();
    for i in indices {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    let idx_len = bin.len() - pos_len;
    let json_text = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":8,"type":"VEC3"}},{{"bufferView":1,"componentType":5125,"count":36,"type":"SCALAR"}}],"materials":[{{"name":"{}","alphaMode":"{}"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}]}}"#,
        bin.len(),
        pos_len,
        pos_len,
        idx_len,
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

fn write_ktx2(path: &Path, alpha_byte: u8) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    let dfd_offset = 104u32;
    let dfd_len = 8u32;
    let data_offset = u64::from(dfd_offset + dfd_len);
    let mut out = Vec::new();
    out.extend_from_slice(KTX2_MAGIC);
    out.extend_from_slice(&37u32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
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
    out.extend_from_slice(&16u64.to_le_bytes());
    out.extend_from_slice(&16u64.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    for _ in 0..4 {
        out.extend_from_slice(&[200, 200, 200, alpha_byte]);
    }
    fs::write(path, out).unwrap();
}

fn build_mini_bake(root: &Path, half: f32, shift_y: f32, negative_box_dim: bool) {
    let m = root.join("m1");
    fs::create_dir_all(m.join("models")).unwrap();
    fs::create_dir_all(m.join("textures")).unwrap();
    fs::create_dir_all(root.join("common_bf1/models")).unwrap();
    fs::create_dir_all(root.join("common_bf1/textures")).unwrap();
    fs::create_dir_all(root.join("classes")).unwrap();
    fs::create_dir_all(root.join("side_bf1/vehicles/rep/models")).unwrap();
    fs::create_dir_all(root.join("side_bf1/soldiers")).unwrap();
    fs::write(
        root.join("common_bf1/common.ron"),
        "(classes: [], geometries: [], models: [], textures: [])",
    )
    .unwrap();
    fs::write(
        root.join("classes/bf1_props.ron"),
        r#"[(name: "wall_cls", base: "building", props: [])]"#,
    )
    .unwrap();
    fs::write(
        root.join("side_bf1/vehicles/rep/vehicles.ron"),
        "(textures: [])",
    )
    .unwrap();
    fs::write(root.join("side_bf1/soldiers/rep.ron"), "()").unwrap();
    write_ktx2(&m.join("textures/stone.ktx2"), 255);
    write_box_glb(&m.join("models/wall.glb"), half, shift_y, "stone", "OPAQUE");
    let dx = if negative_box_dim { -half } else { half };
    fs::write(
        m.join("manifest.ron"),
        format!(
            r#"(
            source_game: "bf1",
            models: ["wall"],
            textures: ["stone"],
            classes: [(name: "wall_cls", base: "building", geometry: Some("wall"), collision: [])],
            geometries: [(name: "wall", model: "wall", lods: [])],
            collision: [(
                geometry: "wall",
                prims: [(
                    name: "b0",
                    kind: "box",
                    mask: 0,
                    dims: [{dx}, {half}, {half}],
                    rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    translation: [0.0, 0.0, 0.0]
                )]
            )],
            instances: [(
                name: "wall_0",
                class: "wall_cls",
                rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                translation: [0.0, 0.0, 0.0],
                props: []
            )],
            layers: []
        )"#
        ),
    )
    .unwrap();
}

#[test]
fn gpu_bounds_camera_contact_and_compare_map_pass() {
    let dir = make_tmp_dir("pass");
    let ref_root = dir.join("ref");
    let src_root = dir.join("src");
    build_mini_bake(&ref_root, 3.0, 0.0, false);
    build_mini_bake(&src_root, 3.0, 0.0, false);

    let mut ref_scene = Scene::load(&ref_root, "m1", true).unwrap();
    let mut src_scene = Scene::load(&src_root, "m1", false).unwrap();

    // Camera visibility (6m box does not fade).
    let cam_desc = camera_descriptor(&ref_scene, &ref_scene.instances[0].1).unwrap();
    assert_eq!(
        cam_desc.get("can_fade").and_then(|v| v.as_bool()),
        Some(false)
    );
    let cam_cert = camera_visibility_certificate(&ref_scene, &src_scene, (0, 0)).unwrap();
    assert!(camera_problems(&cam_cert).is_empty());

    // GPU draw envelope & group bounds.
    let model_path = ref_root.join("m1/models/wall.glb");
    let env = draw_envelope(std::slice::from_ref(&model_path), &ref_scene.instances[0].1).unwrap();
    assert!(envelope_problems(&env).is_empty());
    let gb = group_bounds(
        &mut ref_scene,
        &mut src_scene,
        (0, 0),
        std::slice::from_ref(&model_path),
        std::slice::from_ref(&src_root.join("m1/models/wall.glb")),
    )
    .unwrap();
    assert!(bounds_problems(&gb, DEFAULT_TOLERANCE_M).is_empty());

    // Contact proxies, layer_bodies, axis_frame, absolute_contact.
    assert_eq!(
        layer_bodies(&[("a".into(), 1), ("b".into(), 16)], &[], "soldier"),
        vec![true, false]
    );
    assert!(axis_frame(&Transform3 {
        rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0, 0.0, 0.0],
    }));
    let (box_tris, box_err) = analytic_proxy("box", [1.0, 1.0, 1.0], 0.001).unwrap();
    assert_eq!(box_tris.len(), 12);
    assert_eq!(box_err, 0.0);
    let (cyl_tris, cyl_err) = analytic_proxy("cylinder", [1.0, 2.0, 1.0], 0.001).unwrap();
    assert!(!cyl_tris.is_empty() && cyl_err <= 0.001);
    let (sph_tris, sph_err) = analytic_proxy("sphere", [1.0, 1.0, 1.0], 0.01).unwrap();
    assert!(!sph_tris.is_empty() && sph_err <= 0.01);

    let cs = ContactSurface::build(&ref_scene, (0, 0), true).unwrap();
    assert_eq!(cs.catalog.len(), 1);
    assert_eq!(cs.patches.len(), 12);
    assert!(cs.mesh.is_some());

    let abs = absolute_contact(
        &mut ref_scene,
        &mut src_scene,
        (0, 0),
        std::slice::from_ref(&src_root.join("m1/models/wall.glb")),
        DEFAULT_TOLERANCE_M,
        5000,
    );
    assert_eq!(abs.get("status").and_then(|v| v.as_str()), Some("pass"));
    assert!(contact_problems(&abs, DEFAULT_TOLERANCE_M).is_empty());
    assert!(certificate_problems(&abs, DEFAULT_TOLERANCE_M).is_empty());

    // compare_map full pass.
    let row = compare_map(
        &ref_root,
        &src_root,
        "m1",
        "src",
        DEFAULT_TOLERANCE_M,
        32,
        5000,
        None,
    )
    .unwrap();
    assert_eq!(
        row.get("counts")
            .and_then(|c| c.get("pass"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    assert_eq!(
        row.get("terrain")
            .and_then(|t| t.get("status"))
            .and_then(|v| v.as_str()),
        Some("pass")
    );
    assert_eq!(
        row.get("attachment")
            .and_then(|t| t.get("status"))
            .and_then(|v| v.as_str()),
        Some("pass")
    );

    // Shifted source art by 0.20 m -> continuous_alignment detects offender, compare_map unmeasured.
    build_mini_bake(&src_root, 3.0, 0.20, false);
    let r_surf = load_surface(&ref_root.join("m1/models/wall.glb")).unwrap();
    let s_surf = load_surface(&src_root.join("m1/models/wall.glb")).unwrap();
    let ca = continuous_alignment(
        &ref_scene,
        "wall",
        &r_surf,
        &s_surf,
        DEFAULT_TOLERANCE_M,
        5000,
        true,
    )
    .unwrap();
    assert_eq!(ca.get("status").and_then(|v| v.as_str()), Some("offender"));

    // Probe & sweep detect shifted offender cleanly.
    let probe_row = measure_map(&ref_root, &src_root, "m1", "src", 32, &[]).unwrap();
    assert_eq!(
        probe_row
            .get("counts")
            .and_then(|c| c.get("offender"))
            .and_then(|v| v.as_i64()),
        Some(1)
    );
    let mut rs2 = Scene::load(&ref_root, "m1", true).unwrap();
    let mut ss2 = Scene::load(&src_root, "m1", false).unwrap();
    let sw = sweep_objects(&mut rs2, &mut ss2, 32).unwrap();
    assert!(!sw
        .get("witnesses")
        .and_then(|v| v.as_arr())
        .unwrap()
        .is_empty());
    let st = sweep_terrain(&ref_root, &src_root, "m1");
    assert_eq!(st.get("status").and_then(|v| v.as_str()), Some("pass"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn native_anomaly_identity_and_gate_problems() {
    let dir = make_tmp_dir("anom");
    let ref_root = dir.join("ref");
    let src_root = dir.join("src");
    build_mini_bake(&ref_root, 3.0, 0.0, true);
    build_mini_bake(&src_root, 3.0, 0.0, true);

    let mut rs = Scene::load(&ref_root, "m1", true).unwrap();
    let mut ss = Scene::load(&src_root, "m1", false).unwrap();
    let base = native_anomaly_identity(
        &mut rs,
        &mut ss,
        (0, 0),
        "invalid collision primitive dimensions: box 'b0' [-3.0, 3.0, 3.0]",
    )
    .expect("identical signed-box anomaly should prove zero differential");
    assert_eq!(
        base.get("status").and_then(|v| v.as_str()),
        Some("baseline_input_identity")
    );
    assert!(identity_problems(&base).is_empty());

    // Tampered report rejected by report_problems.
    let fake_report = PyJson::obj_ord([
        ("schema", PyJson::Int(SCHEMA)),
        ("complete", PyJson::Bool(true)),
        ("method", PyJson::Str(METHOD.to_string())),
        ("tolerance_m", PyJson::Float(DEFAULT_TOLERANCE_M)),
        ("margin_reason", PyJson::Str(MARGIN_REASON.to_string())),
        (
            "reference",
            PyJson::Str(ref_root.to_string_lossy().into_owned()),
        ),
        ("maps", PyJson::Arr(Vec::new())),
    ]);
    assert!(!report_problems(
        &fake_report,
        &ref_root,
        &[format!("src={}", src_root.display())],
        DEFAULT_TOLERANCE_M
    )
    .is_empty());

    // gate_problems catches unlisted offender above ceiling and passes listed ones within slack.
    let known = default_gate_known();
    let unm = default_gate_unmeasured();
    let sweep_rep = PyJson::obj_ord([(
        "maps",
        PyJson::Arr(vec![PyJson::obj_ord([
            ("source", PyJson::Str("xbox".to_string())),
            ("map", PyJson::Str("bf1_bes2".to_string())),
            (
                "objects",
                PyJson::obj_ord([(
                    "witnesses",
                    PyJson::Arr(vec![
                        PyJson::obj_ord([
                            ("geometry", PyJson::Str("bes2_bldg_mall".to_string())),
                            ("state", PyJson::Str("model".to_string())),
                            ("scene_extra_m", PyJson::Float(0.45)),
                            ("in_playable_boundary", PyJson::Bool(true)),
                            ("below_all_ps2_terrain", PyJson::Bool(false)),
                            ("instant_action", PyJson::Bool(true)),
                            (
                                "world",
                                PyJson::Arr(vec![
                                    PyJson::Float(1.0),
                                    PyJson::Float(2.0),
                                    PyJson::Float(3.0),
                                ]),
                            ),
                        ]),
                        PyJson::obj_ord([
                            ("geometry", PyJson::Str("unlisted_wall".to_string())),
                            ("state", PyJson::Str("model".to_string())),
                            ("scene_extra_m", PyJson::Float(0.50)),
                            ("in_playable_boundary", PyJson::Bool(true)),
                            ("below_all_ps2_terrain", PyJson::Bool(false)),
                            ("instant_action", PyJson::Bool(true)),
                            (
                                "world",
                                PyJson::Arr(vec![
                                    PyJson::Float(4.0),
                                    PyJson::Float(5.0),
                                    PyJson::Float(6.0),
                                ]),
                            ),
                        ]),
                    ]),
                )]),
            ),
            (
                "terrain",
                PyJson::obj_ord([("worst_excess_m", PyJson::Float(0.0))]),
            ),
        ])]),
    )]);
    let probs = gate_problems(&sweep_rep, GATE_CEILING_M, &known, &unm, GATE_SLACK_M);
    assert_eq!(probs.len(), 1);
    assert!(probs[0].contains("unlisted_wall"));
    assert!(gate_problems(
        &PyJson::obj_ord([("maps", PyJson::Arr(Vec::new()))]),
        GATE_CEILING_M,
        &HashMap::new(),
        &HashMap::new(),
        GATE_SLACK_M,
    )
    .is_empty());

    let _ = fs::remove_dir_all(&dir);
}
