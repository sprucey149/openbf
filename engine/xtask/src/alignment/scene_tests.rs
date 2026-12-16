//! Scene alignment tests covering collision policy, cutouts, boundaries,
//! PS2 baselines, scene union eligibility, world GPU bounds, far draws, and
//! camera visibility policy.

use crate::alignment::class_inputs::fnv;
use crate::alignment::collision_check::{compare_map, DEFAULT_MAX_CELLS};
use crate::alignment::collision_cli::certificate_problems;
use crate::alignment::fingerprint::glb_geometry;
use crate::alignment::gpu_identity::group_bounds_typed;
use crate::alignment::port_fixtures::{
    arr_mut_val, at_mut_val, ktx, ktx_default, s_val, to_ron_val, val, TempDir,
};
pub(crate) use crate::alignment::port_fixtures::{cglb, edit_glb, V3};
use crate::alignment::scene::{clear_surface_cache, Scene};
use crate::alignment::scene_surface::{camera_problems_val, camera_visibility_certificate_typed};
use crate::json::{self, value::Value, Style};
use std::fs;
use std::path::{Path, PathBuf};

fn shift(points: &[V3], dx: f64, dy: f64) -> Vec<V3> {
    points
        .iter()
        .map(|p| [p[0] + dx, p[1] + dy, p[2]])
        .collect()
}

const POINTS: [V3; 3] = [[0., 0., 0.], [2., 0., 0.], [0., 0., 2.]];
const TRI: [u32; 3] = [0, 1, 2];
const QUAD: [u32; 6] = [0, 1, 2, 0, 2, 3];

struct Sc {
    _tmp: TempDir,
    reference: PathBuf,
    other: PathBuf,
    doc: Value,
    changed: Option<Value>,
    raw_classes: Value,
}

