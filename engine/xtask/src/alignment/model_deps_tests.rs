//! Ports of scripts/tests/test_render_model_dependencies.py, one test per Python case.

use crate::alignment::model_deps::{
    dependency_problems, model_dependencies, model_descriptor, DrawSceneCache, DrawSceneContext,
    DANGLING,
};
use crate::alignment::port_fixtures::{
    arr_mut, glb as textured_glb, ktx, ktx_default, pj, s, TempDir,
};
use crate::alignment::scene_tests::{cglb, edit_glb};
use crate::version::py_json::PyJson;
use std::fs;
use std::path::{Path, PathBuf};

/// The SimpleNamespace scene of ModelDependencyTests.setUp.
#[derive(Clone)]
pub(crate) struct Stub {
    pub assets: PathBuf,
    pub folder: PathBuf,
    pub doc: PyJson,
    pub reference_art: bool,
    pub cache: DrawSceneCache,
}

impl DrawSceneContext for Stub {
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

pub(crate) struct Md {
    _tmp: TempDir,
    pub a: Stub,
    pub b: Stub,
}

impl Md {
    pub fn new() -> Self {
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
                doc: pj(r#"{"source_game":"bf1","models":["m"],"textures":["noicon"]}"#),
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

    fn try_check(&mut self) -> anyhow::Result<PyJson> {
        let (pa, pb) = (Self::m(&self.a), Self::m(&self.b));
        model_dependencies(&mut self.a, &mut self.b, &[pa], &[pb])
    }

    fn check(&mut self) -> PyJson {
        let r = self.try_check().unwrap();
        assert_eq!(dependency_problems(&r), Vec::<String>::new());
        r
    }

    fn mode(&self, value: &str) {
        for stub in [&self.a, &self.b] {
            edit_glb(&Self::m(stub), |doc| {
                doc["materials"][0]["alphaMode"] = serde_json::json!(value)
            });
        }
    }

    /// add_common_bad_uv: a loadable common model with one NaN texture coordinate.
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

fn source0(r: &PyJson) -> &PyJson {
    &r.get("source").and_then(PyJson::as_arr).unwrap()[0]
}

fn record0(r: &PyJson) -> &PyJson {
    &source0(r).get("records").and_then(PyJson::as_arr).unwrap()[0]
}

fn flag(v: &PyJson, key: &str) -> Option<bool> {
    v.get(key).and_then(PyJson::as_bool)
}

fn err_text(r: anyhow::Result<PyJson>) -> String {
    r.unwrap_err().to_string()
}

// test_opaque_loaded_file_removed_from_registry_cannot_pass
#[test]
fn opaque_loaded_file_removed_from_registry_cannot_pass() {
    let mut t = Md::new();
    t.b.doc.set("textures", pj("[]")); // File still exists. Actual renderer skips noicon.
    let r = t.check();
    assert_eq!(s(&r, "status"), "unmeasured");
    assert_eq!(s(record0(&r), "route"), "dangling_skip");
    assert_eq!(flag(source0(&r), "borrow_opaque"), Some(false));
}

// test_unregistered_model_file_cannot_supply_a_surface
#[test]
fn unregistered_model_file_cannot_supply_a_surface() {
    let mut t = Md::new();
    t.b.doc.set("models", pj("[]"));
    let err = err_text(t.try_check());
    assert!(err.contains("not the model loaded"), "{err}");
}

// test_rgb_only_texture_change_preserves_nonuniform_alpha_cutout
#[test]
fn rgb_only_texture_change_preserves_nonuniform_alpha_cutout() {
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
    assert_eq!(s(&r, "status"), "pass");
    assert_eq!(flag(source0(&r), "borrow_opaque"), Some(false));
}

// test_changed_alpha_or_last_mip_prevents_a_coverage_pass
#[test]
fn changed_alpha_or_last_mip_prevents_a_coverage_pass() {
    let mut t = Md::new();
    t.mode("MASK");
    fs::write(
        t.b.folder.join("textures/noicon.ktx2"),
        ktx([255; 4], 0, 64),
    )
    .unwrap();
    assert_eq!(s(&t.check(), "status"), "unmeasured");
}

// test_fully_covered_mask_ignores_texture_rgb_and_size
#[test]
fn fully_covered_mask_ignores_texture_rgb_and_size() {
    let mut t = Md::new();
    t.mode("MASK");
    fs::write(
        t.b.folder.join("textures/noicon.ktx2"),
        ktx([255; 4], 255, 254),
    )
    .unwrap();
    assert_eq!(s(&t.check(), "status"), "pass");
    assert_eq!(
        flag(source0(&t.check()), "all_surfaces_covered"),
        Some(true)
    );
}

// test_reference_never_uses_enhanced_alpha_as_baseline
#[test]
fn reference_never_uses_enhanced_alpha_as_baseline() {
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
    let r = model_dependencies(
        &mut t.a,
        &mut source,
        std::slice::from_ref(&m),
        std::slice::from_ref(&m),
    )
    .unwrap();
    assert_eq!(s(&r, "status"), "unmeasured");
}

// test_named_unloaded_material_is_drawn_gray_unless_census_skips
#[test]
fn named_unloaded_material_is_drawn_gray_unless_census_skips() {
    let mut t = Md::new();
    t.b.doc.set("textures", pj("[]"));
    edit_glb(&Md::m(&t.b), |doc| {
        doc["materials"][0]["name"] = serde_json::json!("real_missing")
    });
    let r = t.check();
    assert_eq!(s(&r, "status"), "pass");
    assert_eq!(s(record0(&r), "route"), "lookup_failed_gray");
    assert_eq!(flag(source0(&r), "borrow_opaque"), Some(true));
}

// test_lowrez_lookup_uses_registered_full_sheet
#[test]
fn lowrez_lookup_uses_registered_full_sheet() {
    let mut t = Md::new();
    edit_glb(&Md::m(&t.b), |doc| {
        doc["materials"][0]["name"] = serde_json::json!("noicon_lowrez")
    });
    assert_eq!(s(&t.check(), "status"), "pass");
}

// test_same_skip_is_baseline_identity_but_never_borrowed
#[test]
fn same_skip_is_baseline_identity_but_never_borrowed() {
    let mut t = Md::new();
    t.a.doc.set("textures", pj("[]"));
    t.b.doc.set("textures", pj("[]"));
    let r = t.check();
    assert_eq!(s(&r, "status"), "pass");
    assert_eq!(flag(source0(&r), "all_surfaces_covered"), Some(false));
    assert_eq!(flag(source0(&r), "borrow_opaque"), Some(false));
}

// test_receipt_cannot_drop_tier_or_forge_coverage
#[test]
fn receipt_cannot_drop_tier_or_forge_coverage() {
    let mut t = Md::new();
    let mut r = t.check();
    arr_mut(&mut arr_mut(&mut r, &["source"])[0], &["records"]).pop();
    assert!(!dependency_problems(&r).is_empty());
    let mut r = t.check();
    arr_mut(&mut arr_mut(&mut r, &["source"])[0], &["records"])[0]
        .set("coverage", PyJson::Str("absent".into()));
    assert!(!dependency_problems(&r).is_empty());
}

// test_loadable_unrelated_nan_uv_does_not_invent_a_common_abort
#[test]
fn loadable_unrelated_nan_uv_does_not_invent_a_common_abort() {
    let mut t = Md::new();
    t.add_common_bad_uv();
    let row = t.check();
    assert_eq!(s(&row, "status"), "pass");
    let notes = source0(&row)
        .get("model_load_notes")
        .and_then(|n| n.get("ps2"))
        .and_then(PyJson::as_arr)
        .unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].get("nonfinite_uv_rows").and_then(PyJson::as_i64),
        Some(1)
    );
    assert_eq!(notes[0].get("world_instance_ids"), Some(&pj("[]")));
}

// test_actually_selected_nan_uv_model_still_fails_its_own_draw_receipt
#[test]
fn actually_selected_nan_uv_model_still_fails_its_own_draw_receipt() {
    let mut t = Md::new();
    let path = t.add_common_bad_uv();
    let err = model_descriptor(&path, &mut t.b).unwrap_err().to_string();
    assert!(err.contains("texture coordinates"), "{err}");
}

// test_invalid_common_render_grid_cannot_supply_phantom_common_textures
#[test]
fn invalid_common_render_grid_cannot_supply_phantom_common_textures() {
    let mut t = Md::new();
    let path = t.add_common_bad_uv();
    edit_glb(&path, |doc| {
        doc["meshes"][0]["extras"] = serde_json::json!({"render_grid_offset": -1})
    });
    let err = err_text(t.try_check());
    assert!(err.contains("uncertified"), "{err}");
}

// test_actual_common_abort_cannot_supply_an_opaque_noicon_binding
#[test]
fn actual_common_abort_cannot_supply_an_opaque_noicon_binding() {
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
    t.b.doc.set("textures", pj("[]"));
    let err = err_text(t.try_check());
    assert!(err.contains("uncertified"), "{err}");
}

// test_unused_common_contact_metadata_must_still_be_a_strict_bool
#[test]
fn unused_common_contact_metadata_must_still_be_a_strict_bool() {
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
        let err = err_text(t.try_check());
        assert!(err.contains("uncertified"), "{err}");
    }
}

// test_census_route_matches_actual_renderer_list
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
