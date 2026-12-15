//! Ports of SceneTests in scripts/tests/test_render_collision_check.py, one
//! test per Python case. Python patched read_ron; these write manifest.ron and
//! classes.ron for each side instead (a patched reader that answered {} for
//! classes.ron is an empty raw class list here).

use crate::alignment::class_inputs::fnv;
use crate::alignment::collision_check::{compare_map, DEFAULT_MAX_CELLS};
use crate::alignment::collision_cli::certificate_problems;
use crate::alignment::fingerprint::glb_geometry;
use crate::alignment::gpu_identity::group_bounds;
use crate::alignment::port_fixtures::{arr_mut, at_mut, ktx, ktx_default, pj, s, to_ron, TempDir};
use crate::alignment::scene::{clear_surface_cache, Scene};
use crate::alignment::scene_surface::{camera_problems, camera_visibility_certificate};
use crate::version::py_json::PyJson;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) type V3 = [f64; 3];

/// Port of the module glb(): POSITION + u32 indices, one material.
pub(crate) fn cglb(path: &Path, vertices: &[V3], indices: &[u32], alpha_mode: Option<&str>) {
    let mut packed: Vec<u8> = Vec::new();
    for v in vertices {
        for c in v {
            packed.extend((*c as f32).to_le_bytes());
        }
    }
    for i in indices {
        packed.extend(i.to_le_bytes());
    }
    let material = match alpha_mode {
        Some(mode) => serde_json::json!({"name":"sheet","alphaMode":mode}),
        None => serde_json::json!({"name":"fixture_gray_lookup","alphaMode":"OPAQUE"}),
    };
    let doc = serde_json::json!({"asset":{"version":"2.0"},"buffers":[{"byteLength":packed.len()}],
        "bufferViews":[{"buffer":0,"byteLength":vertices.len()*12},
                       {"buffer":0,"byteOffset":vertices.len()*12,"byteLength":indices.len()*4}],
        "accessors":[{"bufferView":0,"componentType":5126,"type":"VEC3","count":vertices.len()},
                     {"bufferView":1,"componentType":5125,"type":"SCALAR","count":indices.len()}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0}]}],
        "materials":[material]});
    write_glb_doc(path, &doc, packed);
}

fn write_glb_doc(path: &Path, doc: &serde_json::Value, mut packed: Vec<u8>) {
    let mut header = serde_json::to_vec(doc).unwrap();
    while !header.len().is_multiple_of(4) {
        header.push(b' ');
    }
    while !packed.len().is_multiple_of(4) {
        packed.push(0);
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + header.len() + 8 + packed.len()) as u32).to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&header);
    out.extend((packed.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(packed);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, out).unwrap();
}

/// Port of edit_glb_document.
pub(crate) fn edit_glb(path: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let raw = fs::read(path).unwrap();
    let size = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
    let mut doc: serde_json::Value = serde_json::from_slice(&raw[20..20 + size]).unwrap();
    edit(&mut doc);
    let mut header = serde_json::to_vec(&doc).unwrap();
    while !header.len().is_multiple_of(4) {
        header.push(b' ');
    }
    let tail = &raw[20 + size..];
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + header.len() + tail.len()) as u32).to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&header);
    out.extend(tail);
    fs::write(path, out).unwrap();
}

fn shift(points: &[V3], dx: f64, dy: f64) -> Vec<V3> {
    points
        .iter()
        .map(|p| [p[0] + dx, p[1] + dy, p[2]])
        .collect()
}

const POINTS: [V3; 3] = [[0., 0., 0.], [2., 0., 0.], [0., 0., 2.]];

/// SceneTests.setUp.
pub(crate) struct Sc {
    _tmp: TempDir,
    pub reference: PathBuf,
    pub other: PathBuf,
    pub doc: PyJson,
    /// Source manifest when Python's reader returned a changed copy for the source.
    pub changed: Option<PyJson>,
    pub raw_classes: PyJson,
}

