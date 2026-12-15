//! Ports of scripts/tests/test_render_attachment_check.py, one test per Python case.

use crate::alignment::attachment_check::{
    attachment_map, AttachCache, LOAD_CONSUMERS, METHOD, REQUIRED_CATEGORIES,
};
use crate::alignment::attachment_validate::{attachment_problems, make_row};
use crate::alignment::port_fixtures::{arr_mut, at_mut, pj, remove_key, s, TempDir};
use crate::version::py_json::PyJson;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default, Clone)]
struct Glb {
    last_y: f32,
    joint: u8,
    animated_x: f32,
    animation_name: Option<&'static str>,
    alpha: bool,
    material_name: Option<&'static str>,
}

fn glb_doc(g: &Glb) -> (serde_json::Value, Vec<u8>) {
    let positions = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, g.last_y, 1.0]];
    let mut binary: Vec<u8> = positions
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    binary.extend([g.joint, 0, 0, 0].repeat(3));
    for i in [0u32, 1, 2] {
        binary.extend(i.to_le_bytes());
    }
    for v in [g.animated_x, 0.0, 0.0] {
        binary.extend(v.to_le_bytes());
    }
    let views: Vec<_> = [(0, 36), (36, 12), (48, 12), (60, 12)]
        .iter()
        .map(|(at, size)| serde_json::json!({"buffer":0,"byteOffset":at,"byteLength":size}))
        .collect();
    let accessors: Vec<_> = [(0, 5126, "VEC3", 3), (1, 5121, "VEC4", 3), (2, 5125, "SCALAR", 3), (3, 5126, "VEC3", 1)]
        .iter()
        .map(|(view, comp, kind, count)| serde_json::json!({"bufferView":view,"componentType":comp,"type":kind,"count":count}))
        .collect();
    let mut doc = serde_json::json!({"asset":{"version":"2.0"},"buffers":[{"byteLength":binary.len()}],
        "bufferViews":views,"accessors":accessors,
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1},"indices":2}]}],
        "animations":[{"name":g.animation_name.unwrap_or("idle"),"channels":[],"samplers":[{"input":2,"output":3}]}]});
    if g.alpha || g.material_name.is_some() {
        let name = if g.alpha {
            "alpha"
        } else {
            g.material_name.unwrap()
        };
        let mode = if g.alpha { "MASK" } else { "OPAQUE" };
        doc["materials"] = serde_json::json!([{"name":name,"alphaMode":mode}]);
        doc["meshes"][0]["primitives"][0]["material"] = serde_json::json!(0);
    }
    (doc, binary)
}

fn pack(doc: &serde_json::Value, mut binary: Vec<u8>) -> Vec<u8> {
    let mut header = serde_json::to_vec(doc).unwrap();
    while !header.len().is_multiple_of(4) {
        header.push(b' ');
    }
    while !binary.len().is_multiple_of(4) {
        binary.push(0);
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((28 + header.len() + binary.len()) as u32).to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&header);
    out.extend((binary.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(binary);
    out
}

fn glb(path: &Path, g: &Glb) {
    let (doc, binary) = glb_doc(g);
    fs::write(path, pack(&doc, binary)).unwrap();
}

fn named(material: &'static str) -> Glb {
    Glb {
        material_name: Some(material),
        ..Glb::default()
    }
}

fn roots(folder: &Path, material: &'static str) -> (PathBuf, PathBuf) {
    let values = [folder.join("ref"), folder.join("src")];
    for root in &values {
        for name in [
            "map",
            "common_bf1",
            "side_bf1/soldiers",
            "side_bf1/vehicles/all/models",
        ] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(
            root.join("map/manifest.ron"),
            r#"(source_game:"bf1",classes:[],instances:[],textures:[])"#,
        )
        .unwrap();
        fs::write(
            root.join("common_bf1/common.ron"),
            "(classes:[],textures:[])",
        )
        .unwrap();
        fs::write(
            root.join("side_bf1/vehicles/all/vehicles.ron"),
            "(textures:[])",
        )
        .unwrap();
        glb(
            &root.join("side_bf1/vehicles/all/models/model.glb"),
            &named(material),
        );
        glb(&root.join("side_bf1/soldiers/body.glb"), &named("skin"));
    }
    let [a, b] = values;
    (a, b)
}

/// Rewrites the GLB JSON chunk, keeping the binary tail.
fn edit_document(path: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let raw = fs::read(path).unwrap();
    let length = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
    let mut doc: serde_json::Value = serde_json::from_slice(&raw[20..20 + length]).unwrap();
    edit(&mut doc);
    let mut header = serde_json::to_vec(&doc).unwrap();
    while !header.len().is_multiple_of(4) {
        header.push(b' ');
    }
    let tail = &raw[20 + length..];
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + header.len() + tail.len()) as u32).to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&header);
    out.extend(tail);
    fs::write(path, out).unwrap();
}