impl Sc {
    fn new() -> Self {
        let tmp = TempDir::new("scene");
        let reference = tmp.0.join("ref");
        let other = tmp.0.join("src");
        let doc = val(
            r#"{"source_game":"bf1","classes":[{"name":"CLASS","geometry":"Geo"}],
            "geometries":[{"name":"geo","model":"MODEL"}],
            "instances":[{"name":"wall","class":"class","rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[0,0,0]}],
            "models":["model"],"textures":[],
            "collision":[{"geometry":"Geo","glb":"collision/geo.glb","prims":[]}],"paths":[],"layers":[]}"#,
        );
        for root in [&reference, &other] {
            cglb(&root.join("map/models/model.glb"), &POINTS, &TRI, None);
            cglb(&root.join("map/collision/geo.glb"), &POINTS, &TRI, None);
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
            raw_classes: val(r#"[{"name":"CLASS","base":"prop","props":[]}]"#),
        }
    }

    fn write(&self) {
        for (root, doc) in [
            (&self.reference, &self.doc),
            (&self.other, self.changed.as_ref().unwrap_or(&self.doc)),
        ] {
            fs::write(root.join("map/manifest.ron"), to_ron_val(doc)).unwrap();
            fs::write(root.join("map/classes.ron"), to_ron_val(&self.raw_classes)).unwrap();
        }
        clear_surface_cache();
    }

    fn compare(&self, other: &Path, label: &str, tolerance: f64, samples: usize) -> Value {
        self.write();
        let row = compare_map(
            &self.reference,
            other,
            "map",
            label,
            tolerance,
            samples,
            DEFAULT_MAX_CELLS,
            None,
        )
        .unwrap();
        Value::parse(&json::to_string(&row, Style::compact()).unwrap()).unwrap()
    }

    fn run_check(&self) -> Value {
        self.compare(&self.other, "source", 0.1, 32)
    }

    fn run_tight(&self) -> Value {
        self.compare(&self.other, "source", 0.01, 32)
    }

    fn cls0(&mut self) -> &mut Value {
        &mut arr_mut_val(&mut self.doc, &["classes"])[0]
    }

    fn inst0(&mut self) -> &mut Value {
        &mut arr_mut_val(&mut self.doc, &["instances"])[0]
    }

    fn inst(&self) -> Value {
        self.doc.get("instances").and_then(Value::as_arr).unwrap()[0].clone()
    }

    fn set(&mut self, key: &str, value: Value) {
        self.doc.set(key, value);
    }

    fn push(&mut self, key: &str, value: Value) {
        arr_mut_val(&mut self.doc, &[key]).push(value);
    }

    fn model(&self, root: &Path, name: &str) -> PathBuf {
        root.join("map/models").join(format!("{name}.glb"))
    }

    fn collision(&self, root: &Path) -> PathBuf {
        root.join("map/collision/geo.glb")
    }

    fn set_both_coll(&self, verts: &[V3], idx: &[u32]) {
        for root in [&self.reference, &self.other] {
            cglb(&self.collision(root), verts, idx, None);
        }
    }

    fn set_both_models(&self, name: &str, verts: &[V3], idx: &[u32], alpha: Option<&str>) {
        for root in [&self.reference, &self.other] {
            cglb(&self.model(root, name), verts, idx, alpha);
        }
    }

    fn enable_bf2_common(&mut self) {
        self.set("source_game", Value::Str("bf2".into()));
        for root in [&self.reference, &self.other] {
            fs::create_dir_all(root.join("common_bf2")).unwrap();
            fs::write(
                root.join("common_bf2/common.ron"),
                "(models: [], textures: [])",
            )
            .unwrap();
        }
    }

    fn cutout(&mut self, root: &Path) {
        cglb(&self.model(root, "model"), &POINTS, &TRI, Some("MASK"));
        fs::create_dir_all(root.join("map/textures")).unwrap();
        self.set("textures", val(r#"["sheet"]"#));
        fs::write(
            root.join("map/textures/sheet.ktx2"),
            ktx([0, 255, 0, 255], 255, 64),
        )
        .unwrap();
    }

    fn partitioned_scene(&mut self) -> Vec<Value> {
        let points: [V3; 4] = [[0., 0., 0.], [6., 0., 0.], [6., 0., 6.], [0., 0., 6.]];
        self.cls0().set("base", Value::Str("prop".into()));
        self.push(
            "classes",
            val(r#"{"name":"other_class","base":"prop","geometry":"other_geo"}"#),
        );
        arr_mut_val(&mut self.raw_classes, &[])
            .push(val(r#"{"name":"other_class","base":"prop","props":[]}"#));
        self.push(
            "geometries",
            val(r#"{"name":"other_geo","model":"other_model"}"#),
        );
        self.push("models", Value::Str("other_model".into()));
        let mut other = self.inst();
        other.set("name", Value::Str("other".into()));
        other.set("class", Value::Str("other_class".into()));
        self.push("instances", other);
        self.set_both_coll(&points, &QUAD);
        cglb(&self.model(&self.reference, "model"), &points, &QUAD, None);
        cglb(&self.model(&self.other, "model"), &points, &TRI, None);
        cglb(
            &self.model(&self.reference, "other_model"),
            &points,
            &TRI,
            None,
        );
        cglb(
            &self.model(&self.other, "other_model"),
            &points,
            &QUAD,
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
            val(&format!(
                r#"[{{"name":"boundary","nodes":[{}]}}]"#,
                nodes.join(",")
            )),
        );
    }
}

fn objects(report: &Value) -> Vec<Value> {
    report
        .get("objects")
        .and_then(Value::as_arr)
        .unwrap()
        .to_vec()
}

fn obj0(report: &Value) -> Value {
    objects(report).remove(0)
}

fn f(v: &Value, keys: &[&str]) -> f64 {
    sub(v, keys).as_f64().unwrap()
}

fn b(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

fn sub<'a>(v: &'a Value, keys: &[&str]) -> &'a Value {
    let mut cur = v;
    for k in keys {
        cur = cur.get(k).unwrap_or_else(|| panic!("missing {k}"));
    }
    cur
}

fn with_changed(t: &mut Sc, edit: impl FnOnce(&mut Value)) {
    let mut changed = t.doc.clone();
    edit(&mut changed);
    t.changed = Some(changed);
    t.raw_classes = val("[]");
}

fn cls0_of(doc: &mut Value) -> &mut Value {
    &mut arr_mut_val(doc, &["classes"])[0]
}

fn union_accepted(rows: &[Value]) {
    assert_eq!(s_val(&rows[0], "status"), "pass");
    assert_eq!(s_val(&rows[0], "local_object_status"), "offender");
    assert_eq!(
        s_val(
            sub(&rows[0], &["scene_surface_certificates", "model"]),
            "method"
        ),
        "whole_scene_bidirectional_hausdorff"
    );
}

fn f32r(v: f64) -> f64 {
    f64::from(v as f32)
}

fn contact_surface(path: &Path, value: serde_json::Value) {
    edit_glb(path, |doc| {
        doc["meshes"][0]["extras"] = serde_json::json!({ "contact_surface": value });
    });
}

#[test]
fn art_and_collision_alignment_basics() {
    // Unchanged art passes even when collision is simplified.
    let t = Sc::new();
    t.set_both_models("model", &shift(&POINTS, 0., 1.), &TRI, None);
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "pass");
    assert_eq!(f(&row, &["collision_to_reference_max_m"]), 1.0);
    assert_eq!(f(&row, &["surface_residual_increase_max_m"]), 0.0);

    // Shifted art fails while leaving collision untouched.
    let t = Sc::new();
    let before = fs::read(t.collision(&t.other)).unwrap();
    cglb(
        &t.model(&t.other, "model"),
        &shift(&POINTS, 0., 2.),
        &TRI,
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "offender");
    assert_eq!(f(&row, &["surface_residual_increase_max_m"]), 2.0);
    assert_eq!(fs::read(t.collision(&t.other)).unwrap(), before);

    // Different collision cannot pass as art alignment.
    let t = Sc::new();
    cglb(&t.collision(&t.other), &shift(&POINTS, 0., 1.), &TRI, None);
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(b(&row, "collision_identical"), Some(false));
    assert!(s_val(&row, "error").contains("collision differs"));
}

#[test]
fn collision_layer_policy_and_case_sensitivity() {
    let mut t = Sc::new();
    with_changed(&mut t, |d| {
        cls0_of(d).set("collision", val(r#"[["soldier","none"]]"#))
    });
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(b(&row, "class_collision_identical"), Some(false));
    assert!(s_val(&row, "error").contains("collision-layer"));

    let mut t = Sc::new();
    t.cls0().set("collision", val(r#"[["soldier","none"]]"#));
    with_changed(&mut t, |d| {
        cls0_of(d).set("collision", val(r#"[["Soldier","none"]]"#))
    });
    let row = obj0(&t.run_check());
    assert_eq!(b(&row, "class_collision_identical"), Some(false));
    assert_eq!(s_val(&row, "status"), "unmeasured");
}

#[test]
fn door_parts_tracks_and_collision_labels() {
    let mut t = Sc::new();
    t.cls0().set(
        "door",
        val(r#"{"frames":2,"triggers":[],"prims":[],"parts":[]}"#),
    );
    with_changed(&mut t, |d| {
        *at_mut_val(cls0_of(d), &["door", "parts"]) =
            val(r#"[{"submesh":4,"bone":"donor_piece","motion":[]}]"#)
    });
    assert_eq!(
        b(&obj0(&t.run_check()), "class_collision_identical"),
        Some(true)
    );

    let mut t = Sc::new();
    t.cls0().set(
        "door",
        val(r#"{"frames":2,"triggers":[],"prims":[{"name":"body","motion":[]}],"parts":[]}"#),
    );
    with_changed(&mut t, |d| {
        arr_mut_val(cls0_of(d), &["door", "prims"])[0].set("motion", val("[[[0,0,0,1],[0,1,0]]]"))
    });
    let row = obj0(&t.run_check());
    assert_eq!(b(&row, "class_collision_identical"), Some(false));
    assert_eq!(s_val(&row, "status"), "unmeasured");

    let mut t = Sc::new();
    with_changed(&mut t, |d| {
        arr_mut_val(d, &["collision"])[0].set("node", Value::Str("source_scene_label".into()))
    });
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "pass");
}

#[test]
fn dynamic_armed_building_keeps_its_intact_geometry() {
    let mut t = Sc::new();
    t.enable_bf2_common();
    t.cls0()
        .set("base", Value::Str("armedbuildingdynamic".into()));
    t.cls0().set("build_zone", Value::Str("pad".into()));
    t.push("classes", val(r#"{"name":"pad","geometry":null}"#));
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "pass");
}

#[test]
fn added_inner_wall_and_missing_render() {
    // Added inner wall is seen when placed bounds are unchanged.
    let t = Sc::new();
    let mut reference: Vec<V3> = POINTS.to_vec();
    reference.extend([[0., 0., 0.], [0., 2., 0.], [0., 0., 0.]]);
    cglb(
        &t.model(&t.reference, "model"),
        &reference,
        &[0, 1, 2, 3, 4, 5],
        None,
    );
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
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "offender");

    // Missing render is unmeasured.
    let t = Sc::new();
    fs::remove_file(t.model(&t.other, "model")).unwrap();
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert!(s_val(&row, "error").contains("missing render model"));
}

#[test]
fn cutout_control_enhanced_and_removed_opaque() {
    let mut t = Sc::new();
    for root in [t.reference.clone(), t.other.clone()] {
        t.cutout(&root);
    }
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "pass");

    let mut t = Sc::new();
    let r = t.reference.clone();
    t.cutout(&r);
    fs::write(
        r.join("map/textures/sheet.tier2.ktx2"),
        ktx([255, 0, 255, 0], 255, 64),
    )
    .unwrap();
    let row = obj0(&t.compare(&r, "mixed", 0.1, 32));
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(
        s_val(sub(&row, &["opacity_certificates", "model"]), "status"),
        "unmeasured"
    );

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
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(
        s_val(sub(&row, &["opacity_certificates", "model"]), "status"),
        "unmeasured"
    );
}

#[test]
fn repeated_layer_names_and_boundary_envelope_rules() {
    // Repeated layer names keep every placement.
    let mut t = Sc::new();
    let inst = t.inst();
    let layer = |inst: &Value| {
        Value::obj([
            ("name", Value::Str("common".into())),
            ("instances", Value::Arr(vec![inst.clone()])),
        ])
    };
    t.set("layers", Value::Arr(vec![layer(&inst), layer(&inst)]));
    let report = t.run_check();
    assert_eq!(report.get("placements").and_then(Value::as_i64), Some(3));
    let ordinals: Vec<i64> = objects(&report)
        .iter()
        .map(|r| r.get("layer_ordinal").and_then(Value::as_i64).unwrap())
        .collect();
    assert_eq!(ordinals, vec![0, 1, 2]);
    assert_eq!(report.get("counts"), Some(&val(r#"{"pass":3}"#)));

    // Extra outside art cannot be excluded as invisible.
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
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "offender");
    assert!(f(&row, &["render_bounds_max_delta_m"]) > 90.0);
    assert_eq!(f(&row, &["playable_render_bounds_max_delta_m"]), 0.0);

    // Submillimetre boundary vertex does not create a false tall envelope.
    let mut t = Sc::new();
    t.boundary(&[[0., -1.], [2., -1.], [2., 2.], [0., 2.]]);
    let reference: Vec<V3> = vec![[0., 5., 0.], [1., 0., 0.], [1., 0., 1.], [6., 0., 0.]];
    let indices = [0, 1, 2, 1, 3, 2];
    t.set_both_coll(&reference, &indices);
    cglb(&t.model(&t.reference, "model"), &reference, &indices, None);
    let mut source = reference.clone();
    source[0] = [-0.0001, 5., 0.];
    cglb(&t.model(&t.other, "model"), &source, &indices, None);
    let row = obj0(&t.run_check());
    assert!(f(&row, &["playable_render_bounds_max_delta_m"]) > 4.0);
    assert!(f(&row, &["render_bounds_max_delta_m"]) < 0.001);
    assert_eq!(b(&row, "render_bounds_regressed"), Some(false));
    assert_eq!(s_val(&row, "status"), "pass");
    assert_eq!(
        b(sub(&row, &["surface_certificate"]), "complete"),
        Some(true)
    );

    // Shifted coplanar detail can pass with continuous contact proof.
    let mut t = Sc::new();
    t.boundary(&[[0., 0.], [3., 0.], [3., 3.], [0., 3.]]);
    let fixed: Vec<V3> = vec![[-10., 0., -10.], [10., 0., -10.], [0., 0., 10.]];
    let inside: Vec<V3> = vec![[0.2, 0., 0.2], [1., 0., 0.2], [0.2, 0., 1.]];
    t.set_both_coll(&fixed, &TRI);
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
    assert_eq!(s_val(&row, "status"), "pass");
    assert_eq!(
        b(sub(&row, &["surface_certificate"]), "complete"),
        Some(true)
    );
}

#[test]
fn playable_boundary_and_outside_visibility_rules() {
    let mut t = Sc::new();
    t.boundary(&[[-1., -1.], [3., -1.], [3., 3.], [-1., 3.]]);
    let outside = shift(&POINTS, 50., 0.);
    t.set_both_coll(&outside, &TRI);
    cglb(&t.model(&t.reference, "model"), &outside, &TRI, None);
    let row = obj0(&t.run_check());
    assert_eq!(f(&row, &["playable_samples"]), 0.0);
    assert!(f(&row, &["render_to_collision_residual_increase_max_m"]) > 40.0);
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "offender");

    let mut t = Sc::new();
    t.boundary(&[[-1., -1.], [3., -1.], [3., 3.], [-1., 3.]]);
    t.set_both_coll(&outside, &TRI);
    cglb(&t.model(&t.other, "model"), &outside, &TRI, None);
    let row = obj0(&t.run_check());
    assert_eq!(b(&row, "reference_art_in_play"), Some(true));
    assert_eq!(b(&row, "source_art_in_play"), Some(false));
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "unmeasured");

    let mut t = Sc::new();
    t.boundary(&[[50., 50.], [60., 50.], [50., 60.]]);
    cglb(
        &t.model(&t.other, "model"),
        &shift(&POINTS, 0., 2.),
        &TRI,
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "offender");
    assert_eq!(f(&row, &["playable_samples"]), 0.0);
}

#[test]
fn tiny_face_omitted_by_diagnostics_still_fails_continuous_gate() {
    let t = Sc::new();
    let mut points = Vec::new();
    for x in 0..400 {
        for (dx, dz) in [(0., 0.), (1., 0.), (0., 1.)] {
            points.push([f64::from(x) * 4. + dx, 0., dz]);
        }
    }
    let indices: Vec<u32> = (0..points.len() as u32).collect();
    t.set_both_coll(&points, &indices);
    cglb(&t.model(&t.reference, "model"), &points, &indices, None);
    let mut cut = indices[..603].to_vec();
    cut.extend(&indices[606..]);
    cglb(&t.model(&t.other, "model"), &points, &cut, None);
    let row = obj0(&t.compare(&t.other, "source", 0.1, 4));
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(s_val(&row, "local_object_status"), "unmeasured");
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

#[test]
fn explicit_ps2_baselines() {
    let mut t = Sc::new();
    t.set("collision", val("[]"));
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "baseline_visual_only");
    assert_eq!(
        b(sub(&row, &["surface_certificate"]), "complete"),
        Some(true)
    );

    let mut t = Sc::new();
    t.cls0().set("geometry", Value::Null);
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "baseline_no_render_geometry");
    assert!(s_val(&row, "baseline").contains("PS2"));

    let t = Sc::new();
    for root in [&t.reference, &t.other] {
        fs::remove_file(t.model(root, "model")).unwrap();
    }
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "baseline_collision_only");
    assert_eq!(b(&row, "collision_identical"), Some(true));
    assert_eq!(b(&row, "render_absent_both"), Some(true));
}

#[test]
fn unresolved_class_runtime_input_rules() {
    let mut t = Sc::new();
    t.set("classes", val("[]"));
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "baseline_runtime_skip");
    assert_eq!(b(&row, "resolved_class_absent_both"), Some(true));
    assert_eq!(b(&row, "raw_class_inputs_identical"), Some(true));

    let mut t = Sc::new();
    t.set("classes", val("[]"));
    arr_mut_val(&mut t.raw_classes, &[])[0].set("base", Value::Str("armedbuilding".into()));
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert!(s_val(&row, "baseline_error").contains("raw dynamic consumer"));

    let mut t = Sc::new();
    t.set("classes", val("[]"));
    let mut changed = t.doc.clone();
    changed.set("regions", val(r#"[{"name":"unrelated_audio_region"}]"#));
    t.changed = Some(changed);
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "baseline_runtime_skip");
    assert_eq!(b(&row, "layout_inputs_identical"), Some(true));

    let mut t = Sc::new();
    t.set("classes", val("[]"));
    t.inst0().set(
        "props",
        val(&format!(r#"[[{}, "capture"]]"#, fnv("CaptureRegion"))),
    );
    t.set(
        "regions",
        val(r#"[{"name":"capture","translation":[0,0,0]}]"#),
    );
    let mut changed = t.doc.clone();
    arr_mut_val(&mut changed, &["regions"])[0].set("translation", val("[10,0,0]"));
    t.changed = Some(changed);
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");

    let mut t = Sc::new();
    t.set("classes", val("[]"));
    t.set("leaf", val(r#"[{"name":"CLASS"}]"#));
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");
}

#[test]
fn negative_box_is_retained_with_its_world_location() {
    let mut t = Sc::new();
    arr_mut_val(&mut t.doc, &["collision"])[0].set(
        "prims",
        val(
            r#"[{"name":"bad_box","kind":"box","dims":[-0.1,1,1],"mask":17,
            "rotation":[[1,0,0],[0,1,0],[0,0,1]],"translation":[10,2,3]}]"#,
        ),
    );
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "baseline_input_identity");
    assert_eq!(b(&row, "absolute_visible_residual_measured"), Some(false));
    let bad = &row
        .get("invalid_collision_primitives")
        .and_then(Value::as_arr)
        .unwrap()[0];
    assert_eq!(s_val(bad, "name"), "bad_box");
    assert_eq!(bad.get("world_location"), Some(&val("[10,2,3]")));
}

#[test]
fn scene_union_neighbor_eligibility_rules() {
    let mut t = Sc::new();
    union_accepted(&t.partitioned_scene());

    let mut t = Sc::new();
    assert_eq!(s_val(&t.partitioned_scene()[0], "status"), "pass");
    arr_mut_val(&mut t.raw_classes, &[])[1]
        .set("props", val(&format!(r#"[[{}, "100"]]"#, fnv("MaxHealth"))));
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");

    let mut t = Sc::new();
    assert_eq!(s_val(&t.partitioned_scene()[0], "status"), "pass");
    arr_mut_val(&mut t.raw_classes, &[])[1].set("base", Value::Str("armedbuildingdynamic".into()));
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");

    let mut t = Sc::new();
    union_accepted(&t.partitioned_scene());
    t.set("textures", val(r#"["sheet"]"#));
    t.push("models", Value::Str("other_lowd".into()));
    arr_mut_val(&mut t.doc, &["geometries"])
        .last_mut()
        .unwrap()
        .set("lods", val(r#"[["lowd","other_lowd"]]"#));
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [6., 0., 6.], [0., 0., 6.]];
    t.set_both_models("other_lowd", &points, &QUAD, Some("MASK"));
    for root in [&t.reference, &t.other] {
        fs::create_dir_all(root.join("map/textures")).unwrap();
        fs::write(
            root.join("map/textures/sheet.ktx2"),
            ktx([0, 255, 0, 255], 255, 64),
        )
        .unwrap();
    }
    assert_eq!(s_val(&objects(&t.run_check())[0], "status"), "unmeasured");

    let mut t = Sc::new();
    union_accepted(&t.partitioned_scene());
    for root in [&t.reference, &t.other] {
        edit_glb(&t.model(root, "other_model"), |doc| {
            doc["materials"][0]["name"] = serde_json::json!("noicon")
        });
    }
    let rows = objects(&t.run_check());
    assert_eq!(s_val(&rows[0], "status"), "unmeasured");
    assert_eq!(
        s_val(
            sub(&rows[1], &["world_draw_dependencies", "model"]),
            "status"
        ),
        "unmeasured"
    );
}

#[test]
fn camera_fading_and_another_mode_layer_isolation() {
    // A camera-faded neighbor cannot supply missing solid art.
    let mut t = Sc::new();
    t.cls0().set("base", Value::Str("prop".into()));
    t.push(
        "classes",
        val(r#"{"name":"small_class","base":"prop","geometry":"small_geo"}"#),
    );
    t.push(
        "geometries",
        val(r#"{"name":"small_geo","model":"small_model"}"#),
    );
    t.push("models", Value::Str("small_model".into()));
    let mut small_inst = t.inst();
    small_inst.set("name", Value::Str("small".into()));
    small_inst.set("class", Value::Str("small_class".into()));
    small_inst.set("translation", val("[2,0,2]"));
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
        indices.extend(QUAD.map(|i| base + i));
    }
    t.set_both_coll(&full, &QUAD);
    cglb(&t.model(&t.reference, "model"), &full, &QUAD, None);
    cglb(&t.model(&t.other, "model"), &vertices, &indices, None);
    cglb(&t.model(&t.reference, "small_model"), &small, &TRI, None);
    cglb(&t.model(&t.other, "small_model"), &small, &QUAD, None);
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");

    // Small shape motion cannot claim identical camera visibility.
    let t = Sc::new();
    cglb(
        &t.model(&t.other, "model"),
        &shift(&POINTS, 0., 0.005),
        &TRI,
        None,
    );
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(b(&row, "camera_visibility_identical"), Some(false));

    // Another mode layer cannot hide a surface gap.
    let mut t = Sc::new();
    t.cls0().set("base", Value::Str("prop".into()));
    let inst = t.inst();
    t.set(
        "layers",
        Value::Arr(vec![Value::obj([
            ("name", Value::Str("other_mode".into())),
            ("instances", Value::Arr(vec![inst])),
        ])]),
    );
    let points: Vec<V3> = vec![[0., 0., 0.], [2., 0., 0.], [2., 0., 2.], [0., 0., 2.]];
    t.set_both_coll(&points, &QUAD);
    cglb(&t.model(&t.reference, "model"), &points, &QUAD, None);
    cglb(&t.model(&t.other, "model"), &points, &TRI, None);
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");
}

#[test]
fn world_gpu_bounds_and_rounding_rules() {
    // Exact shared draws cancel even at large world coordinates.
    let mut t = Sc::new();
    t.inst0().set("translation", val("[262144.0,0.0,0.0]"));
    let row = obj0(&t.run_tight());
    assert_eq!(s_val(&row, "status"), "pass");
    assert_eq!(
        s_val(
            sub(
                &row,
                &["scene_surface_certificates", "model", "world_gpu_bounds"]
            ),
            "method"
        ),
        "identical_position_and_pose_inputs"
    );

    // Nonidentity world GPU rounding cannot hide a three-centimetre gap.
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
        Value::Arr(vec![
            Value::Float(translation),
            Value::Float(0.),
            Value::Float(0.),
        ]),
    );
    let reference: Vec<V3> = vec![
        [reference_x, 0., 0.],
        [reference_x, 6., 0.],
        [reference_x, 0., 6.],
    ];
    let source: Vec<V3> = reference.iter().map(|p| [source_x, p[1], p[2]]).collect();
    t.set_both_coll(&reference, &TRI);
    cglb(&t.model(&t.reference, "model"), &reference, &TRI, None);
    cglb(&t.model(&t.other, "model"), &source, &TRI, None);
    assert_eq!(s_val(&obj0(&t.run_tight()), "status"), "unmeasured");

    // World GPU budget includes the worst matching placement.
    let mut t = Sc::new();
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]];
    cglb(&t.model(&t.reference, "model"), &points, &TRI, None);
    cglb(
        &t.model(&t.other, "model"),
        &shift(&points, 0., 0.0001),
        &TRI,
        None,
    );
    let mut far = t.inst();
    far.set("name", Value::Str("far wall".into()));
    far.set("translation", val("[262144.0,0.0,0.0]"));
    t.set(
        "layers",
        Value::Arr(vec![Value::obj([
            ("name", Value::Str("mode".into())),
            ("instances", Value::Arr(vec![far])),
        ])]),
    );
    let rows = objects(&t.run_tight());
    let statuses: Vec<String> = rows.iter().map(|r| s_val(r, "status")).collect();
    assert_eq!(statuses, vec!["pass", "unmeasured"]);
    assert_eq!(
        s_val(
            sub(
                &rows[0],
                &["scene_surface_certificates", "model", "world_gpu_bounds"]
            ),
            "method"
        ),
        "eligible_scene_candidate_envelopes"
    );
    let mut reference = Scene::load(&t.reference, "map", false).unwrap();
    let mut source = Scene::load(&t.other, "map", false).unwrap();
    let paths = |sc: &Scene| -> Vec<PathBuf> {
        sc.render_states("geo", None)["model"]
            .iter()
            .map(|p| p.clone().unwrap())
            .collect()
    };
    let (a, c) = (paths(&reference), paths(&source));
    let bound = group_bounds_typed(&mut reference, &mut source, (0, 0), &a, &c).unwrap();
    assert_eq!(bound.placement_ids, vec![[0, 0], [1, 0]]);
    assert!(bound.reference_error_m.unwrap() > 0.9);

    // Nonidentity moving model has no sampled world draw pass.
    let mut t = Sc::new();
    t.set_both_models("model", &points, &TRI, None);
    cglb(
        &t.model(&t.other, "model"),
        &shift(&points, 0., 0.0001),
        &TRI,
        None,
    );
    t.cls0().set(
        "door",
        val(r#"{"frames":2,"parts":[],"prims":[],"triggers":[]}"#),
    );
    assert_eq!(s_val(&obj0(&t.run_tight()), "status"), "unmeasured");
}

#[test]
fn far_draw_binding_rules() {
    // Far draw uses exact registered name without case fallback.
    let mut t = Sc::new();
    t.push("models", Value::Str("far".into()));
    arr_mut_val(&mut t.doc, &["geometries"])[0].set("far", Value::Str("FAR".into()));
    t.set(
        "lighting",
        val(r#"{"near_scene_range":[100.0,200.0,300.0]}"#),
    );
    let points: Vec<V3> = vec![[0., 10., 0.], [6., 10., 0.], [0., 10., 6.]];
    cglb(&t.model(&t.reference, "far"), &points, &TRI, None);
    cglb(&t.model(&t.other, "FAR"), &points, &TRI, None);
    let mut source_doc = t.doc.clone();
    *arr_mut_val(&mut source_doc, &["models"])
        .last_mut()
        .unwrap() = Value::Str("FAR".into());
    t.changed = Some(source_doc);
    assert_eq!(s_val(&obj0(&t.run_tight()), "status"), "unmeasured");

    // Disabled far geometry does not supply or add drawn faces.
    let mut t = Sc::new();
    t.push("models", Value::Str("far".into()));
    arr_mut_val(&mut t.doc, &["geometries"])[0].set("far", Value::Str("far".into()));
    for (root, offset) in [(t.reference.clone(), 10.), (t.other.clone(), 20.)] {
        cglb(
            &t.model(&root, "far"),
            &[[0., offset, 0.], [6., offset, 0.], [0., offset, 6.]],
            &TRI,
            None,
        );
    }
    let row = obj0(&t.run_tight());
    assert_eq!(s_val(&row, "status"), "pass");
    let mut states: Vec<&str> = sub(&row, &["scene_surface_certificates"])
        .as_obj()
        .unwrap()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    states.sort();
    assert_eq!(states, vec!["lowd", "model"]);

    // Far binding uses raw class even when primary uses a pad alias.
    let mut t = Sc::new();
    t.enable_bf2_common();
    t.cls0().set("geometry", Value::Str("raw_geo".into()));
    t.cls0().set("build_zone", Value::Str("pad".into()));
    t.cls0().set("base", Value::Str("prop".into()));
    t.push("classes", val(r#"{"name":"pad","geometry":"Geo"}"#));
    t.push("geometries", val(r#"{"name":"raw_geo","model":"model"}"#));
    t.push("models", Value::Str("far".into()));
    t.set(
        "lighting",
        val(r#"{"near_scene_range":[100.0,200.0,300.0]}"#),
    );
    t.set_both_models("far", &points, &TRI, None);
    let mut source_doc = t.doc.clone();
    arr_mut_val(&mut source_doc, &["geometries"])
        .last_mut()
        .unwrap()
        .set("far", Value::Str("far".into()));
    t.changed = Some(source_doc);
    assert_eq!(s_val(&obj0(&t.run_tight()), "status"), "unmeasured");
}

#[test]
fn continuous_absolute_contact_and_camera_policy() {
    // Continuous absolute contact can accept collision fit beyond native art.
    let mut t = Sc::new();
    t.cls0().set("base", Value::Str("prop".into()));
    let points: Vec<V3> = vec![[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]];
    t.set_both_coll(&points, &TRI);
    let lifted: Vec<V3> = points.iter().map(|p| [p[0], 5., p[2]]).collect();
    cglb(&t.model(&t.reference, "model"), &lifted, &TRI, None);
    cglb(&t.model(&t.other, "model"), &points, &TRI, None);
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "pass");
    let cert = sub(&row, &["scene_surface_certificates", "model"]);
    assert_eq!(s_val(cert, "method"), "absolute_active_contact_bound");
    assert_eq!(certificate_problems(cert, 0.1), Vec::<String>::new());
    assert!(f(&row, &["render_to_reference_max_m"]) > 4.0);

    // Source contact policy proves one-sided visibility without outlier vertices.
    let mut t = Sc::new();
    t.cls0().set("base", Value::Str("prop".into()));
    t.run_check();
    let path = t.model(&t.other, "model");
    let before = glb_geometry(&path).unwrap();
    contact_surface(&path, serde_json::json!(true));
    clear_surface_cache();
    let reference = Scene::load(&t.reference, "map", true).unwrap();
    let source = Scene::load(&t.other, "map", false).unwrap();
    let receipt = camera_visibility_certificate_typed(&reference, &source, (0, 0)).unwrap();
    assert_eq!(receipt.method, "source_visibility_superset");
    assert!(receipt.reference.can_fade);
    assert!(!receipt.source.can_fade);
    let receipt_val = Value::parse(&json::to_string(&receipt, Style::compact()).unwrap()).unwrap();
    assert_eq!(camera_problems_val(&receipt_val), Vec::<String>::new());
    assert_eq!(glb_geometry(&path).unwrap(), before);
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "pass");

    // Contact policy is strict bool and cannot hide source-only.
    let t = Sc::new();
    t.write();
    let path = t.model(&t.reference, "model");
    contact_surface(&path, serde_json::json!(true));
    let reference = Scene::load(&t.reference, "map", true).unwrap();
    let source = Scene::load(&t.other, "map", false).unwrap();
    assert_eq!(
        camera_visibility_certificate_typed(&reference, &source, (0, 0))
            .unwrap()
            .status,
        "unmeasured"
    );
    contact_surface(&path, serde_json::json!("true"));
    assert_eq!(s_val(&obj0(&t.run_check()), "status"), "unmeasured");

    // Opaque texture unregistered while file remains fails actual draw check.
    let mut t = Sc::new();
    for root in [&t.reference, &t.other] {
        edit_glb(&t.model(root, "model"), |doc| {
            doc["materials"][0]["name"] = serde_json::json!("noicon")
        });
        fs::create_dir_all(root.join("map/textures")).unwrap();
        fs::write(root.join("map/textures/noicon.ktx2"), ktx_default()).unwrap();
    }
    t.set("textures", val(r#"["noicon"]"#));
    with_changed(&mut t, |d| d.set("textures", val("[]")));
    let row = obj0(&t.run_check());
    assert_eq!(s_val(&row, "status"), "unmeasured");
    assert_eq!(
        s_val(sub(&row, &["world_draw_dependencies", "model"]), "status"),
        "unmeasured"
    );
}