impl Sc {
    pub fn new() -> Self {
        let tmp = TempDir::new("scene");
        let reference = tmp.0.join("ref");
        let other = tmp.0.join("src");
        let doc = pj(
            r#"{"source_game":"bf1","classes":[{"name":"CLASS","geometry":"Geo"}],
            "geometries":[{"name":"geo","model":"MODEL"}],
            "instances":[{"name":"wall","class":"class","rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[0,0,0]}],
            "models":["model"],"textures":[],
            "collision":[{"geometry":"Geo","glb":"collision/geo.glb","prims":[]}],"paths":[],"layers":[]}"#,
        );
        for root in [&reference, &other] {
            cglb(
                &root.join("map/models/model.glb"),
                &POINTS,
                &[0, 1, 2],
                None,
            );
            cglb(
                &root.join("map/collision/geo.glb"),
                &POINTS,
                &[0, 1, 2],
                None,
            );
            fs::create_dir_all(root.join("common_bf1")).unwrap();
            fs::write(
                root.join("common_bf1/common.ron"),
                "(models: [], textures: [])",
            )
            .unwrap();
        }
        Self {
            _tmp: tmp,
            reference,
            other,
            doc,
            changed: None,
            raw_classes: pj(r#"[{"name":"CLASS","base":"prop","props":[]}]"#),
        }
    }

    pub fn write(&self) {
        for (root, doc) in [
            (&self.reference, &self.doc),
            (&self.other, self.changed.as_ref().unwrap_or(&self.doc)),
        ] {
            fs::write(root.join("map/manifest.ron"), to_ron(doc)).unwrap();
            fs::write(root.join("map/classes.ron"), to_ron(&self.raw_classes)).unwrap();
        }
        clear_surface_cache();
    }

    pub fn compare(&self, other: &Path, label: &str, tolerance: f64, samples: usize) -> PyJson {
        self.write();
        compare_map(
            &self.reference,
            other,
            "map",
            label,
            tolerance,
            samples,
            DEFAULT_MAX_CELLS,
            None,
        )
        .unwrap()
    }

    pub fn run_check(&self) -> PyJson {
        self.compare(&self.other, "source", 0.1, 32)
    }

    pub fn run_tight(&self) -> PyJson {
        self.compare(&self.other, "source", 0.01, 32)
    }

    pub fn cls0(&mut self) -> &mut PyJson {
        &mut arr_mut(&mut self.doc, &["classes"])[0]
    }

    pub fn inst0(&mut self) -> &mut PyJson {
        &mut arr_mut(&mut self.doc, &["instances"])[0]
    }

    pub fn inst(&self) -> PyJson {
        self.doc.get("instances").and_then(PyJson::as_arr).unwrap()[0].clone()
    }

    pub fn set(&mut self, key: &str, value: PyJson) {
        self.doc.set(key, value);
    }

    pub fn push(&mut self, key: &str, value: PyJson) {
        arr_mut(&mut self.doc, &[key]).push(value);
    }

    fn model(&self, root: &Path, name: &str) -> PathBuf {
        root.join("map/models").join(format!("{name}.glb"))
    }

    fn collision(&self, root: &Path) -> PathBuf {
        root.join("map/collision/geo.glb")
    }

    /// SceneTests.cutout.
    fn cutout(&mut self, root: &Path) {
        cglb(
            &self.model(root, "model"),
            &POINTS,
            &[0, 1, 2],
            Some("MASK"),
        );
        fs::create_dir_all(root.join("map/textures")).unwrap();
        self.set("textures", pj(r#"["sheet"]"#));
        fs::write(
            root.join("map/textures/sheet.ktx2"),
            ktx([0, 255, 0, 255], 255, 64),
        )
        .unwrap();
    }

    /// SceneTests.partitioned_scene.
    fn partitioned_scene(&mut self) -> Vec<PyJson> {
        let points: [V3; 4] = [[0., 0., 0.], [6., 0., 0.], [6., 0., 6.], [0., 0., 6.]];
        self.cls0().set("base", PyJson::Str("prop".into()));
        self.push(
            "classes",
            pj(r#"{"name":"other_class","base":"prop","geometry":"other_geo"}"#),
        );
        arr_mut(&mut self.raw_classes, &[])
            .push(pj(r#"{"name":"other_class","base":"prop","props":[]}"#));
        self.push(
            "geometries",
            pj(r#"{"name":"other_geo","model":"other_model"}"#),
        );
        self.push("models", PyJson::Str("other_model".into()));
        let mut other = self.inst();
        other.set("name", PyJson::Str("other".into()));
        other.set("class", PyJson::Str("other_class".into()));
        self.push("instances", other);
        for root in [self.reference.clone(), self.other.clone()] {
            cglb(&self.collision(&root), &points, &[0, 1, 2, 0, 2, 3], None);
        }
        cglb(
            &self.model(&self.reference, "model"),
            &points,
            &[0, 1, 2, 0, 2, 3],
            None,
        );
        cglb(&self.model(&self.other, "model"), &points, &[0, 1, 2], None);
        cglb(
            &self.model(&self.reference, "other_model"),
            &points,
            &[0, 1, 2],
            None,
        );
        cglb(
            &self.model(&self.other, "other_model"),
            &points,
            &[0, 1, 2, 0, 2, 3],
            None,
        );
        objects(&self.run_check())
    }

    fn boundary(&mut self, nodes: &[[f64; 2]]) {
        let nodes: Vec<String> = nodes
            .iter()
            .map(|[x, z]| format!("[[{x:?},0,{z:?}],[]]"))
            .collect();
        self.set(
            "paths",
            pj(&format!(
                r#"[{{"name":"boundary","nodes":[{}]}}]"#,
                nodes.join(",")
            )),
        );
    }
}

fn objects(report: &PyJson) -> Vec<PyJson> {
    report
        .get("objects")
        .and_then(PyJson::as_arr)
        .unwrap()
        .to_vec()
}

fn obj0(report: &PyJson) -> PyJson {
    objects(report).remove(0)
}

fn f(v: &PyJson, keys: &[&str]) -> f64 {
    let mut cur = v;
    for k in keys {
        cur = cur.get(k).unwrap_or_else(|| panic!("missing {k}"));
    }
    cur.as_f64().unwrap()
}

fn b(v: &PyJson, key: &str) -> Option<bool> {
    v.get(key).and_then(PyJson::as_bool)
}

fn sub<'a>(v: &'a PyJson, keys: &[&str]) -> &'a PyJson {
    let mut cur = v;
    for k in keys {
        cur = cur.get(k).unwrap_or_else(|| panic!("missing {k}"));
    }
    cur
}

// test_unchanged_art_passes_even_when_collision_is_simplified
#[test]
fn unchanged_art_passes_even_when_collision_is_simplified() {
    let t = Sc::new();
    for root in [&t.reference, &t.other] {
        cglb(
            &t.model(root, "model"),
            &shift(&POINTS, 0., 1.),
            &[0, 1, 2],
            None,
        );
    }
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "pass");
    assert_eq!(f(&row, &["collision_to_reference_max_m"]), 1.0);
    assert_eq!(f(&row, &["surface_residual_increase_max_m"]), 0.0);
}

// test_shifted_art_fails_with_same_collision
#[test]
fn shifted_art_fails_with_same_collision() {
    let t = Sc::new();
    let before = fs::read(t.collision(&t.other)).unwrap();
    cglb(
        &t.model(&t.other, "model"),
        &shift(&POINTS, 0., 2.),
        &[0, 1, 2],
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "offender");
    assert_eq!(f(&row, &["surface_residual_increase_max_m"]), 2.0);
    assert_eq!(fs::read(t.collision(&t.other)).unwrap(), before);
}

// test_different_collision_cannot_pass_as_art_alignment
#[test]
fn different_collision_cannot_pass_as_art_alignment() {
    let t = Sc::new();
    cglb(
        &t.collision(&t.other),
        &shift(&POINTS, 0., 1.),
        &[0, 1, 2],
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(b(&row, "collision_identical"), Some(false));
    assert!(s(&row, "error").contains("collision differs"));
}

/// The tests whose Python reader returned a changed source manifest and {} for classes.ron.
fn with_changed(t: &mut Sc, edit: impl FnOnce(&mut PyJson)) {
    let mut changed = t.doc.clone();
    edit(&mut changed);
    t.changed = Some(changed);
    t.raw_classes = pj("[]");
}

fn cls0_of(doc: &mut PyJson) -> &mut PyJson {
    &mut arr_mut(doc, &["classes"])[0]
}

// test_same_mesh_cannot_hide_a_different_collision_layer_policy
#[test]
fn same_mesh_cannot_hide_a_different_collision_layer_policy() {
    let mut t = Sc::new();
    with_changed(&mut t, |d| {
        cls0_of(d).set("collision", pj(r#"[["soldier","none"]]"#))
    });
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(b(&row, "class_collision_identical"), Some(false));
    assert!(s(&row, "error").contains("collision-layer"));
}

// test_collision_layer_keys_remain_case_sensitive_like_runtime
#[test]
fn collision_layer_keys_remain_case_sensitive_like_runtime() {
    let mut t = Sc::new();
    t.cls0().set("collision", pj(r#"[["soldier","none"]]"#));
    with_changed(&mut t, |d| {
        cls0_of(d).set("collision", pj(r#"[["Soldier","none"]]"#))
    });
    let row = obj0(&t.run_check());
    assert_eq!(b(&row, "class_collision_identical"), Some(false));
    assert_eq!(s(&row, "status"), "unmeasured");
}

// test_render_only_door_parts_are_not_a_physics_policy_mismatch
#[test]
fn render_only_door_parts_are_not_a_physics_policy_mismatch() {
    let mut t = Sc::new();
    t.cls0().set(
        "door",
        pj(r#"{"frames":2,"triggers":[],"prims":[],"parts":[]}"#),
    );
    with_changed(&mut t, |d| {
        *at_mut(cls0_of(d), &["door", "parts"]) =
            pj(r#"[{"submesh":4,"bone":"donor_piece","motion":[]}]"#)
    });
    assert_eq!(
        b(&obj0(&t.run_check()), "class_collision_identical"),
        Some(true)
    );
}

// test_door_primitive_tracks_remain_physical_policy
#[test]
fn door_primitive_tracks_remain_physical_policy() {
    let mut t = Sc::new();
    t.cls0().set(
        "door",
        pj(r#"{"frames":2,"triggers":[],"prims":[{"name":"body","motion":[]}],"parts":[]}"#),
    );
    with_changed(&mut t, |d| {
        arr_mut(cls0_of(d), &["door", "prims"])[0].set("motion", pj("[[[0,0,0,1],[0,1,0]]]"))
    });
    let row = obj0(&t.run_check());
    assert_eq!(b(&row, "class_collision_identical"), Some(false));
    assert_eq!(s(&row, "status"), "unmeasured");
}

// test_unused_collision_record_labels_do_not_change_the_surface
#[test]
fn unused_collision_record_labels_do_not_change_the_surface() {
    let mut t = Sc::new();
    with_changed(&mut t, |d| {
        arr_mut(d, &["collision"])[0].set("node", PyJson::Str("source_scene_label".into()))
    });
    assert_eq!(s(&obj0(&t.run_check()), "status"), "pass");
}

// test_dynamic_armed_building_keeps_its_intact_geometry
#[test]
fn dynamic_armed_building_keeps_its_intact_geometry() {
    let mut t = Sc::new();
    t.set("source_game", PyJson::Str("bf2".into()));
    fs::create_dir_all(t.reference.join("common_bf2")).unwrap();
    fs::create_dir_all(t.other.join("common_bf2")).unwrap();
    fs::write(
        t.reference.join("common_bf2/common.ron"),
        "(models: [], textures: [])",
    )
    .unwrap();
    fs::write(
        t.other.join("common_bf2/common.ron"),
        "(models: [], textures: [])",
    )
    .unwrap();
    t.cls0()
        .set("base", PyJson::Str("armedbuildingdynamic".into()));
    t.cls0().set("build_zone", PyJson::Str("pad".into()));
    t.push("classes", pj(r#"{"name":"pad","geometry":null}"#));
    assert_eq!(s(&obj0(&t.run_check()), "status"), "pass");
}

// test_added_inner_wall_is_seen_when_placed_bounds_are_unchanged
#[test]
fn added_inner_wall_is_seen_when_placed_bounds_are_unchanged() {
    let t = Sc::new();
    let mut reference: Vec<V3> = POINTS.to_vec();
    reference.extend([[0., 0., 0.], [0., 2., 0.], [0., 0., 0.]]);
    let indices = [0, 1, 2, 3, 4, 5];
    cglb(&t.model(&t.reference, "model"), &reference, &indices, None);
    let mut source = reference.clone();
    source.extend([[0.5, 0.3, 0.5], [1.3, 1.7, 0.5], [0.5, 1.7, 1.3]]);
    cglb(
        &t.model(&t.other, "model"),
        &source,
        &[0, 1, 2, 3, 4, 5, 6, 7, 8],
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(f(&row, &["render_bounds_max_delta_m"]), 0.0);
    assert_eq!(f(&row, &["surface_residual_increase_max_m"]), 0.0);
    assert!(f(&row, &["render_to_collision_residual_increase_max_m"]) > 0.1);
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "offender");
}

// test_missing_render_is_unmeasured
#[test]
fn missing_render_is_unmeasured() {
    let t = Sc::new();
    fs::remove_file(t.model(&t.other, "model")).unwrap();
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert!(s(&row, "error").contains("missing render model"));
}

// test_unchanged_cutout_base_control_passes
#[test]
fn unchanged_cutout_base_control_passes() {
    let mut t = Sc::new();
    for root in [t.reference.clone(), t.other.clone()] {
        t.cutout(&root);
    }
    assert_eq!(s(&obj0(&t.run_check()), "status"), "pass");
}

// test_reference_cutout_cannot_adopt_its_own_enhanced_texture
#[test]
fn reference_cutout_cannot_adopt_its_own_enhanced_texture() {
    let mut t = Sc::new();
    let r = t.reference.clone();
    t.cutout(&r);
    fs::write(
        r.join("map/textures/sheet.tier2.ktx2"),
        ktx([255, 0, 255, 0], 255, 64),
    )
    .unwrap();
    let row = obj0(&t.compare(&r, "mixed", 0.1, 32));
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(
        s(sub(&row, &["opacity_certificates", "model"]), "status"),
        "unmeasured"
    );
}

// test_cutout_face_cannot_certify_a_removed_opaque_duplicate
#[test]
fn cutout_face_cannot_certify_a_removed_opaque_duplicate() {
    let mut t = Sc::new();
    for root in [t.reference.clone(), t.other.clone()] {
        t.cutout(&root);
    }
    edit_glb(&t.model(&t.reference, "model"), |doc| {
        doc["materials"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"name":"opaque","alphaMode":"OPAQUE"}));
        let mut prim = doc["meshes"][0]["primitives"][0].clone();
        prim["material"] = serde_json::json!(1);
        doc["meshes"][0]["primitives"]
            .as_array_mut()
            .unwrap()
            .push(prim);
    });
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(
        s(sub(&row, &["opacity_certificates", "model"]), "status"),
        "unmeasured"
    );
}

// test_extra_outside_art_cannot_be_excluded_as_invisible
#[test]
fn extra_outside_art_cannot_be_excluded_as_invisible() {
    let mut t = Sc::new();
    t.boundary(&[[-1., -1.], [3., -1.], [3., 3.], [-1., 3.]]);
    let mut source = POINTS.to_vec();
    source.extend([[100., 0., 100.], [102., 0., 100.], [100., 0., 102.]]);
    cglb(
        &t.model(&t.other, "model"),
        &source,
        &[0, 1, 2, 3, 4, 5],
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "offender");
    assert!(f(&row, &["render_bounds_max_delta_m"]) > 90.0);
    assert_eq!(f(&row, &["playable_render_bounds_max_delta_m"]), 0.0);
}

// test_repeated_layer_names_keep_every_placement
#[test]
fn repeated_layer_names_keep_every_placement() {
    let mut t = Sc::new();
    let inst = t.inst();
    let layer = |inst: &PyJson| {
        PyJson::obj_ord([
            ("name", PyJson::Str("common".into())),
            ("instances", PyJson::Arr(vec![inst.clone()])),
        ])
    };
    t.set("layers", PyJson::Arr(vec![layer(&inst), layer(&inst)]));
    let report = t.run_check();
    assert_eq!(report.get("placements").and_then(PyJson::as_i64), Some(3));
    let ordinals: Vec<i64> = objects(&report)
        .iter()
        .map(|r| r.get("layer_ordinal").and_then(PyJson::as_i64).unwrap())
        .collect();
    assert_eq!(ordinals, vec![0, 1, 2]);
    assert_eq!(report.get("counts"), Some(&pj(r#"{"pass":3}"#)));
}

// test_submillimetre_boundary_vertex_does_not_create_a_false_tall_envelope
#[test]
fn submillimetre_boundary_vertex_does_not_create_a_false_tall_envelope() {
    let mut t = Sc::new();
    t.boundary(&[[0., -1.], [2., -1.], [2., 2.], [0., 2.]]);
    // Keep a far triangle so this is a nonfading building; this test
    // isolates boundary-subset discontinuity rather than camera fading.
    let reference: Vec<V3> = vec![[0., 5., 0.], [1., 0., 0.], [1., 0., 1.], [6., 0., 0.]];
    let indices = [0, 1, 2, 1, 3, 2];
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &reference, &indices, None);
    }
    cglb(&t.model(&t.reference, "model"), &reference, &indices, None);
    let mut source = reference.clone();
    source[0] = [-0.0001, 5., 0.];
    cglb(&t.model(&t.other, "model"), &source, &indices, None);
    let row = obj0(&t.run_check());
    assert!(f(&row, &["playable_render_bounds_max_delta_m"]) > 4.0);
    assert!(f(&row, &["render_bounds_max_delta_m"]) < 0.001);
    assert_eq!(b(&row, "render_bounds_regressed"), Some(false));
    assert_eq!(s(&row, "status"), "pass");
    assert_eq!(
        b(sub(&row, &["surface_certificate"]), "complete"),
        Some(true)
    );
}

// test_shifted_coplanar_detail_can_pass_with_continuous_contact_proof
#[test]
fn shifted_coplanar_detail_can_pass_with_continuous_contact_proof() {
    let mut t = Sc::new();
    t.boundary(&[[0., 0.], [3., 0.], [3., 3.], [0., 3.]]);
    let fixed: Vec<V3> = vec![[-10., 0., -10.], [10., 0., -10.], [0., 0., 10.]];
    let inside: Vec<V3> = vec![[0.2, 0., 0.2], [1., 0., 0.2], [0.2, 0., 1.]];
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &fixed, &[0, 1, 2], None);
    }
    let mut a = fixed.clone();
    a.extend(&inside);
    cglb(
        &t.model(&t.reference, "model"),
        &a,
        &[0, 1, 2, 3, 4, 5],
        None,
    );
    let mut c = fixed.clone();
    c.extend(shift(&inside, 1., 0.));
    cglb(&t.model(&t.other, "model"), &c, &[0, 1, 2, 3, 4, 5], None);
    let row = obj0(&t.run_check());
    assert_eq!(f(&row, &["render_bounds_max_delta_m"]), 0.0);
    assert!(f(&row, &["playable_render_bounds_max_delta_m"]) > 0.9);
    assert_eq!(f(&row, &["surface_samples_regressed"]), 0.0);
    assert_eq!(f(&row, &["render_to_collision_samples_regressed"]), 0.0);
    assert_eq!(s(&row, "status"), "pass");
    assert_eq!(
        b(sub(&row, &["surface_certificate"]), "complete"),
        Some(true)
    );
}

// test_art_entering_playable_bounds_cannot_hide_behind_outside_collision
#[test]
fn art_entering_playable_bounds_cannot_hide_behind_outside_collision() {
    let mut t = Sc::new();
    t.boundary(&[[-1., -1.], [3., -1.], [3., 3.], [-1., 3.]]);
    let outside = shift(&POINTS, 50., 0.);
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &outside, &[0, 1, 2], None);
    }
    cglb(&t.model(&t.reference, "model"), &outside, &[0, 1, 2], None);
    let row = obj0(&t.run_check());
    assert_eq!(f(&row, &["playable_samples"]), 0.0);
    assert!(f(&row, &["render_to_collision_residual_increase_max_m"]) > 40.0);
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "offender");
}

// test_improved_contact_without_art_correspondence_remains_unmeasured
#[test]
fn improved_contact_without_art_correspondence_remains_unmeasured() {
    let mut t = Sc::new();
    t.boundary(&[[-1., -1.], [3., -1.], [3., 3.], [-1., 3.]]);
    let outside = shift(&POINTS, 50., 0.);
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &outside, &[0, 1, 2], None);
    }
    cglb(&t.model(&t.other, "model"), &outside, &[0, 1, 2], None);
    let row = obj0(&t.run_check());
    assert_eq!(b(&row, "reference_art_in_play"), Some(true));
    assert_eq!(b(&row, "source_art_in_play"), Some(false));
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "unmeasured");
}

// test_outside_boundary_is_not_a_visibility_exemption
#[test]
fn outside_boundary_is_not_a_visibility_exemption() {
    let mut t = Sc::new();
    t.boundary(&[[50., 50.], [60., 50.], [50., 60.]]);
    cglb(
        &t.model(&t.other, "model"),
        &shift(&POINTS, 0., 2.),
        &[0, 1, 2],
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "offender");
    assert_eq!(f(&row, &["playable_samples"]), 0.0);
}

// test_tiny_face_omitted_by_diagnostics_still_fails_continuous_gate
#[test]
fn tiny_face_omitted_by_diagnostics_still_fails_continuous_gate() {
    let t = Sc::new();
    // More triangles than the diagnostic quota. Delete an interior face while
    // retaining its unused accessor vertices, a former sampled-pass escape.
    let mut points = Vec::new();
    for x in 0..400 {
        for (dx, dz) in [(0., 0.), (1., 0.), (0., 1.)] {
            points.push([f64::from(x) * 4. + dx, 0., dz]);
        }
    }
    let indices: Vec<u32> = (0..points.len() as u32).collect();
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &points, &indices, None);
    }
    cglb(&t.model(&t.reference, "model"), &points, &indices, None);
    let mut cut = indices[..603].to_vec();
    cut.extend(&indices[606..]);
    cglb(&t.model(&t.other, "model"), &points, &cut, None);
    let row = obj0(&t.compare(&t.other, "source", 0.1, 4));
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(s(&row, "local_object_status"), "unmeasured");
    assert!(
        f(
            &row,
            &["surface_certificate", "art_forward", "maximum_observed_m"]
        ) > 1.0
    );
    assert!(
        f(
            &row,
            &[
                "scene_surface_certificates",
                "model",
                "reference_to_source",
                "maximum_observed_m"
            ]
        ) > 1.0
    );
}

// test_no_collision_is_explicit_ps2_baseline_not_an_unchecked_pass
#[test]
fn no_collision_is_explicit_ps2_baseline_not_an_unchecked_pass() {
    let mut t = Sc::new();
    t.set("collision", pj("[]"));
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "baseline_visual_only");
    assert_eq!(
        b(sub(&row, &["surface_certificate"]), "complete"),
        Some(true)
    );
}

// test_no_geometry_is_explicit_ps2_baseline
#[test]
fn no_geometry_is_explicit_ps2_baseline() {
    let mut t = Sc::new();
    t.cls0().set("geometry", PyJson::Null);
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "baseline_no_render_geometry");
    assert!(s(&row, "baseline").contains("PS2"));
}

// test_absent_class_in_both_builds_requires_identical_runtime_inputs
#[test]
fn absent_class_in_both_builds_requires_identical_runtime_inputs() {
    let mut t = Sc::new();
    t.set("classes", pj("[]"));
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "baseline_runtime_skip");
    assert_eq!(b(&row, "resolved_class_absent_both"), Some(true));
    assert_eq!(b(&row, "raw_class_inputs_identical"), Some(true));
}

// test_unresolved_raw_turret_still_needs_its_dynamic_consumer_proof
#[test]
fn unresolved_raw_turret_still_needs_its_dynamic_consumer_proof() {
    let mut t = Sc::new();
    t.set("classes", pj("[]"));
    arr_mut(&mut t.raw_classes, &[])[0].set("base", PyJson::Str("armedbuilding".into()));
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert!(s(&row, "baseline_error").contains("raw dynamic consumer"));
}

// test_unresolved_nonpost_does_not_consume_unrelated_regions
#[test]
fn unresolved_nonpost_does_not_consume_unrelated_regions() {
    let mut t = Sc::new();
    t.set("classes", pj("[]"));
    let mut changed = t.doc.clone();
    changed.set("regions", pj(r#"[{"name":"unrelated_audio_region"}]"#));
    t.changed = Some(changed);
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "baseline_runtime_skip");
    assert_eq!(b(&row, "layout_inputs_identical"), Some(true));
}

// test_unresolved_post_still_requires_its_referenced_region
#[test]
fn unresolved_post_still_requires_its_referenced_region() {
    let mut t = Sc::new();
    t.set("classes", pj("[]"));
    t.inst0().set(
        "props",
        pj(&format!(r#"[[{}, "capture"]]"#, fnv("CaptureRegion"))),
    );
    t.set(
        "regions",
        pj(r#"[{"name":"capture","translation":[0,0,0]}]"#),
    );
    let mut changed = t.doc.clone();
    arr_mut(&mut changed, &["regions"])[0].set("translation", pj("[10,0,0]"));
    t.changed = Some(changed);
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}

// test_negative_box_is_retained_with_its_world_location
#[test]
fn negative_box_is_retained_with_its_world_location() {
    let mut t = Sc::new();
    arr_mut(&mut t.doc, &["collision"])[0].set(
        "prims",
        pj(
            r#"[{"name":"bad_box","kind":"box","dims":[-0.1,1,1],"mask":17,
            "rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[10,2,3]}]"#,
        ),
    );
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "baseline_input_identity");
    assert_eq!(b(&row, "absolute_visible_residual_measured"), Some(false));
    let bad = &row
        .get("invalid_collision_primitives")
        .and_then(PyJson::as_arr)
        .unwrap()[0];
    assert_eq!(s(bad, "name"), "bad_box");
    assert_eq!(bad.get("world_location"), Some(&pj("[10,2,3]")));
}

// test_unresolved_foliage_class_is_not_proved_absent
#[test]
fn unresolved_foliage_class_is_not_proved_absent() {
    let mut t = Sc::new();
    t.set("classes", pj("[]"));
    t.set("leaf", pj(r#"[{"name":"CLASS"}]"#));
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}

// test_missing_art_in_both_builds_can_be_an_invisible_ps2_body
#[test]
fn missing_art_in_both_builds_can_be_an_invisible_ps2_body() {
    let t = Sc::new();
    for root in [&t.reference, &t.other] {
        fs::remove_file(t.model(root, "model")).unwrap();
    }
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "baseline_collision_only");
    assert_eq!(b(&row, "collision_identical"), Some(true));
    assert_eq!(b(&row, "render_absent_both"), Some(true));
}

fn union_accepted(rows: &[PyJson]) {
    assert_eq!(s(&rows[0], "status"), "pass");
    assert_eq!(s(&rows[0], "local_object_status"), "offender");
    assert_eq!(
        s(
            sub(&rows[0], &["scene_surface_certificates", "model"]),
            "method"
        ),
        "whole_scene_bidirectional_hausdorff"
    );
}

// test_scene_union_accepts_differently_partitioned_static_art
#[test]
fn scene_union_accepts_differently_partitioned_static_art() {
    let mut t = Sc::new();
    union_accepted(&t.partitioned_scene());
}

// test_authored_neighbor_lifetime_cannot_supply_missing_solid_art
#[test]
fn authored_neighbor_lifetime_cannot_supply_missing_solid_art() {
    let mut t = Sc::new();
    assert_eq!(s(&t.partitioned_scene()[0], "status"), "pass");
    arr_mut(&mut t.raw_classes, &[])[1]
        .set("props", pj(&format!(r#"[[{}, "100"]]"#, fnv("MaxHealth"))));
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}

// test_raw_turret_base_cannot_masquerade_as_manifest_static_prop
#[test]
fn raw_turret_base_cannot_masquerade_as_manifest_static_prop() {
    let mut t = Sc::new();
    assert_eq!(s(&t.partitioned_scene()[0], "status"), "pass");
    arr_mut(&mut t.raw_classes, &[])[1].set("base", PyJson::Str("armedbuildingdynamic".into()));
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}

// test_a_camera_faded_neighbor_cannot_supply_missing_solid_art
#[test]
fn a_camera_faded_neighbor_cannot_supply_missing_solid_art() {
    // The 6m panel never fades. The 2m prop can be hidden while the camera
    // is inside its grown box. Borrowing its drawing leaves a 2m hole in
    // the source panel in that state, while the reference panel stays solid.
    let mut t = Sc::new();
    t.cls0().set("base", PyJson::Str("prop".into()));
    t.push(
        "classes",
        pj(r#"{"name":"small_class","base":"prop","geometry":"small_geo"}"#),
    );
    t.push(
        "geometries",
        pj(r#"{"name":"small_geo","model":"small_model"}"#),
    );
    t.push("models", PyJson::Str("small_model".into()));
    let mut small_inst = t.inst();
    small_inst.set("name", PyJson::Str("small".into()));
    small_inst.set("class", PyJson::Str("small_class".into()));
    small_inst.set("translation", pj("[2,0,2]"));
    t.push("instances", small_inst);
    let full: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [6., 0., 6.], [0., 0., 6.]];
    let small: Vec<V3> = vec![[0., 0., 0.], [2., 0., 0.], [2., 0., 2.], [0., 0., 2.]];
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    for (x0, z0, x1, z1) in [
        (0., 0., 2., 6.),
        (4., 0., 6., 6.),
        (2., 0., 4., 2.),
        (2., 4., 4., 6.),
    ] {
        let base = vertices.len() as u32;
        vertices.extend([[x0, 0., z0], [x1, 0., z0], [x1, 0., z1], [x0, 0., z1]]);
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &full, &[0, 1, 2, 0, 2, 3], None);
    }
    cglb(
        &t.model(&t.reference, "model"),
        &full,
        &[0, 1, 2, 0, 2, 3],
        None,
    );
    cglb(&t.model(&t.other, "model"), &vertices, &indices, None);
    cglb(
        &t.model(&t.reference, "small_model"),
        &small,
        &[0, 1, 2],
        None,
    );
    cglb(
        &t.model(&t.other, "small_model"),
        &small,
        &[0, 1, 2, 0, 2, 3],
        None,
    );
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}

// test_small_shape_motion_cannot_claim_identical_camera_visibility
#[test]
fn small_shape_motion_cannot_claim_identical_camera_visibility() {
    let t = Sc::new();
    cglb(
        &t.model(&t.other, "model"),
        &shift(&POINTS, 0., 0.005),
        &[0, 1, 2],
        None,
    );
    let row = obj0(&t.run_check());
    // A 5mm move can put the chase eye inside only the source's grown
    // blocker box, hiding its whole model despite a tiny local distance.
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(b(&row, "camera_visibility_identical"), Some(false));
}

// test_a_far_cutout_neighbor_cannot_cover_a_missing_opaque_panel
#[test]
fn a_far_cutout_neighbor_cannot_cover_a_missing_opaque_panel() {
    let mut t = Sc::new();
    union_accepted(&t.partitioned_scene());
    t.set("textures", pj(r#"["sheet"]"#));
    t.push("models", PyJson::Str("other_lowd".into()));
    arr_mut(&mut t.doc, &["geometries"])
        .last_mut()
        .unwrap()
        .set("lods", pj(r#"[["lowd","other_lowd"]]"#));
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [6., 0., 6.], [0., 0., 6.]];
    for root in [&t.reference, &t.other] {
        cglb(
            &t.model(root, "other_lowd"),
            &points,
            &[0, 1, 2, 0, 2, 3],
            Some("MASK"),
        );
        fs::create_dir_all(root.join("map/textures")).unwrap();
        fs::write(
            root.join("map/textures/sheet.ktx2"),
            ktx([0, 255, 0, 255], 255, 64),
        )
        .unwrap();
    }
    assert_eq!(s(&objects(&t.run_check())[0], "status"), "unmeasured");
}

// test_exact_shared_draws_cancel_even_at_large_world_coordinates
#[test]
fn exact_shared_draws_cancel_even_at_large_world_coordinates() {
    let mut t = Sc::new();
    t.inst0().set("translation", pj("[262144.0,0.0,0.0]"));
    let row = obj0(&t.run_tight());
    assert_eq!(s(&row, "status"), "pass");
    let gpu = sub(
        &row,
        &["scene_surface_certificates", "model", "world_gpu_bounds"],
    );
    assert_eq!(s(gpu, "method"), "identical_position_and_pose_inputs");
}

fn f32r(v: f64) -> f64 {
    f64::from(v as f32)
}

// test_nonidentity_world_gpu_rounding_cannot_hide_a_three_centimetre_gap
#[test]
fn nonidentity_world_gpu_rounding_cannot_hide_a_three_centimetre_gap() {
    let mut t = Sc::new();
    let translation = f32r(262144.);
    let (reference_x, source_x) = (f32r(0.015624), f32r(0.015626));
    assert!(source_x - reference_x < 0.00001);
    assert_eq!(
        f32r(translation + source_x) - f32r(translation + reference_x),
        0.03125
    );
    t.inst0().set(
        "translation",
        PyJson::Arr(vec![
            PyJson::Float(translation),
            PyJson::Float(0.),
            PyJson::Float(0.),
        ]),
    );
    let reference: Vec<V3> = vec![
        [reference_x, 0., 0.],
        [reference_x, 6., 0.],
        [reference_x, 0., 6.],
    ];
    let source: Vec<V3> = reference.iter().map(|p| [source_x, p[1], p[2]]).collect();
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &reference, &[0, 1, 2], None);
    }
    cglb(
        &t.model(&t.reference, "model"),
        &reference,
        &[0, 1, 2],
        None,
    );
    cglb(&t.model(&t.other, "model"), &source, &[0, 1, 2], None);
    assert_eq!(s(&obj0(&t.run_tight()), "status"), "unmeasured");
}

// test_world_gpu_budget_includes_the_worst_matching_placement
#[test]
fn world_gpu_budget_includes_the_worst_matching_placement() {
    let mut t = Sc::new();
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]];
    cglb(&t.model(&t.reference, "model"), &points, &[0, 1, 2], None);
    cglb(
        &t.model(&t.other, "model"),
        &shift(&points, 0., 0.0001),
        &[0, 1, 2],
        None,
    );
    let mut far = t.inst();
    far.set("name", PyJson::Str("far wall".into()));
    far.set("translation", pj("[262144.0,0.0,0.0]"));
    t.set(
        "layers",
        PyJson::Arr(vec![PyJson::obj_ord([
            ("name", PyJson::Str("mode".into())),
            ("instances", PyJson::Arr(vec![far])),
        ])]),
    );
    let rows = objects(&t.run_tight());
    let statuses: Vec<String> = rows.iter().map(|r| s(r, "status")).collect();
    assert_eq!(statuses, vec!["pass", "unmeasured"]);
    let gpu = sub(
        &rows[0],
        &["scene_surface_certificates", "model", "world_gpu_bounds"],
    );
    assert_eq!(s(gpu, "method"), "eligible_scene_candidate_envelopes");
    // Local proof caches use the whole class/model placement group. Directly
    // inspect it too: scene fallback may use the smaller local candidate set.
    let mut reference = Scene::load(&t.reference, "map", false).unwrap();
    let mut source = Scene::load(&t.other, "map", false).unwrap();
    let paths = |sc: &Scene| -> Vec<PathBuf> {
        sc.render_states("geo", None)["model"]
            .iter()
            .map(|p| p.clone().unwrap())
            .collect()
    };
    let (a, c) = (paths(&reference), paths(&source));
    let bound = group_bounds(&mut reference, &mut source, (0, 0), &a, &c).unwrap();
    assert_eq!(bound.get("placement_ids"), Some(&pj("[[0,0],[1,0]]")));
    assert!(f(&bound, &["reference_error_m"]) > 0.9);
}

// test_nonidentity_moving_model_has_no_sampled_world_draw_pass
#[test]
fn nonidentity_moving_model_has_no_sampled_world_draw_pass() {
    let mut t = Sc::new();
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]];
    for root in [&t.reference, &t.other] {
        cglb(&t.model(root, "model"), &points, &[0, 1, 2], None);
    }
    cglb(
        &t.model(&t.other, "model"),
        &shift(&points, 0., 0.0001),
        &[0, 1, 2],
        None,
    );
    t.cls0().set(
        "door",
        pj(r#"{"frames":2,"parts":[],"prims":[],"triggers":[]}"#),
    );
    assert_eq!(s(&obj0(&t.run_tight()), "status"), "unmeasured");
}

// test_far_draw_uses_exact_registered_name_without_case_fallback
#[test]
fn far_draw_uses_exact_registered_name_without_case_fallback() {
    let mut t = Sc::new();
    t.push("models", PyJson::Str("far".into()));
    arr_mut(&mut t.doc, &["geometries"])[0].set("far", PyJson::Str("FAR".into()));
    t.set(
        "lighting",
        pj(r#"{"near_scene_range":[100.0,200.0,300.0]}"#),
    );
    let points: Vec<V3> = vec![[0., 10., 0.], [6., 10., 0.], [0., 10., 6.]];
    cglb(&t.model(&t.reference, "far"), &points, &[0, 1, 2], None);
    cglb(&t.model(&t.other, "FAR"), &points, &[0, 1, 2], None);
    let mut source_doc = t.doc.clone();
    *arr_mut(&mut source_doc, &["models"]).last_mut().unwrap() = PyJson::Str("FAR".into());
    t.changed = Some(source_doc);
    assert_eq!(s(&obj0(&t.run_tight()), "status"), "unmeasured");
}

// test_disabled_far_geometry_does_not_supply_or_add_drawn_faces
#[test]
fn disabled_far_geometry_does_not_supply_or_add_drawn_faces() {
    let mut t = Sc::new();
    t.push("models", PyJson::Str("far".into()));
    arr_mut(&mut t.doc, &["geometries"])[0].set("far", PyJson::Str("far".into()));
    for (root, offset) in [(t.reference.clone(), 10.), (t.other.clone(), 20.)] {
        cglb(
            &t.model(&root, "far"),
            &[[0., offset, 0.], [6., offset, 0.], [0., offset, 6.]],
            &[0, 1, 2],
            None,
        );
    }
    let row = obj0(&t.run_tight());
    assert_eq!(s(&row, "status"), "pass");
    let states: Vec<&str> =
        crate::alignment::fingerprint::obj_entries(sub(&row, &["scene_surface_certificates"]))
            .unwrap()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
    let mut states = states;
    states.sort();
    assert_eq!(states, vec!["lowd", "model"]);
}

// test_far_binding_uses_raw_class_even_when_primary_uses_a_pad_alias
#[test]
fn far_binding_uses_raw_class_even_when_primary_uses_a_pad_alias() {
    let mut t = Sc::new();
    t.set("source_game", PyJson::Str("bf2".into()));
    for root in [&t.reference, &t.other] {
        fs::create_dir_all(root.join("common_bf2")).unwrap();
        fs::write(
            root.join("common_bf2/common.ron"),
            "(models: [], textures: [])",
        )
        .unwrap();
    }
    t.cls0().set("geometry", PyJson::Str("raw_geo".into()));
    t.cls0().set("build_zone", PyJson::Str("pad".into()));
    t.cls0().set("base", PyJson::Str("prop".into()));
    t.push("classes", pj(r#"{"name":"pad","geometry":"Geo"}"#));
    t.push("geometries", pj(r#"{"name":"raw_geo","model":"model"}"#));
    t.push("models", PyJson::Str("far".into()));
    t.set(
        "lighting",
        pj(r#"{"near_scene_range":[100.0,200.0,300.0]}"#),
    );
    for root in [&t.reference, &t.other] {
        cglb(
            &t.model(root, "far"),
            &[[0., 10., 0.], [6., 10., 0.], [0., 10., 6.]],
            &[0, 1, 2],
            None,
        );
    }
    let mut source_doc = t.doc.clone();
    arr_mut(&mut source_doc, &["geometries"])
        .last_mut()
        .unwrap()
        .set("far", PyJson::Str("far".into()));
    t.changed = Some(source_doc);
    assert_eq!(s(&obj0(&t.run_tight()), "status"), "unmeasured");
}

// test_continuous_absolute_contact_can_accept_collision_fit_beyond_native_art
#[test]
fn continuous_absolute_contact_can_accept_collision_fit_beyond_native_art() {
    let mut t = Sc::new();
    t.cls0().set("base", PyJson::Str("prop".into()));
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]];
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &points, &[0, 1, 2], None);
    }
    let lifted: Vec<V3> = points.iter().map(|p| [p[0], 5., p[2]]).collect();
    cglb(&t.model(&t.reference, "model"), &lifted, &[0, 1, 2], None);
    cglb(&t.model(&t.other, "model"), &points, &[0, 1, 2], None);
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "pass");
    let cert = sub(&row, &["scene_surface_certificates", "model"]);
    assert_eq!(s(cert, "method"), "absolute_active_contact_bound");
    assert_eq!(certificate_problems(cert, 0.1), Vec::<String>::new());
    assert!(f(&row, &["render_to_reference_max_m"]) > 4.0);
}

fn contact_surface(path: &Path, value: serde_json::Value) {
    edit_glb(path, |doc| {
        doc["meshes"][0]["extras"] = serde_json::json!({ "contact_surface": value });
    });
}

// test_source_contact_policy_proves_one_sided_visibility_without_outlier_vertices
#[test]
fn source_contact_policy_proves_one_sided_visibility_without_outlier_vertices() {
    let mut t = Sc::new();
    t.cls0().set("base", PyJson::Str("prop".into()));
    t.run_check(); // Write/validate the ordinary fixture first.
    let path = t.model(&t.other, "model");
    let before = glb_geometry(&path).unwrap();
    contact_surface(&path, serde_json::json!(true));
    clear_surface_cache();
    let reference = Scene::load(&t.reference, "map", true).unwrap();
    let source = Scene::load(&t.other, "map", false).unwrap();
    let receipt = camera_visibility_certificate(&reference, &source, (0, 0)).unwrap();
    assert_eq!(s(&receipt, "method"), "source_visibility_superset");
    assert_eq!(b(sub(&receipt, &["reference"]), "can_fade"), Some(true));
    assert_eq!(b(sub(&receipt, &["source"]), "can_fade"), Some(false));
    assert_eq!(camera_problems(&receipt), Vec::<String>::new());
    assert_eq!(glb_geometry(&path).unwrap(), before);
    assert_eq!(s(&obj0(&t.run_check()), "status"), "pass");
}

// test_contact_policy_is_strict_bool_and_cannot_hide_source_only
#[test]
fn contact_policy_is_strict_bool_and_cannot_hide_source_only() {
    let t = Sc::new();
    t.write();
    let path = t.model(&t.reference, "model");
    contact_surface(&path, serde_json::json!(true));
    let reference = Scene::load(&t.reference, "map", true).unwrap();
    let source = Scene::load(&t.other, "map", false).unwrap();
    assert_eq!(
        s(
            &camera_visibility_certificate(&reference, &source, (0, 0)).unwrap(),
            "status"
        ),
        "unmeasured"
    );
    contact_surface(&path, serde_json::json!("true"));
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}

// test_identically_skipped_neighbor_cannot_fill_a_real_missing_panel
#[test]
fn identically_skipped_neighbor_cannot_fill_a_real_missing_panel() {
    let mut t = Sc::new();
    union_accepted(&t.partitioned_scene());
    for root in [&t.reference, &t.other] {
        edit_glb(&t.model(root, "other_model"), |doc| {
            doc["materials"][0]["name"] = serde_json::json!("noicon")
        });
    }
    let rows = objects(&t.run_check());
    assert_eq!(s(&rows[0], "status"), "unmeasured");
    assert_eq!(
        s(
            sub(&rows[1], &["world_draw_dependencies", "model"]),
            "status"
        ),
        "unmeasured"
    );
}

// test_opaque_texture_unregistered_while_file_remains_fails_actual_draw_check
#[test]
fn opaque_texture_unregistered_while_file_remains_fails_actual_draw_check() {
    let mut t = Sc::new();
    for root in [&t.reference, &t.other] {
        edit_glb(&t.model(root, "model"), |doc| {
            doc["materials"][0]["name"] = serde_json::json!("noicon")
        });
        fs::create_dir_all(root.join("map/textures")).unwrap();
        fs::write(root.join("map/textures/noicon.ktx2"), ktx_default()).unwrap();
    }
    t.set("textures", pj(r#"["noicon"]"#));
    with_changed(&mut t, |d| d.set("textures", pj("[]")));
    let row = obj0(&t.run_check());
    assert_eq!(s(&row, "status"), "unmeasured");
    assert_eq!(
        s(sub(&row, &["world_draw_dependencies", "model"]), "status"),
        "unmeasured"
    );
}

// test_another_mode_layer_cannot_hide_a_surface_gap
#[test]
fn another_mode_layer_cannot_hide_a_surface_gap() {
    let mut t = Sc::new();
    t.cls0().set("base", PyJson::Str("prop".into()));
    let inst = t.inst();
    t.set(
        "layers",
        PyJson::Arr(vec![PyJson::obj_ord([
            ("name", PyJson::Str("other_mode".into())),
            ("instances", PyJson::Arr(vec![inst])),
        ])]),
    );
    // The base source is missing a panel. An identical placed object in a
    // different mode's layer must not be used as base-scene evidence.
    let points: Vec<V3> = vec![[0., 0., 0.], [2., 0., 0.], [2., 0., 2.], [0., 0., 2.]];
    for root in [&t.reference, &t.other] {
        cglb(&t.collision(root), &points, &[0, 1, 2, 0, 2, 3], None);
    }
    cglb(
        &t.model(&t.reference, "model"),
        &points,
        &[0, 1, 2, 0, 2, 3],
        None,
    );
    cglb(&t.model(&t.other, "model"), &points, &[0, 1, 2], None);
    assert_eq!(s(&obj0(&t.run_check()), "status"), "unmeasured");
}
