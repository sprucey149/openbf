//! Tests for terrain draw dependency proofs and validator.

use crate::alignment::port_fixtures::{glb, ktx, ktx_default, TempDir};
use crate::alignment::terrain_deps::{
    ktx_descriptor, terrain_dependencies_typed, to_value, TerrainDepReceipt,
};
use crate::alignment::terrain_deps_validate::dependency_problems_val;
use crate::json::Value;
use std::fs;
use std::path::PathBuf;

fn jv(text: &str) -> Value {
    Value::parse(text).unwrap()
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

fn val_arr_mut<'a>(root: &'a mut Value, path: &[&str]) -> &'a mut Vec<Value> {
    match val_at_mut(root, path) {
        Value::Arr(a) => a,
        other => panic!("expected array, got {other:?}"),
    }
}

struct Deps {
    tmp: TempDir,
    reference: PathBuf,
    source: PathBuf,
    manifest: Value,
}

impl Deps {
    fn new() -> Self {
        let tmp = TempDir::new("terrain_deps");
        let reference = tmp.0.join("ref");
        let source = tmp.0.join("src");
        let manifest = jv(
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

    fn check(&self, reference: Option<&Value>, source: Option<&Value>) -> TerrainDepReceipt {
        let receipt = terrain_dependencies_typed(
            &self.reference,
            &self.source,
            "map",
            reference.unwrap_or(&self.manifest),
            source.unwrap_or(&self.manifest),
        );
        assert_eq!(
            dependency_problems_val(&to_value(&receipt)),
            Vec::<String>::new()
        );
        receipt
    }

    fn status(&self, reference: Option<&Value>, source: Option<&Value>) -> String {
        self.check(reference, source).status
    }

    fn no_lowres_reference(&self) -> Value {
        let mut reference = self.manifest.clone();
        *val_at_mut(&mut reference, &["lowres_glb"]) = Value::Null;
        fs::write(self.r("base.glb"), glb("ground", 0.0, 0.0, None, true)).unwrap();
        fs::write(self.src("base.glb"), glb("ground", 0.0, 0.0, None, true)).unwrap();
        fs::write(self.src("far.glb"), glb("ignored", 0.0, 0.0, None, true)).unwrap();
        reference
    }
}

#[test]
fn enable_range_policy_and_extra_far_geometry() {
    let d = Deps::new();
    let mut source = d.manifest.clone();
    *val_at_mut(&mut source, &["sky", "terrain_enable"]) = Value::Int(0);
    assert_eq!(d.status(None, Some(&source)), "offender");
    let mut source = d.manifest.clone();
    val_arr_mut(&mut source, &["lighting", "near_scene_range"])[2] = Value::Int(151);
    assert_eq!(d.status(None, Some(&source)), "offender");
    let mut reference = d.manifest.clone();
    let mut source = d.manifest.clone();
    *val_at_mut(&mut reference, &["source_game"]) = Value::Str("bf2".into());
    *val_at_mut(&mut source, &["source_game"]) = Value::Str("bf2".into());
    *val_at_mut(&mut source, &["sky", "terrain_enable"]) = Value::Int(0);
    assert_eq!(d.status(Some(&reference), Some(&source)), "pass");

    let reference = d.no_lowres_reference();
    let receipt = d.check(Some(&reference), None);
    assert_eq!(receipt.status, "pass");
    assert!(receipt.records.iter().any(|r| r.kind == "far_geometry"));
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.02, None, true)).unwrap();
    assert_eq!(d.status(Some(&reference), None), "offender");
}

