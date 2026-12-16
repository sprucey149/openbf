//! Tests for native anomaly input-identity receipts.

use crate::alignment::gpu_identity::{identity_problems_val, native_anomaly_identity_typed};
use crate::alignment::port_fixtures::{
    arr_mut_val, at_mut_val, ktx, ktx_default, to_ron_val, val, TempDir,
};
use crate::alignment::scene::{clear_surface_cache, Scene};
use crate::alignment::scene_tests::{cglb, edit_glb};
use crate::json::{self, value::Value, Style};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const BOX: &str = "invalid collision primitive dimensions: box";
const TRI: [[f64; 3]; 3] = [[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]];

pub(crate) struct Fx {
    root: PathBuf,
    doc: Value,
    raw: Value,
}

impl Fx {
    pub fn new(root: &Path) -> Self {
        cglb(&root.join("map/models/model.glb"), &TRI, &[0, 1, 2], None);
        fs::create_dir_all(root.join("common_bf1")).unwrap();
        fs::write(
            root.join("common_bf1/common.ron"),
            "(models: [], textures: [])",
        )
        .unwrap();
        let doc = val(
            r#"{"source_game":"bf1","classes":[{"name":"class","base":"prop","geometry":"g"}],
            "geometries":[{"name":"g","model":"model"}],"models":["model"],"textures":[],
            "collision":[{"geometry":"g","prims":[{"name":"b","kind":"box","dims":[-1,2,3]}]}],
            "instances":[{"name":"a","class":"class","rotation":[[1,0,0],[0,1,0],[0,0,1]],
                "translation":[0.0,0.0,0.0]}],"paths":[],"layers":[]}"#,
        );
        let raw = val(r#"[{"name":"class","base":"prop","props":[]}]"#);
        Self {
            root: root.to_path_buf(),
            doc,
            raw,
        }
    }

    fn model(&self) -> PathBuf {
        self.root.join("map/models/model.glb")
    }

