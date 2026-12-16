//! Tests for world model render dependency proofs and validator.

use crate::alignment::model_deps::{
    dependency_problems_val, model_dependencies_typed, model_descriptor_typed, DrawSceneCache,
    DrawSceneContext, ModelDepReceipt, DANGLING,
};
use crate::alignment::port_fixtures::{glb as textured_glb, ktx, ktx_default, TempDir};
use crate::alignment::scene_tests::{cglb, edit_glb};
use crate::alignment::terrain_deps::to_value;
use crate::json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn jv(text: &str) -> Value {
    Value::parse(text).unwrap()
}

fn val_set(obj: &mut Value, key: &str, val: Value) {
    if let Value::Obj(entries) = obj {
        if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
            *slot = val;
        } else {
            entries.push((key.to_string(), val));
        }
    }
}

#[derive(Clone)]
struct Stub {
    assets: PathBuf,
    folder: PathBuf,
    doc: Value,
    reference_art: bool,
    cache: DrawSceneCache,
}

impl DrawSceneContext for Stub {
    fn assets(&self) -> &Path {
        &self.assets
    }
    fn folder(&self) -> &Path {
        &self.folder
    }
    fn doc_value(&self) -> Value {
        self.doc.clone()
    }
    fn reference_art(&self) -> bool {
        self.reference_art
    }
    fn draw_cache_mut(&mut self) -> &mut DrawSceneCache {
        &mut self.cache
    }
    fn world_instance_consumers_val(&self, _expected: &Path) -> Vec<Value> {
        Vec::new()
    }
}

struct Md {
    _tmp: TempDir,
    a: Stub,
    b: Stub,
}

