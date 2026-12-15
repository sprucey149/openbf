//! Ports of scripts/tests/test_render_terrain_dependencies.py, one test per Python case.

use crate::alignment::port_fixtures::{arr_mut, at_mut, glb, ktx, ktx_default, pj, s, TempDir};
use crate::alignment::terrain_deps::{ktx_descriptor, terrain_dependencies};
use crate::alignment::terrain_deps_validate::dependency_problems;
use crate::version::py_json::PyJson;
use std::fs;
use std::path::PathBuf;

/// DrawDependencyTests.setUp.
struct Deps {
    tmp: TempDir,
    reference: PathBuf,
    source: PathBuf,
    manifest: PyJson,
}

impl Deps {
    fn new() -> Self {
        let tmp = TempDir::new("terrain_deps");
        let reference = tmp.0.join("ref");
        let source = tmp.0.join("src");
        let manifest = pj(
            r#"{"source_game":"bf1","terrain_glb":"base.glb","lowres_glb":"far.glb",
            "textures":["ground","far_tex"],
            "sky":{"terrain_enable":1.0,"low_res_terrain":"far_tex","low_res_max_distance":2000.0},
            "lighting":{"near_scene_range":[0.0,100.0,150.0],"far_scene_range":1000.0}}"#,
        );
        for root in [&reference, &source] {
            let folder = root.join("map");
            fs::create_dir_all(folder.join("textures")).unwrap();
            fs::write(
                folder.join("base.glb"),
                glb("ground", 0.0, 0.0, None, false),
            )
            .unwrap();
            fs::write(
                folder.join("far.glb"),
                glb(
                    "this_material_is_not_the_far_binding",
                    0.0,
                    0.0,
                    None,
                    false,
                ),
            )
            .unwrap();
            for name in ["ground", "far_tex"] {
                fs::write(folder.join(format!("textures/{name}.ktx2")), ktx_default()).unwrap();
            }
        }
        Self {
            tmp,
            reference,
            source,
            manifest,
        }
    }

    fn r(&self, rel: &str) -> PathBuf {
        self.reference.join("map").join(rel)
    }

    fn src(&self, rel: &str) -> PathBuf {
        self.source.join("map").join(rel)
    }

    fn check(&self, reference: Option<&PyJson>, source: Option<&PyJson>) -> PyJson {
        let receipt = terrain_dependencies(
            &self.reference,
            &self.source,
            "map",
            reference.unwrap_or(&self.manifest),
            source.unwrap_or(&self.manifest),
        );
        assert_eq!(dependency_problems(&receipt), Vec::<String>::new());
        receipt
    }

    fn status(&self, reference: Option<&PyJson>, source: Option<&PyJson>) -> String {
        s(&self.check(reference, source), "status")
    }

    fn no_lowres_reference(&self) -> PyJson {
        let mut reference = self.manifest.clone();
        *at_mut(&mut reference, &["lowres_glb"]) = PyJson::Null;
        fs::write(self.r("base.glb"), glb("ground", 0.0, 0.0, None, true)).unwrap();
        fs::write(self.src("base.glb"), glb("ground", 0.0, 0.0, None, true)).unwrap();
        fs::write(self.src("far.glb"), glb("ignored", 0.0, 0.0, None, true)).unwrap();
        reference
    }
}

fn records(receipt: &PyJson) -> &[PyJson] {
    receipt.get("records").and_then(PyJson::as_arr).unwrap()
}

// test_enable_and_opt_in_range_policy_are_measured
#[test]
fn enable_and_opt_in_range_policy_are_measured() {
    let d = Deps::new();
    let mut source = d.manifest.clone();
    *at_mut(&mut source, &["sky", "terrain_enable"]) = PyJson::Int(0);
    assert_eq!(d.status(None, Some(&source)), "offender");
    let mut source = d.manifest.clone();
    arr_mut(&mut source, &["lighting", "near_scene_range"])[2] = PyJson::Int(151);
    assert_eq!(d.status(None, Some(&source)), "offender");
    let mut reference = d.manifest.clone();
    let mut source = d.manifest.clone();
    *at_mut(&mut reference, &["source_game"]) = PyJson::Str("bf2".into());
    *at_mut(&mut source, &["source_game"]) = PyJson::Str("bf2".into());
    *at_mut(&mut source, &["sky", "terrain_enable"]) = PyJson::Int(0);
    assert_eq!(d.status(Some(&reference), Some(&source)), "pass");
}