    fn textures(&self) -> PathBuf {
        let dir = self.root.join("map/textures");
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn load(&self, reference: bool) -> Scene {
        fs::write(self.root.join("map/manifest.ron"), to_ron_val(&self.doc)).unwrap();
        fs::write(self.root.join("map/classes.ron"), to_ron_val(&self.raw)).unwrap();
        clear_surface_cache();
        Scene::load(&self.root, "map", reference).unwrap()
    }
}

fn pair(tmp: &TempDir) -> (Fx, Fx) {
    (Fx::new(&tmp.0.join("a")), Fx::new(&tmp.0.join("b")))
}

fn receipt_val(r: &crate::alignment::gpu_identity::NativeAnomalyReceipt) -> Value {
    Value::parse(&json::to_string(r, Style::compact()).unwrap()).unwrap()
}

pub(crate) fn identity_val(a: &Fx, b: &Fx, error: &str) -> Option<Value> {
    native_anomaly_identity_typed(&mut a.load(true), &mut b.load(false), (0, 0), error)
        .map(|r| receipt_val(&r))
}

fn same_root(fx: &Fx, error: &str) -> Option<Value> {
    let mut reference = fx.load(true);
    let mut source = Scene::load(&fx.root, "map", false).unwrap();
    native_anomaly_identity_typed(&mut reference, &mut source, (0, 0), error)
        .map(|r| receipt_val(&r))
}

#[test]
fn signed_native_body_retained_by_exact_input_identity() {
    let tmp = TempDir::new("identity");
    let row = same_root(&Fx::new(&tmp.0), BOX).unwrap();
    assert_eq!(
        row.get("status").and_then(Value::as_str),
        Some("baseline_input_identity")
    );
    assert_eq!(identity_problems_val(&row), Vec::<String>::new());
    assert_eq!(
        row.get("absolute_visible_residual_measured"),
        Some(&Value::Bool(false))
    );
}

#[test]
fn identical_detached_inputs_prove_native_baseline_across_roots() {
    let tmp = TempDir::new("identity");
    let (a, b) = pair(&tmp);
    let row = identity_val(&a, &b, BOX).unwrap();
    assert_eq!(
        row.get("reference_identical_input_root"),
        Some(&Value::Bool(false))
    );
    assert_eq!(identity_problems_val(&row), Vec::<String>::new());
}

#[test]
fn changed_geometry_collision_policy_or_control_inputs_refuse() {
    type Mutation = (&'static str, fn(&mut Fx));
    let mutations: Vec<Mutation> = vec![
        ("translation", |b| {
            arr_mut_val(
                &mut arr_mut_val(&mut b.doc, &["instances"])[0],
                &["translation"],
            )[0] = Value::Float(1.0)
        }),
        ("lighting", |b| {
            b.doc
                .set("lighting", val(r#"{"near_scene_range":[1.0,2.0,3.0]}"#))
        }),
        ("dims", |b| {
            let prim =
                &mut arr_mut_val(&mut arr_mut_val(&mut b.doc, &["collision"])[0], &["prims"])[0];
            arr_mut_val(prim, &["dims"])[0] = Value::Float(-2.0)
        }),
        ("policy", |b| {
            arr_mut_val(&mut b.doc, &["classes"])[0]
                .set("collision", val(r#"[["soldier","none"]]"#))
        }),
        ("raw class", |b| {
            arr_mut_val(&mut b.raw, &[])[0].set("props", val(r#"[["changed","1"]]"#))
        }),
        ("contact", |b| {
            edit_glb(&b.model(), |doc| {
                doc["meshes"][0]["extras"] = serde_json::json!({"contact_surface": true})
            })
        }),
        ("glb", |b| {
            cglb(
                &b.model(),
                &[[0., 0., 0.], [1., 0., 0.], [0., 0.001, 1.]],
                &[0, 1, 2],
                None,
            )
        }),
    ];
    for (name, mutation) in mutations {
        let tmp = TempDir::new("identity");
        let (a, mut b) = pair(&tmp);
        mutation(&mut b);
        assert!(identity_val(&a, &b, BOX).is_none(), "{name}");
    }
}

#[test]
fn signed_zero_control_change_is_not_erased_by_float_equality() {
    let tmp = TempDir::new("identity");
    let (a, mut b) = pair(&tmp);
    arr_mut_val(
        &mut arr_mut_val(&mut b.doc, &["instances"])[0],
        &["translation"],
    )[0] = Value::Float(-0.0);
    assert!(identity_val(&a, &b, BOX).is_none());
}

#[test]
fn unrelated_raw_class_files_are_recorded_without_changing_selected_chain() {
    let tmp = TempDir::new("identity");
    let (a, mut b) = pair(&tmp);
    arr_mut_val(&mut b.raw, &[]).push(val(
        r#"{"name":"unused_side_class","base":"prop","props":[]}"#,
    ));
    let row = identity_val(&a, &b, BOX).unwrap();
    let inv = row.get("raw_class_inventories").unwrap();
    assert_ne!(
        inv.get("reference").unwrap().get("sha256"),
        inv.get("source").unwrap().get("sha256")
    );
    assert_eq!(identity_problems_val(&row), Vec::<String>::new());
}

#[test]
fn receipt_requires_matching_physics_models_and_draw_states() {
    let tmp = TempDir::new("identity");
    let (a, b) = pair(&tmp);
    let row = identity_val(&a, &b, BOX).unwrap();
    let edits: Vec<fn(&mut Value)> = vec![
        |r| {
            at_mut_val(r, &["input_identity_evidence", "source"])
                .set("placements_sha256", Value::Str("d".repeat(64)))
        },
        |r| {
            arr_mut_val(r, &["model_files", "model"])[0]
                .set("source_sha256", Value::Str("d".repeat(64)))
        },
        |r| {
            r.set(
                "world_draw_dependencies",
                Value::obj(Vec::<(String, Value)>::new()),
            )
        },
        |r| r.set("residual_increase_certified_upper_m", Value::Bool(false)),
        |r| r.set("absolute_visible_residual_measured", Value::Bool(true)),
        |r| r.set("index", Value::Int(1)),
    ];
    for (n, edit) in edits.into_iter().enumerate() {
        let mut altered = row.clone();
        edit(&mut altered);
        assert!(!identity_problems_val(&altered).is_empty(), "edit {n}");
    }
}

fn cut(fx: &mut Fx, name: &str, mode: &str) {
    fx.doc.set("textures", val(r#"["cut"]"#));
    let (name, mode) = (name.to_string(), mode.to_string());
    edit_glb(&fx.model(), move |doc| {
        doc["materials"][0]["name"] = serde_json::json!(name);
        doc["materials"][0]["alphaMode"] = serde_json::json!(mode);
    });
}

#[test]
fn changed_effective_alpha_refuses_separate_root_identity() {
    let tmp = TempDir::new("identity");
    let (mut a, mut b) = pair(&tmp);
    for fx in [&mut a, &mut b] {
        fs::write(fx.textures().join("cut.ktx2"), ktx_default()).unwrap();
        cut(fx, "cut", "MASK");
    }
    assert!(
        identity_val(&a, &b, BOX).is_some(),
        "control: same alpha passes"
    );
    fs::write(b.textures().join("cut.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    assert!(identity_val(&a, &b, BOX).is_none());
}

#[test]
fn enhanced_override_prevents_missing_texture_identity_proof() {
    let tmp = TempDir::new("identity");
    let mut fx = Fx::new(&tmp.0);
    edit_glb(&fx.model(), |doc| {
        doc["materials"] = serde_json::json!([{"name":"skin","alphaMode":"BLEND"}])
    });
    fx.doc.set("textures", val(r#"["skin"]"#));
    fs::write(fx.textures().join("skin.tier2.ktx2"), b"present").unwrap();
    assert!(same_root(&fx, "nonopaque material has no measured texture: skin").is_none());
}

#[test]
fn lowrez_enhanced_fallback_cannot_bypass_native_identity() {
    let tmp = TempDir::new("identity");
    let mut fx = Fx::new(&tmp.0);
    fs::write(fx.textures().join("cut.ktx2"), ktx_default()).unwrap();
    fs::write(fx.textures().join("cut.tier2.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    edit_glb(&fx.model(), |doc| {
        doc["materials"] = serde_json::json!([{"name":"cut_lowrez","alphaMode":"MASK"}])
    });
    edit_glb(&fx.model(), |doc| {
        doc["meshes"][0]["primitives"][0]["material"] = serde_json::json!(0)
    });
    fx.doc.set("textures", val(r#"["cut"]"#));
    assert!(same_root(&fx, BOX).is_none());
}

#[test]
fn unknown_error_and_forged_receipt_are_not_accepted() {
    let tmp = TempDir::new("identity");
    let fx = Fx::new(&tmp.0);
    assert!(same_root(&fx, "bad mesh").is_none());
    let mut row = same_root(&fx, BOX).unwrap();
    row.set("reference_identical_input_root", Value::Str("true".into()));
    assert!(!identity_problems_val(&row).is_empty());
}

// Restored from commit3_tests.rs (dropped in 057b4c46c): the signed-box
// anomaly on two identical mini bakes proves a zero differential.
#[test]
fn native_anomaly_identity_on_mini_bake() {
    use crate::alignment::port_fixtures::build_mini_bake;
    let tmp = TempDir::new("c3_anom");
    let ref_root = tmp.0.join("ref");
    let src_root = tmp.0.join("src");
    build_mini_bake(&ref_root, 3.0, 0.0, true);
    build_mini_bake(&src_root, 3.0, 0.0, true);
    let mut rs = Scene::load(&ref_root, "m1", true).unwrap();
    let mut ss = Scene::load(&src_root, "m1", false).unwrap();
    let base = native_anomaly_identity_typed(
        &mut rs,
        &mut ss,
        (0, 0),
        "invalid collision primitive dimensions: box 'b0' [-3.0, 3.0, 3.0]",
    )
    .expect("identical signed-box anomaly should prove zero differential");
    assert_eq!(base.status, "baseline_input_identity");
    assert!(identity_problems_val(&receipt_val(&base)).is_empty());
}