#[test]
fn texture_registry_common_fallback_and_tier2_selection() {
    let d = Deps::new();
    let mut source = d.manifest.clone();
    *val_at_mut(&mut source, &["textures"]) = jv(r#"["far_tex"]"#);
    assert!(d.src("textures/ground.ktx2").is_file());
    assert_eq!(d.status(None, Some(&source)), "offender");

    let d2 = Deps::new();
    let mut manifest = d2.manifest.clone();
    *val_at_mut(&mut manifest, &["textures"]) = jv(r#"["far_tex"]"#);
    for root in [&d2.reference, &d2.source] {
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
    let receipt = d2.check(Some(&manifest), Some(&manifest));
    assert_eq!(receipt.status, "pass");
    assert!(receipt
        .records
        .iter()
        .filter(|r| r.kind == "base_texture")
        .all(|r| r.source.get("owner").and_then(Value::as_str) == Some("common")));

    let d3 = Deps::new();
    let mut source = d3.manifest.clone();
    if let Value::Obj(m) = &mut source {
        m.push(("texture_tier2".into(), Value::Arr(Vec::new())));
    }
    fs::write(d3.src("textures/far_tex.tier2.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    let receipt = d3.check(None, Some(&source));
    assert_eq!(receipt.status, "offender");
    let tier = |t: &str| {
        receipt
            .records
            .iter()
            .rev()
            .find(|r| r.kind == "far_alpha" && r.tier.as_deref() == Some(t))
            .map(|r| r.status.as_str())
    };
    assert_eq!(tier("ps2"), Some("pass"));
    assert_eq!(tier("pc"), Some("offender"));
}

#[test]
fn far_sheet_alpha_coverage_and_nonuniform_identity() {
    let d = Deps::new();
    fs::write(d.src("textures/far_tex.ktx2"), ktx([0; 4], 0, 64)).unwrap();
    assert_eq!(d.status(None, None), "offender");

    fs::write(d.src("textures/far_tex.ktx2"), ktx([255; 4], 0, 64)).unwrap();
    assert_ne!(d.status(None, None), "pass");
    fs::write(d.src("textures/far_tex.ktx2"), ktx_default()).unwrap();
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.0, Some(0), false)).unwrap();
    assert_eq!(d.status(None, None), "offender");

    fs::write(d.src("textures/far_tex.ktx2"), ktx([32; 4], 32, 240)).unwrap();
    fs::write(d.src("far.glb"), glb("ignored", 0.0, 0.1, None, false)).unwrap();
    assert_eq!(d.status(None, None), "pass");

    let d2 = Deps::new();
    fs::write(
        d2.r("textures/far_tex.ktx2"),
        ktx([0, 255, 0, 255], 128, 24),
    )
    .unwrap();
    fs::write(
        d2.src("textures/far_tex.ktx2"),
        ktx([0, 255, 0, 255], 128, 240),
    )
    .unwrap();
    assert_eq!(d2.status(None, None), "pass");

    for path in [
        d2.r("textures/far_tex.ktx2"),
        d2.src("textures/far_tex.ktx2"),
    ] {
        fs::write(path, ktx([0, 255, 0, 255], 128, 64)).unwrap();
    }
    fs::write(d2.src("far.glb"), glb("ignored", 0.25, 0.0, None, false)).unwrap();
    assert_eq!(d2.status(None, None), "unmeasured");
    fs::write(d2.src("far.glb"), glb("ignored", 0.0, 0.01, None, false)).unwrap();
    assert_eq!(d2.status(None, None), "unmeasured");
}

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

#[test]
fn validator_requires_all_proofs_tiers_and_flag_variants() {
    let d = Deps::new();
    let receipt = to_value(&d.check(None, None));
    assert_eq!(receipt.get("status").and_then(Value::as_str), Some("pass"));
    for kind in ["base_texture", "far_texture", "far_alpha"] {
        let mut broken = receipt.clone();
        val_arr_mut(&mut broken, &["records"])
            .retain(|r| r.get("kind").and_then(Value::as_str) != Some(kind));
        assert!(!dependency_problems_val(&broken).is_empty(), "{kind}");
    }
    let mut broken = receipt.clone();
    *val_at_mut(&mut broken, &["tiers"]) = jv(r#"["pc"]"#);
    assert!(!dependency_problems_val(&broken).is_empty());
    let mut broken = receipt.clone();
    val_arr_mut(&mut broken, &["records"]).remove(0);
    assert!(!dependency_problems_val(&broken).is_empty());

    let reference = d.no_lowres_reference();
    let mut extra = to_value(&d.check(Some(&reference), None));
    assert_eq!(extra.get("status").and_then(Value::as_str), Some("pass"));
    val_arr_mut(&mut extra, &["records"])
        .retain(|r| r.get("kind").and_then(Value::as_str) != Some("far_geometry"));
    assert!(!dependency_problems_val(&extra).is_empty());
}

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