// test_extra_far_art_needs_a_direct_canonical_geometry_proof
#[test]
fn extra_far_art_needs_a_direct_canonical_geometry_proof() {
    let d = Deps::new();
    let reference = d.no_lowres_reference();
    let receipt = d.check(Some(&reference), None);
    assert_eq!(s(&receipt, "status"), "pass");
    assert!(records(&receipt)
        .iter()
        .any(|r| s(r, "kind") == "far_geometry"));
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.02, None, true)).unwrap();
    assert_eq!(d.status(Some(&reference), None), "offender");
}

// test_a_file_outside_loaded_name_registry_does_not_bind
#[test]
fn a_file_outside_loaded_name_registry_does_not_bind() {
    let d = Deps::new();
    let mut source = d.manifest.clone();
    *at_mut(&mut source, &["textures"]) = pj(r#"["far_tex"]"#);
    assert!(d.src("textures/ground.ktx2").is_file());
    assert_eq!(d.status(None, Some(&source)), "offender");
}

// test_common_fallback_and_lowrez_alias_match_runtime
#[test]
fn common_fallback_and_lowrez_alias_match_runtime() {
    let d = Deps::new();
    let mut manifest = d.manifest.clone();
    *at_mut(&mut manifest, &["textures"]) = pj(r#"["far_tex"]"#);
    for root in [&d.reference, &d.source] {
        fs::write(
            root.join("map/base.glb"),
            glb("GROUND_LOWREZ", 0.0, 0.0, None, false),
        )
        .unwrap();
        let common = root.join("common_bf1");
        fs::create_dir_all(common.join("textures")).unwrap();
        fs::write(
            common.join("common.ron"),
            r#"(models: [], textures: ["Ground"], collision: [])"#,
        )
        .unwrap();
        fs::write(common.join("textures/Ground.ktx2"), ktx_default()).unwrap();
    }
    let receipt = d.check(Some(&manifest), Some(&manifest));
    assert_eq!(s(&receipt, "status"), "pass");
    let base: Vec<&PyJson> = records(&receipt)
        .iter()
        .filter(|r| s(r, "kind") == "base_texture")
        .collect();
    assert!(base
        .iter()
        .all(|r| s(r.get("source").unwrap(), "owner") == "common"));
}

// test_map_names_shadow_common_and_tier2_is_selected_by_file
#[test]
fn map_names_shadow_common_and_tier2_is_selected_by_file() {
    let d = Deps::new();
    let mut source = d.manifest.clone();
    if let PyJson::ObjOrd(m) = &mut source {
        m.push(("texture_tier2".into(), PyJson::Arr(Vec::new())));
    }
    fs::write(d.src("textures/far_tex.tier2.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    let receipt = d.check(None, Some(&source));
    assert_eq!(s(&receipt, "status"), "offender");
    let far: Vec<&PyJson> = records(&receipt)
        .iter()
        .filter(|r| s(r, "kind") == "far_alpha")
        .collect();
    let tier = |t: &str| {
        far.iter()
            .rev()
            .find(|r| s(r, "tier") == t)
            .map(|r| s(r, "status"))
    };
    assert_eq!(tier("ps2").as_deref(), Some("pass"));
    assert_eq!(tier("pc").as_deref(), Some("offender"));
}

// test_far_sheet_opaque_glb_still_discards_transparent_texture
#[test]
fn far_sheet_opaque_glb_still_discards_transparent_texture() {
    let d = Deps::new();
    fs::write(d.src("textures/far_tex.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    assert_eq!(d.status(None, None), "offender");
}

// test_every_loaded_mip_and_vertex_alpha_must_cover
#[test]
fn every_loaded_mip_and_vertex_alpha_must_cover() {
    let d = Deps::new();
    fs::write(d.src("textures/far_tex.ktx2"), ktx([255; 4], 0, 64)).unwrap();
    assert_ne!(d.status(None, None), "pass");
    fs::write(d.src("textures/far_tex.ktx2"), ktx_default()).unwrap();
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.0, Some(0), false)).unwrap();
    assert_eq!(d.status(None, None), "offender");
}

// test_alpha_32_is_sufficient_and_rgb_may_differ
#[test]
fn alpha_32_is_sufficient_and_rgb_may_differ() {
    let d = Deps::new();
    fs::write(d.src("textures/far_tex.ktx2"), ktx([32; 4], 32, 240)).unwrap();
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.1, None, false)).unwrap();
    assert_eq!(d.status(None, None), "pass");
}

// test_native_nonuniform_alpha_identity_survives_rgb_changes
#[test]
fn native_nonuniform_alpha_identity_survives_rgb_changes() {
    let d = Deps::new();
    fs::write(d.r("textures/far_tex.ktx2"), ktx([0, 255, 0, 255], 128, 24)).unwrap();
    fs::write(
        d.src("textures/far_tex.ktx2"),
        ktx([0, 255, 0, 255], 128, 240),
    )
    .unwrap();
    assert_eq!(d.status(None, None), "pass");
}

// test_nonuniform_alpha_with_changed_uv_or_geometry_is_unmeasured
#[test]
fn nonuniform_alpha_with_changed_uv_or_geometry_is_unmeasured() {
    let d = Deps::new();
    for path in [d.r("textures/far_tex.ktx2"), d.src("textures/far_tex.ktx2")] {
        fs::write(path, ktx([0, 255, 0, 255], 128, 64)).unwrap();
    }
    fs::write(d.src("far.glb"), glb("ignored", 0.25, 0.0, None, false)).unwrap();
    assert_eq!(d.status(None, None), "unmeasured");
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.01, None, false)).unwrap();
    assert_eq!(d.status(None, None), "unmeasured");
}