fn complete(v: &PyJson) -> bool {
    v.get("complete").and_then(PyJson::as_bool) == Some(true)
}

fn receipt() -> PyJson {
    let rows: Vec<PyJson> = LOAD_CONSUMERS
        .iter()
        .map(|(category, consumer)| {
            let mut row = make_row(
                category,
                "texture_load_candidates",
                Some("same"),
                Some("same"),
            );
            row.set("consumer", PyJson::Str((*consumer).into()));
            row
        })
        .collect();
    let categories = PyJson::ObjOrd(
        REQUIRED_CATEGORIES
            .iter()
            .map(|c| {
                let loaded = LOAD_CONSUMERS.iter().any(|(k, _)| k == c);
                let counts = if loaded {
                    pj(r#"{"pass":1}"#)
                } else {
                    pj("{}")
                };
                (
                    (*c).to_string(),
                    PyJson::obj_ord([
                        ("items", PyJson::Int(i64::from(loaded))),
                        ("counts", counts),
                        ("status", PyJson::Str("pass".into())),
                    ]),
                )
            })
            .collect(),
    );
    PyJson::obj_ord([
        ("method", PyJson::Str(METHOD.into())),
        ("complete", PyJson::Bool(true)),
        ("status", PyJson::Str("pass".into())),
        ("categories", categories),
        ("objects", PyJson::Arr(rows)),
        ("errors", PyJson::Arr(Vec::new())),
    ])
}

fn unmeasured_and_valid(report: &PyJson) {
    assert!(!complete(report));
    assert_eq!(s(report, "status"), "unmeasured");
    assert_eq!(attachment_problems(report), Vec::<String>::new());
}

// test_ignored_glb_import_input_cannot_keep_zero_increase_identity
#[test]
fn ignored_glb_import_input_cannot_keep_zero_increase_identity() {
    let tmp = TempDir::new("att_import");
    let (a, b) = roots(&tmp.0, "opaque");
    assert!(complete(&attachment_map(&a, &b, "map")));
    // gltf::import_slice decodes declared images even when unused by
    // materials. These are vertex bytes, not a PNG; Rust refuses it.
    edit_document(&b.join("side_bf1/vehicles/all/models/model.glb"), |doc| {
        doc["images"] = serde_json::json!([{"bufferView":0,"mimeType":"image/png"}]);
    });
    unmeasured_and_valid(&attachment_map(&a, &b, "map"));
}

// test_opaque_name_that_changes_vehicle_draw_to_skip_is_not_identity
#[test]
fn opaque_name_that_changes_vehicle_draw_to_skip_is_not_identity() {
    let tmp = TempDir::new("att_skip");
    let (a, b) = roots(&tmp.0, "opaque");
    assert!(complete(&attachment_map(&a, &b, "map")));
    glb(
        &b.join("side_bf1/vehicles/all/models/model.glb"),
        &named(""),
    );
    unmeasured_and_valid(&attachment_map(&a, &b, "map"));
}

// test_same_blank_or_dangling_name_is_a_native_baseline
#[test]
fn same_blank_or_dangling_name_is_a_native_baseline() {
    for name in ["", "noicon"] {
        let tmp = TempDir::new("att_blank");
        let (a, b) = roots(&tmp.0, name);
        let report = attachment_map(&a, &b, "map");
        assert!(complete(&report), "{name}");
        assert_eq!(s(&report, "status"), "pass");
        assert_eq!(attachment_problems(&report), Vec::<String>::new());
        let objects = report.get("objects").and_then(PyJson::as_arr).unwrap();
        let consumer = |cat: &str| {
            objects
                .iter()
                .rev()
                .find(|r| s(r, "name") == "texture_load_candidates" && s(r, "category") == cat)
                .map(|r| s(r, "consumer"))
                .unwrap()
        };
        assert!(consumer("soldier_feet").contains("white"));
        assert!(consumer("vehicles_hulls").contains("skips"));
    }
}

// test_opaque_load_candidates_include_map_common_other_side_and_both_tiers
#[test]
fn opaque_load_candidates_include_map_common_other_side_and_both_tiers() {
    for directory in [
        "map",
        "common_bf1",
        "side_bf1/vehicles/all",
        "side_bf1/vehicles/other",
    ] {
        for suffix in [".ktx2", ".tier2.ktx2", ".dtl.ktx2"] {
            let tmp = TempDir::new("att_tiers");
            let (a, b) = roots(&tmp.0, "noicon");
            if directory.ends_with("other") {
                for root in [&a, &b] {
                    fs::create_dir_all(root.join(directory)).unwrap();
                    fs::write(
                        root.join(directory).join("vehicles.ron"),
                        r#"(textures:["noicon"])"#,
                    )
                    .unwrap();
                }
            }
            let path = b
                .join(directory)
                .join("textures")
                .join(format!("noicon{suffix}"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                &path,
                b"changed load input, not an image validity assertion",
            )
            .unwrap();
            unmeasured_and_valid(&attachment_map(&a, &b, "map"));
        }
    }
}

// test_file_registration_changes_load_without_changing_file_bytes
#[test]
fn file_registration_changes_load_without_changing_file_bytes() {
    for relative in [
        "map/manifest.ron",
        "common_bf1/common.ron",
        "side_bf1/vehicles/all/vehicles.ron",
    ] {
        let tmp = TempDir::new("att_reg");
        let (a, b) = roots(&tmp.0, "noicon");
        let path = b.join(relative);
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("textures:[]", r#"textures:["noicon"]"#);
        fs::write(&path, text).unwrap();
        assert!(!complete(&attachment_map(&a, &b, "map")), "{relative}");
    }
}

// test_validator_cannot_strip_candidate_rows_and_recount
#[test]
fn validator_cannot_strip_candidate_rows_and_recount() {
    let mut value = receipt();
    arr_mut(&mut value, &["objects"]).retain(|r| s(r, "category") != "vehicles_hulls");
    *at_mut(&mut value, &["categories", "vehicles_hulls"]) =
        pj(r#"{"items":0,"counts":{},"status":"pass"}"#);
    assert!(attachment_problems(&value).contains(
        &"vehicles_hulls: required texture load candidates missing or invalid".to_string()
    ));
    let mut value = receipt();
    *at_mut(&mut value, &["method"]) =
        PyJson::Str("exhaustive_attachment_dependency_identity_v1".into());
    assert!(attachment_problems(&value)
        .contains(&"attachment method missing or unsupported".to_string()));
}

fn holograms(root: &Path) -> Vec<crate::alignment::attachment_check::HologramRow> {
    AttachCache::default()
        .hologram_dependencies(root, "map", "bf1")
        .unwrap()
}

// test_direct_hologram_load_cannot_escape_class_geometry_inventory
#[test]
fn direct_hologram_load_cannot_escape_class_geometry_inventory() {
    let tmp = TempDir::new("att_holo");
    let roots = [tmp.0.join("ref"), tmp.0.join("src")];
    for root in &roots {
        let path = root.join("common_bf1/models/com_icon_alliance.glb");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        glb(&path, &Glb::default());
    }
    let a = holograms(&roots[0]);
    let b = holograms(&roots[1]);
    let key = |rows: &[crate::alignment::attachment_check::HologramRow]| -> Vec<(String, Option<String>, bool, String)> {
        rows.iter().map(|r| (r.name.clone(), r.sha256.clone(), r.missing, r.source.clone())).collect()
    };
    assert_eq!(key(&a), key(&b));
    assert!(a.iter().filter(|r| r.name != "alliance").all(|r| r.missing));
    glb(
        &roots[1].join("common_bf1/models/com_icon_alliance.glb"),
        &Glb {
            last_y: 2.0,
            ..Glb::default()
        },
    );
    let changed = holograms(&roots[1]);
    assert_ne!(a[0].sha256, changed[0].sha256);
}

// test_hologram_turret_prefers_map_local_model
#[test]
fn hologram_turret_prefers_map_local_model() {
    let tmp = TempDir::new("att_turret");
    let root = &tmp.0;
    let common = root.join("common_bf1/models/com_icon_turret.glb");
    let local = root.join("map/models/com_icon_turret.glb");
    fs::create_dir_all(common.parent().unwrap()).unwrap();
    fs::create_dir_all(local.parent().unwrap()).unwrap();
    glb(&common, &Glb::default());
    glb(
        &local,
        &Glb {
            last_y: 2.0,
            ..Glb::default()
        },
    );
    let rows = holograms(root);
    assert_eq!(rows.last().unwrap().source, "map");
    let before = rows.last().unwrap().sha256.clone();
    fs::remove_file(&common).unwrap();
    assert_eq!(holograms(root).last().unwrap().sha256, before);
}

fn shape(path: &Path) -> String {
    AttachCache::default().shape(path).unwrap()
}

// test_identity_includes_all_vertices_joints_and_animation_keys
#[test]
fn identity_includes_all_vertices_joints_and_animation_keys() {
    let tmp = TempDir::new("att_shape");
    let base = tmp.0.join("base.glb");
    let other = tmp.0.join("other.glb");
    glb(&base, &Glb::default());
    let changes = [
        (Glb::default(), false),
        (
            Glb {
                last_y: 9.0,
                ..Glb::default()
            },
            true,
        ),
        (
            Glb {
                joint: 1,
                ..Glb::default()
            },
            true,
        ),
        (
            Glb {
                animated_x: 3.0,
                ..Glb::default()
            },
            true,
        ),
        (
            Glb {
                animation_name: Some("walk"),
                ..Glb::default()
            },
            true,
        ),
    ];
    for (n, (change, differs)) in changes.iter().enumerate() {
        glb(&other, change);
        assert_eq!(shape(&base) == shape(&other), !differs, "change {n}");
    }
}

// test_alpha_shape_identity_includes_texture_and_invalidates_edits
#[test]
fn alpha_shape_identity_includes_texture_and_invalidates_edits() {
    let tmp = TempDir::new("att_alpha");
    let roots = [tmp.0.join("a"), tmp.0.join("b")];
    for root in &roots {
        fs::create_dir_all(root.join("models")).unwrap();
        fs::create_dir_all(root.join("textures")).unwrap();
        glb(
            &root.join("models/model.glb"),
            &Glb {
                alpha: true,
                ..Glb::default()
            },
        );
        fs::write(root.join("textures/alpha.ktx2"), b"alpha-a").unwrap();
    }
    let a = roots[0].join("models/model.glb");
    let b = roots[1].join("models/model.glb");
    assert_eq!(shape(&a), shape(&b));
    fs::write(roots[1].join("textures/alpha.ktx2"), b"alpha-b").unwrap();
    assert_ne!(shape(&a), shape(&b));
}

// test_water_plane_measures_last_vertex
#[test]
fn water_plane_measures_last_vertex() {
    let tmp = TempDir::new("att_water");
    glb(
        &tmp.0.join("water.glb"),
        &Glb {
            last_y: 4.0,
            ..Glb::default()
        },
    );
    let doc = pj(r#"{"water":{"glb":"water.glb","height":0}}"#);
    let (_signature, worst) = AttachCache::default().water(&tmp.0, &doc).unwrap();
    assert_eq!(worst, Some(4.0));
}

// test_missing_dynamic_directories_are_not_an_empty_pass
#[test]
fn missing_dynamic_directories_are_not_an_empty_pass() {
    let tmp = TempDir::new("att_dirs");
    let root = &tmp.0;
    fs::create_dir_all(root.join("map")).unwrap();
    fs::create_dir_all(root.join("common_bf1")).unwrap();
    fs::write(
        root.join("map/manifest.ron"),
        r#"(source_game:"bf1",classes:[],instances:[])"#,
    )
    .unwrap();
    fs::write(root.join("common_bf1/common.ron"), "(classes:[])").unwrap();
    let report = attachment_map(root, root, "map");
    assert!(!complete(&report));
    assert_eq!(s(&report, "status"), "unmeasured");
    let errors = report.get("errors").and_then(PyJson::as_arr).unwrap();
    assert!(errors
        .iter()
        .any(|e| e.as_str() == Some("soldier_feet: required side inventory missing")));
}

// test_validator_requires_every_category_and_consistent_counts
#[test]
fn validator_requires_every_category_and_consistent_counts() {
    let mut value = receipt();
    assert_eq!(attachment_problems(&value), Vec::<String>::new());
    remove_key(at_mut(&mut value, &["categories"]), "water");
    assert!(attachment_problems(&value)
        .contains(&"attachment categories incomplete or unknown".to_string()));
    let mut value = receipt();
    *at_mut(&mut value, &["categories", "water", "items"]) = PyJson::Int(9);
    assert!(attachment_problems(&value)
        .contains(&"water: incomplete or inconsistent inventory".to_string()));
}

// test_shape_difference_is_structurally_valid_but_not_a_proof
#[test]
fn shape_difference_is_structurally_valid_but_not_a_proof() {
    let mut value = receipt();
    arr_mut(&mut value, &["objects"]).push(make_row(
        "vehicles_hulls",
        "hull",
        Some("a"),
        Some("b"),
    ));
    *at_mut(&mut value, &["complete"]) = PyJson::Bool(false);
    *at_mut(&mut value, &["status"]) = PyJson::Str("unmeasured".into());
    *at_mut(&mut value, &["categories", "vehicles_hulls"]) =
        pj(r#"{"items":2,"counts":{"pass":1,"unmeasured":1},"status":"unmeasured"}"#);
    assert_eq!(attachment_problems(&value), Vec::<String>::new());
    let mut wrong = value.clone();
    let objects = arr_mut(&mut wrong, &["objects"]);
    objects
        .last_mut()
        .unwrap()
        .set("residual_excess_bound_m", PyJson::Int(0));
    assert!(
        attachment_problems(&wrong).contains(&"unmeasured attachment claims a bound".to_string())
    );
}
