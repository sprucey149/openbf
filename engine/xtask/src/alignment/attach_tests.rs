//! Tests for attachment dependency identity checks and receipt validation.

use crate::alignment::attachment_check::{
    attachment_map_typed, AttachCache, AttachEntry, AttachmentReceipt, CategorySummary,
    LOAD_CONSUMERS, METHOD, REQUIRED_CATEGORIES,
};
use crate::alignment::attachment_validate::{attachment_problems_val, make_row_typed};
use crate::alignment::port_fixtures::TempDir;
use crate::alignment::terrain_deps::to_value;
use crate::json::Value;
use std::fs;
use std::path::{Path, PathBuf};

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

fn val_remove_key(obj: &mut Value, key: &str) {
    if let Value::Obj(entries) = obj {
        entries.retain(|(k, _)| k != key);
    }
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

fn receipt_val() -> Value {
    let rows: Vec<AttachEntry> = LOAD_CONSUMERS
        .iter()
        .map(|(category, consumer)| {
            let mut row = make_row_typed(
                category,
                "texture_load_candidates",
                Some("same"),
                Some("same"),
            );
            row.consumer = Some((*consumer).into());
            AttachEntry::Standard(row)
        })
        .collect();
    let categories = Value::Obj(
        REQUIRED_CATEGORIES
            .iter()
            .map(|c| {
                let loaded = LOAD_CONSUMERS.iter().any(|(k, _)| k == c);
                let counts = if loaded {
                    jv(r#"{"pass":1}"#)
                } else {
                    jv("{}")
                };
                (
                    (*c).to_string(),
                    to_value(&CategorySummary {
                        items: i64::from(loaded),
                        counts,
                        status: "pass".into(),
                    }),
                )
            })
            .collect(),
    );
    to_value(&AttachmentReceipt {
        method: METHOD.into(),
        complete: true,
        status: "pass".into(),
        categories,
        objects: rows,
        errors: Vec::new(),
        baseline: String::new(),
    })
}

fn unmeasured_and_valid(report: &AttachmentReceipt) {
    assert!(!report.complete);
    assert_eq!(report.status, "unmeasured");
    assert_eq!(
        attachment_problems_val(&to_value(report)),
        Vec::<String>::new()
    );
}

#[test]
fn glb_import_skip_and_blank_dangling_baseline() {
    let tmp = TempDir::new("att_import");
    let (a, b) = roots(&tmp.0, "opaque");
    assert!(attachment_map_typed(&a, &b, "map").complete);
    edit_document(&b.join("side_bf1/vehicles/all/models/model.glb"), |doc| {
        doc["images"] = serde_json::json!([{"bufferView":0,"mimeType":"image/png"}]);
    });
    unmeasured_and_valid(&attachment_map_typed(&a, &b, "map"));

    let tmp = TempDir::new("att_skip");
    let (a, b) = roots(&tmp.0, "opaque");
    assert!(attachment_map_typed(&a, &b, "map").complete);
    glb(
        &b.join("side_bf1/vehicles/all/models/model.glb"),
        &named(""),
    );
    unmeasured_and_valid(&attachment_map_typed(&a, &b, "map"));

    for name in ["", "noicon"] {
        let tmp = TempDir::new("att_blank");
        let (a, b) = roots(&tmp.0, name);
        let report = attachment_map_typed(&a, &b, "map");
        assert!(report.complete, "{name}");
        assert_eq!(report.status, "pass");
        assert_eq!(
            attachment_problems_val(&to_value(&report)),
            Vec::<String>::new()
        );
        let consumer = |cat: &str| {
            report
                .objects
                .iter()
                .rev()
                .find_map(|r| match r {
                    AttachEntry::Standard(row)
                        if row.name == "texture_load_candidates" && row.category == cat =>
                    {
                        row.consumer.clone()
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert!(consumer("soldier_feet").contains("white"));
        assert!(consumer("vehicles_hulls").contains("skips"));
    }
}

#[test]
fn load_candidates_include_all_dirs_tiers_and_registrations() {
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
            unmeasured_and_valid(&attachment_map_typed(&a, &b, "map"));
        }
    }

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
        assert!(!attachment_map_typed(&a, &b, "map").complete, "{relative}");
    }
}

fn holograms(root: &Path) -> Vec<crate::alignment::attachment_check::HologramRow> {
    AttachCache::default()
        .hologram_dependencies(root, "map", "bf1")
        .unwrap()
}

#[test]
fn hologram_inventory_and_map_local_turret_precedence() {
    let tmp = TempDir::new("att_holo");
    let dirs = [tmp.0.join("ref"), tmp.0.join("src")];
    for root in &dirs {
        let path = root.join("common_bf1/models/com_icon_alliance.glb");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        glb(&path, &Glb::default());
    }
    let a = holograms(&dirs[0]);
    let b = holograms(&dirs[1]);
    let key = |rows: &[crate::alignment::attachment_check::HologramRow]| -> Vec<(String, Option<String>, bool, String)> {
        rows.iter().map(|r| (r.name.clone(), r.sha256.clone(), r.missing, r.source.clone())).collect()
    };
    assert_eq!(key(&a), key(&b));
    assert!(a.iter().filter(|r| r.name != "alliance").all(|r| r.missing));
    glb(
        &dirs[1].join("common_bf1/models/com_icon_alliance.glb"),
        &Glb {
            last_y: 2.0,
            ..Glb::default()
        },
    );
    let changed = holograms(&dirs[1]);
    assert_ne!(a[0].sha256, changed[0].sha256);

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

#[test]
fn shape_identity_covers_vertices_joints_animation_and_alpha_textures() {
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

    let tmp = TempDir::new("att_alpha");
    let dirs = [tmp.0.join("a"), tmp.0.join("b")];
    for root in &dirs {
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
    let a = dirs[0].join("models/model.glb");
    let b = dirs[1].join("models/model.glb");
    assert_eq!(shape(&a), shape(&b));
    fs::write(dirs[1].join("textures/alpha.ktx2"), b"alpha-b").unwrap();
    assert_ne!(shape(&a), shape(&b));
}

#[test]
fn water_plane_residual_and_missing_side_directories() {
    let tmp = TempDir::new("att_water");
    glb(
        &tmp.0.join("water.glb"),
        &Glb {
            last_y: 4.0,
            ..Glb::default()
        },
    );
    let doc = jv(r#"{"water":{"glb":"water.glb","height":0}}"#);
    let (_signature, worst) = AttachCache::default().water(&tmp.0, &doc).unwrap();
    assert_eq!(worst, Some(4.0));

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
    let report = attachment_map_typed(root, root, "map");
    assert!(!report.complete);
    assert_eq!(report.status, "unmeasured");
    assert!(report
        .errors
        .iter()
        .any(|e| e == "soldier_feet: required side inventory missing"));
}

#[test]
fn validator_checks_categories_candidates_counts_and_unmeasured_bounds() {
    let mut value = receipt_val();
    assert_eq!(attachment_problems_val(&value), Vec::<String>::new());

    val_arr_mut(&mut value, &["objects"])
        .retain(|r| r.get("category").and_then(Value::as_str) != Some("vehicles_hulls"));
    *val_at_mut(&mut value, &["categories", "vehicles_hulls"]) =
        jv(r#"{"items":0,"counts":{},"status":"pass"}"#);
    assert!(attachment_problems_val(&value).contains(
        &"vehicles_hulls: required texture load candidates missing or invalid".to_string()
    ));

    let mut value = receipt_val();
    *val_at_mut(&mut value, &["method"]) =
        Value::Str("exhaustive_attachment_dependency_identity_v1".into());
    assert!(attachment_problems_val(&value)
        .contains(&"attachment method missing or unsupported".to_string()));

    let mut value = receipt_val();
    val_remove_key(val_at_mut(&mut value, &["categories"]), "water");
    assert!(attachment_problems_val(&value)
        .contains(&"attachment categories incomplete or unknown".to_string()));

    let mut value = receipt_val();
    *val_at_mut(&mut value, &["categories", "water", "items"]) = Value::Int(9);
    assert!(attachment_problems_val(&value)
        .contains(&"water: incomplete or inconsistent inventory".to_string()));

    let mut value = receipt_val();
    val_arr_mut(&mut value, &["objects"]).push(to_value(&make_row_typed(
        "vehicles_hulls",
        "hull",
        Some("a"),
        Some("b"),
    )));
    *val_at_mut(&mut value, &["complete"]) = Value::Bool(false);
    *val_at_mut(&mut value, &["status"]) = Value::Str("unmeasured".into());
    *val_at_mut(&mut value, &["categories", "vehicles_hulls"]) =
        jv(r#"{"items":2,"counts":{"pass":1,"unmeasured":1},"status":"unmeasured"}"#);
    assert_eq!(attachment_problems_val(&value), Vec::<String>::new());

    let mut wrong = value.clone();
    let objects = val_arr_mut(&mut wrong, &["objects"]);
    val_set(
        objects.last_mut().unwrap(),
        "residual_excess_bound_m",
        Value::Int(0),
    );
    assert!(attachment_problems_val(&wrong)
        .contains(&"unmeasured attachment claims a bound".to_string()));
}

// Restored from commit2_tests.rs (dropped in 057b4c46c).
#[test]
fn attachment_check_pass_and_water_offender() {
    use crate::alignment::port_fixtures::write_raw_glb;
    let tmp = TempDir::new("att_c2");
    let ref_root = tmp.0.join("ref");
    let src_root = tmp.0.join("src");
    for root in [&ref_root, &src_root] {
        for d in [
            "m1/textures",
            "common_bf1/models",
            "common_bf1/textures",
            "side_bf1/vehicles/rep/models",
            "side_bf1/soldiers",
            "classes",
        ] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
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
        write_raw_glb(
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
    let ok = attachment_map_typed(&ref_root, &src_root, "m1");
    assert_eq!(ok.status, "pass");
    assert!(attachment_problems_val(&to_value(&ok)).is_empty());

    // Lift one source water vertex off the reference plane: offender.
    write_raw_glb(
        &src_root.join("m1/water.glb"),
        &[[0.0, 2.05, 0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 1.0]],
        &[0, 1, 2],
        "water",
        "OPAQUE",
    );
    let bad = attachment_map_typed(&ref_root, &src_root, "m1");
    assert_eq!(bad.status, "offender");
    assert!(attachment_problems_val(&to_value(&bad)).is_empty());
}