// test_missing_texture_and_malformed_metadata_fail_closed
#[test]
fn missing_texture_and_malformed_metadata_fail_closed() {
    let d = Deps::new();
    let path = d.src("textures/ground.ktx2");
    fs::remove_file(&path).unwrap();
    assert_eq!(d.status(None, None), "unmeasured");
    let mut raw = ktx_default();
    raw[48..52].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
    fs::write(&path, raw).unwrap();
    assert_eq!(d.status(None, None), "unmeasured");
}

// test_cannot_drop_texture_proofs_or_direct_far_proof
#[test]
fn cannot_drop_texture_proofs_or_direct_far_proof() {
    let d = Deps::new();
    let receipt = d.check(None, None);
    assert_eq!(s(&receipt, "status"), "pass");
    for kind in ["base_texture", "far_texture", "far_alpha"] {
        let mut broken = receipt.clone();
        arr_mut(&mut broken, &["records"]).retain(|r| s(r, "kind") != kind);
        assert!(!dependency_problems(&broken).is_empty(), "{kind}");
    }
    let reference = d.no_lowres_reference();
    let mut extra = d.check(Some(&reference), None);
    assert_eq!(s(&extra, "status"), "pass");
    arr_mut(&mut extra, &["records"]).retain(|r| s(r, "kind") != "far_geometry");
    assert!(!dependency_problems(&extra).is_empty());
}

// test_hostile_ktx_headers_are_bounded_under_watchdog
// Python ran the parser in a subprocess with a 3 s timeout; this runs it on a
// thread and fails if any header is accepted or the batch takes over 3 s.
#[test]
fn hostile_ktx_headers_are_bounded_under_watchdog() {
    let d = Deps::new();
    let root = d.tmp.0.join("hostile");
    fs::create_dir_all(&root).unwrap();
    let mut paths = Vec::new();
    for (index, offset) in [
        20usize, 24, 40, 44, 48, 52, 56, 60, 64, 72, 80, 88, 96, 104, 112, 120,
    ]
    .into_iter()
    .enumerate()
    {
        let mut raw = ktx_default();
        raw[offset..offset + 4].copy_from_slice(&0xffff_ffffu32.to_le_bytes());
        let path = root.join(format!("{index}.ktx2"));
        fs::write(&path, raw).unwrap();
        paths.push(path);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let accepted: Vec<String> = paths
            .iter()
            .filter(|p| ktx_descriptor(p).is_ok())
            .map(|p| p.display().to_string())
            .collect();
        let _ = tx.send(accepted);
    });
    let accepted = rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("ktx parser watchdog");
    assert!(
        accepted.is_empty(),
        "hostile header was accepted: {accepted:?}"
    );
}

// test_cannot_omit_a_tier_or_flag_variant_from_passing_receipt
#[test]
fn cannot_omit_a_tier_or_flag_variant_from_passing_receipt() {
    let d = Deps::new();
    let receipt = d.check(None, None);
    assert_eq!(s(&receipt, "status"), "pass");
    let mut broken = receipt.clone();
    *at_mut(&mut broken, &["tiers"]) = pj(r#"["pc"]"#);
    assert!(!dependency_problems(&broken).is_empty());
    let mut broken = receipt.clone();
    arr_mut(&mut broken, &["records"]).remove(0);
    assert!(!dependency_problems(&broken).is_empty());
}