impl Md {
    fn new() -> Self {
        let tmp = TempDir::new("model_deps");
        let mut scenes = Vec::new();
        for (name, reference) in [("ref", true), ("src", false)] {
            let root = tmp.0.join(name);
            let folder = root.join("map");
            fs::create_dir_all(folder.join("models")).unwrap();
            fs::create_dir_all(folder.join("textures")).unwrap();
            let m = folder.join("models/m.glb");
            cglb(
                &m,
                &[[0., 0., 0.], [6., 0., 0.], [0., 0., 6.]],
                &[0, 1, 2],
                Some("OPAQUE"),
            );
            edit_glb(&m, |doc| {
                doc["materials"][0]["name"] = serde_json::json!("noicon")
            });
            fs::write(folder.join("textures/noicon.ktx2"), ktx_default()).unwrap();
            scenes.push(Stub {
                assets: root,
                folder,
                doc: jv(r#"{"source_game":"bf1","models":["m"],"textures":["noicon"]}"#),
                reference_art: reference,
                cache: DrawSceneCache::default(),
            });
        }
        let b = scenes.pop().unwrap();
        let a = scenes.pop().unwrap();
        Self { _tmp: tmp, a, b }
    }

    fn m(stub: &Stub) -> PathBuf {
        stub.folder.join("models/m.glb")
    }

    fn try_check(&mut self) -> anyhow::Result<ModelDepReceipt> {
        let (pa, pb) = (Self::m(&self.a), Self::m(&self.b));
        model_dependencies_typed(&mut self.a, &mut self.b, &[pa], &[pb])
    }

    fn check(&mut self) -> ModelDepReceipt {
        let r = self.try_check().unwrap();
        assert_eq!(dependency_problems_val(&to_value(&r)), Vec::<String>::new());
        r
    }

    fn mode(&self, value: &str) {
        for stub in [&self.a, &self.b] {
            edit_glb(&Self::m(stub), |doc| {
                doc["materials"][0]["alphaMode"] = serde_json::json!(value)
            });
        }
    }

    fn add_common_bad_uv(&self) -> PathBuf {
        let common = self.b.assets.join("common_bf1");
        fs::create_dir_all(common.join("models")).unwrap();
        fs::write(
            common.join("common.ron"),
            r#"(models: ["unrelated_uv_model"], textures: [], collision: [])"#,
        )
        .unwrap();
        let mut raw = textured_glb("ground", 0.0, 0.0, None, false);
        let size = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
        let doc: serde_json::Value = serde_json::from_slice(&raw[20..20 + size]).unwrap();
        let part = &doc["meshes"][0]["primitives"][0];
        let accessor =
            &doc["accessors"][part["attributes"]["TEXCOORD_0"].as_u64().unwrap() as usize];
        let view = &doc["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
        let start = view.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let at = 20 + size + 8 + start;
        raw[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        let path = common.join("models/unrelated_uv_model.glb");
        fs::write(&path, raw).unwrap();
        path
    }
}

#[test]
fn registry_skip_unregistered_gray_and_lowrez_routes() {
    let mut t = Md::new();
    val_set(&mut t.b.doc, "textures", jv("[]"));
    let r = t.check();
    assert_eq!(r.status, "unmeasured");
    assert_eq!(r.source[0].records[0].route, "dangling_skip");
    assert!(!r.source[0].borrow_opaque);

    let mut t = Md::new();
    val_set(&mut t.b.doc, "models", jv("[]"));
    let err = t.try_check().unwrap_err().to_string();
    assert!(err.contains("not the model loaded"), "{err}");

    let mut t = Md::new();
    val_set(&mut t.b.doc, "textures", jv("[]"));
    edit_glb(&Md::m(&t.b), |doc| {
        doc["materials"][0]["name"] = serde_json::json!("real_missing")
    });
    let r = t.check();
    assert_eq!(r.status, "pass");
    assert_eq!(r.source[0].records[0].route, "lookup_failed_gray");
    assert!(r.source[0].borrow_opaque);

    let mut t = Md::new();
    edit_glb(&Md::m(&t.b), |doc| {
        doc["materials"][0]["name"] = serde_json::json!("noicon_lowrez")
    });
    assert_eq!(t.check().status, "pass");

    let mut t = Md::new();
    val_set(&mut t.a.doc, "textures", jv("[]"));
    val_set(&mut t.b.doc, "textures", jv("[]"));
    let r = t.check();
    assert_eq!(r.status, "pass");
    assert!(!r.source[0].all_surfaces_covered);
    assert!(!r.source[0].borrow_opaque);
}

#[test]
fn mask_alpha_rgb_mip_and_tier2_baseline_rules() {
    let mut t = Md::new();
    t.mode("MASK");
    for (stub, rgb) in [(&t.a, 8), (&t.b, 240)] {
        fs::write(
            stub.folder.join("textures/noicon.ktx2"),
            ktx([0, 255, 0, 255], 255, rgb),
        )
        .unwrap();
    }
    let r = t.check();
    assert_eq!(r.status, "pass");
    assert!(!r.source[0].borrow_opaque);

    let mut t = Md::new();
    t.mode("MASK");
    fs::write(
        t.b.folder.join("textures/noicon.ktx2"),
        ktx([255; 4], 0, 64),
    )
    .unwrap();
    assert_eq!(t.check().status, "unmeasured");

    let mut t = Md::new();
    t.mode("MASK");
    fs::write(
        t.b.folder.join("textures/noicon.ktx2"),
        ktx([255; 4], 255, 254),
    )
    .unwrap();
    let r = t.check();
    assert_eq!(r.status, "pass");
    assert!(r.source[0].all_surfaces_covered);

    let mut t = Md::new();
    t.mode("MASK");
    fs::write(
        t.a.folder.join("textures/noicon.tier2.ktx2"),
        ktx([0, 255, 0, 255], 255, 64),
    )
    .unwrap();
    let mut source = t.a.clone();
    source.reference_art = false;
    source.cache = DrawSceneCache::default();
    let m = Md::m(&t.a);
    let r = model_dependencies_typed(
        &mut t.a,
        &mut source,
        std::slice::from_ref(&m),
        std::slice::from_ref(&m),
    )
    .unwrap();
    assert_eq!(r.status, "unmeasured");
}

#[test]
fn receipt_cannot_drop_tier_or_forge_coverage() {
    let mut t = Md::new();
    let mut r = t.check();
    r.source[0].records.pop();
    assert!(!dependency_problems_val(&to_value(&r)).is_empty());

    let mut r = t.check();
    r.source[0].records[0].coverage = "absent".into();
    assert!(!dependency_problems_val(&to_value(&r)).is_empty());
}

#[test]
fn common_nan_uv_and_strict_metadata_guards() {
    let mut t = Md::new();
    let bad_path = t.add_common_bad_uv();
    let row = t.check();
    assert_eq!(row.status, "pass");
    let notes = row.source[0]
        .model_load_notes
        .get("ps2")
        .and_then(Value::as_arr)
        .unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].get("nonfinite_uv_rows").and_then(Value::as_i64),
        Some(1)
    );
    assert_eq!(notes[0].get("world_instance_ids"), Some(&jv("[]")));

    let err = model_descriptor_typed(&bad_path, &mut t.b)
        .unwrap_err()
        .to_string();
    assert!(err.contains("texture coordinates"), "{err}");

    let mut t = Md::new();
    let path = t.add_common_bad_uv();
    edit_glb(&path, |doc| {
        doc["meshes"][0]["extras"] = serde_json::json!({"render_grid_offset": -1})
    });
    let err = t.try_check().unwrap_err().to_string();
    assert!(err.contains("uncertified"), "{err}");

    let mut t = Md::new();
    let common = t.b.assets.join("common_bf1");
    fs::create_dir_all(common.join("models")).unwrap();
    fs::create_dir_all(common.join("textures")).unwrap();
    fs::write(
        common.join("common.ron"),
        r#"(models: ["grid_model"], textures: ["noicon"], collision: [])"#,
    )
    .unwrap();
    let grid = common.join("models/grid_model.glb");
    cglb(
        &grid,
        &[[0., 0., 0.], [1., 0., 0.], [0., 0., 1.]],
        &[0, 1, 2],
        None,
    );
    edit_glb(
        &grid,
        |doc| {
            doc["meshes"][0]["extras"] =
                serde_json::json!({"render_grid_offset": -1, "render_grid_size": 2})
        },
    );
    fs::write(common.join("textures/noicon.ktx2"), ktx_default()).unwrap();
    val_set(&mut t.b.doc, "textures", jv("[]"));
    let err = t.try_check().unwrap_err().to_string();
    assert!(err.contains("uncertified"), "{err}");

    let mut t = Md::new();
    for value in [serde_json::json!("true"), serde_json::Value::Null] {
        let path = if t.b.assets.join("common_bf1").exists() {
            t.b.assets.join("common_bf1/models/unrelated_uv_model.glb")
        } else {
            t.add_common_bad_uv()
        };
        edit_glb(&path, |doc| {
            doc["meshes"][0]["extras"] = serde_json::json!({ "contact_surface": value })
        });
        t.b.cache = DrawSceneCache::default();
        let err = t.try_check().unwrap_err().to_string();
        assert!(err.contains("uncertified"), "{err}");
    }
}

#[test]
fn census_route_matches_actual_renderer_list() {
    let text =
        fs::read_to_string(crate::util::repo_root().join("engine/crates/game/src/viewer/scene.rs"))
            .unwrap();
    let block = text
        .split_once("const DANGLING_ON_DISC: &[&str] = &[")
        .unwrap()
        .1;
    let block = block.split_once("];").unwrap().0;
    let names: Vec<&str> = block.split('"').skip(1).step_by(2).collect();
    assert_eq!(names, DANGLING);
}

#[test]
fn route_and_coverage_classification() {
    use crate::alignment::model_deps::{coverage, route};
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
}

// Restored from commit2_tests.rs (dropped in 057b4c46c).
#[test]
fn model_dependencies_receipt_passes_on_identical_scenes() {
    use crate::alignment::port_fixtures::{write_raw_glb, write_rgba_ktx2};
    let tmp = TempDir::new("mdeps_c2");
    let dir = tmp.0.clone();
    let map_dir = dir.join("m1");
    fs::create_dir_all(map_dir.join("models")).unwrap();
    fs::create_dir_all(map_dir.join("textures")).unwrap();
    fs::create_dir_all(dir.join("common_bf1")).unwrap();
    fs::write(
        dir.join("common_bf1/common.ron"),
        "(models: [], textures: [])",
    )
    .unwrap();
    write_rgba_ktx2(&map_dir.join("textures/wall.ktx2"), 2, 2, 128, 255);
    let glb_path = map_dir.join("models/box.glb");
    write_raw_glb(
        &glb_path,
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        &[0, 1, 2],
        "wall",
        "OPAQUE",
    );
    let doc = jv(r#"{"source_game":"bf1","models":["box"],"textures":["wall"]}"#);
    let mut ref_scene = Stub {
        assets: dir.clone(),
        folder: map_dir.clone(),
        doc: doc.clone(),
        reference_art: true,
        cache: DrawSceneCache::default(),
    };
    let mut src_scene = Stub {
        reference_art: false,
        ..ref_scene.clone()
    };
    let receipt = model_dependencies_typed(
        &mut ref_scene,
        &mut src_scene,
        std::slice::from_ref(&glb_path),
        std::slice::from_ref(&glb_path),
    )
    .unwrap();
    assert_eq!(receipt.status, "pass");
    assert!(dependency_problems_val(&to_value(&receipt)).is_empty());
}
