//! Unit tests for alignment/fingerprint.rs and alignment/known.rs.

use crate::alignment::fingerprint as fp;
use crate::alignment::known;
use crate::gameplay::table::presentation_hashes;
use crate::json::{self, Style, Value};
use mungefs::fnv1a_lowercase;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn write_glb(path: &Path, positions: &[[f32; 3]], sphere: Option<&[f32; 4]>, node: Option<Value>) {
    let mut data = Vec::new();
    for p in positions {
        for &c in p {
            data.extend_from_slice(&c.to_le_bytes());
        }
    }
    let indices: Vec<u32> = (0..positions.len() as u32).collect();
    let mut binary = data.clone();
    for &ix in &indices {
        binary.extend_from_slice(&ix.to_le_bytes());
    }
    let mut mesh = serde_json::json!({
        "primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]
    });
    if let Some(s) = sphere {
        mesh["extras"] = serde_json::json!({"sphere": [s[0], s[1], s[2], s[3]]});
    }
    let mut doc = serde_json::json!({
        "asset": {"version": "2.0"},
        "buffers": [{"byteLength": binary.len()}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": data.len()},
            {"buffer": 0, "byteOffset": data.len(), "byteLength": indices.len() * 4}
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": positions.len(), "type": "VEC3"},
            {"bufferView": 1, "componentType": 5125, "count": indices.len(), "type": "SCALAR"}
        ],
        "meshes": [mesh]
    });
    if let Some(n) = node {
        let nv: serde_json::Value =
            serde_json::from_str(&json::to_string(&n, Style::compact()).unwrap()).unwrap();
        doc["nodes"] = serde_json::Value::Array(vec![nv]);
    }
    let mut text = serde_json::to_vec(&doc).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut body = Vec::new();
    body.extend_from_slice(&(text.len() as u32).to_le_bytes());
    body.extend_from_slice(b"JSON");
    body.extend_from_slice(&text);
    body.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    body.extend_from_slice(b"BIN\0");
    body.extend_from_slice(&binary);
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((body.len() + 12) as u32).to_le_bytes());
    out.extend_from_slice(&body);
    fs::write(path, out).unwrap();
}

fn unit_tri() -> Vec<[f32; 3]> {
    vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
}

#[test]
fn glb_decodes_only_positions_and_indices() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("mesh.glb");
    let mut pts = unit_tri();
    write_glb(&path, &pts, None, None);
    let (pos, ix) = fp::glb_geometry(&path).unwrap();
    assert_eq!(pos, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    assert_eq!(ix, vec![0, 1, 2]);
    let before = fp::digest_sorted(&(pos, ix)).unwrap();
    pts[1][0] = 2.0;
    write_glb(&path, &pts, None, None);
    assert_ne!(
        fp::digest_sorted(&fp::glb_geometry(&path).unwrap()).unwrap(),
        before
    );
}

#[test]
fn playable_cells_crossing_edges_and_interpolation_corner() {
    let strip = vec![vec![(-1.0, 0.4), (2.0, 0.4), (2.0, 0.6), (-1.0, 0.6)]];
    assert!(fp::cell_in_play(&strip, 0.0, 0.0, 1.0, 1.0));
    assert!(!fp::intersects(
        (0.0, 0.0),
        (1.0, 0.0),
        (2.0, 0.0),
        (3.0, 0.0)
    ));

    let square = vec![vec![(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)]];
    assert!(fp::cell_in_play(&square, 0.0, 0.0, 1.0, 1.0));
    assert!(!fp::cell_in_play(&square, 2.0, 2.0, 3.0, 3.0));
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("t.glb");
    let mut pts: Vec<[f32; 3]> = (0..3)
        .flat_map(|z| (0..3).map(move |x| [x as f32, 0.0, z as f32]))
        .collect();
    write_glb(&path, &pts, None, None);
    let nodes: Vec<Value> = square[0]
        .iter()
        .map(|&(x, z)| {
            Value::Arr(vec![
                Value::Arr(vec![Value::Float(x), Value::Float(0.0), Value::Float(z)]),
                Value::Arr(vec![]),
            ])
        })
        .collect();
    let doc = Value::obj([
        ("terrain_glb", Value::Str("t.glb".into())),
        (
            "paths",
            Value::Arr(vec![Value::obj([
                ("name", Value::Str("boundary".into())),
                ("nodes", Value::Arr(nodes)),
            ])]),
        ),
    ]);
    let res = fp::terrain(&doc, dir.path()).unwrap();
    assert_eq!(res.playable.as_ref().unwrap().len(), 4);
    assert_eq!(res.boundary_paths, 1);
    pts[0][1] = 4.0;
    write_glb(&path, &pts, None, None);
    assert_ne!(
        fp::digest_sorted(&res.playable).unwrap(),
        fp::digest_sorted(&fp::terrain(&doc, dir.path()).unwrap().playable).unwrap()
    );
    pts[0][1] = 0.0;
    *pts.last_mut().unwrap() = [2.0, 7.0, 2.0];
    write_glb(&path, &pts, None, None);
    let after = fp::terrain(&doc, dir.path()).unwrap();
    assert_eq!(
        fp::digest_sorted(&res.playable).unwrap(),
        fp::digest_sorted(&after.playable).unwrap()
    );
    assert_ne!(
        fp::digest_sorted(&res.grid).unwrap(),
        fp::digest_sorted(&after.grid).unwrap()
    );
}

#[test]
fn canonical_query_window_keeps_render_extent_out_of_playable_hash() {
    let mk_pts = |n: i32| -> Vec<[f32; 3]> {
        (0..n)
            .flat_map(|z| {
                (0..n).map(move |x| {
                    let dx = x - n / 2;
                    let dz = z - n / 2 + 1;
                    [dx as f32, (dx * dx + dz) as f32, dz as f32]
                })
            })
            .collect()
    };
    let dir = TempDir::new().unwrap();
    write_glb(&dir.path().join("ps2.glb"), &mk_pts(4), None, None);
    write_glb(&dir.path().join("pc.glb"), &mk_pts(8), None, None);
    let a = fp::terrain(
        &Value::obj([("terrain_glb", Value::Str("ps2.glb".into()))]),
        dir.path(),
    )
    .unwrap();
    let b = fp::terrain(
        &Value::obj([
            ("terrain_glb", Value::Str("pc.glb".into())),
            ("terrain_query_size", Value::Int(4)),
        ]),
        dir.path(),
    )
    .unwrap();
    assert_eq!(a.playable, b.playable);
    assert_ne!(
        fp::digest_sorted(&a.grid).unwrap(),
        fp::digest_sorted(&b.grid).unwrap()
    );
    for bad in [
        Value::Int(1),
        Value::Int(3),
        Value::Int(9),
        Value::Float(4.5),
        Value::Float(f64::INFINITY),
        Value::Float(f64::NAN),
    ] {
        let d = Value::obj([
            ("terrain_glb", Value::Str("pc.glb".into())),
            ("terrain_query_size", bad),
        ]);
        assert!(fp::terrain(&d, dir.path()).is_err());
    }
}

#[test]
fn nav_sidecars_are_required_and_hashed() {
    let dir = TempDir::new().unwrap();
    let doc =
        Value::parse(r#"{"nav":{"plan":{"routes":"route.bin","plnp":{"records":"patch.bin"}}}}"#)
            .unwrap();
    let err = fp::world(&doc, dir.path()).unwrap_err().to_string();
    assert!(err.contains("required gameplay input missing"), "{err}");
    fs::write(dir.path().join("route.bin"), b"route-a").unwrap();
    fs::write(dir.path().join("patch.bin"), b"patch-a").unwrap();
    let before = fp::digest_val(&fp::world(&doc, dir.path()).unwrap()).unwrap();
    fs::write(dir.path().join("route.bin"), b"route-b").unwrap();
    assert_ne!(
        before,
        fp::digest_val(&fp::world(&doc, dir.path()).unwrap()).unwrap()
    );
}

#[test]
fn presentation_values_are_excluded_but_setter_presence_remains() {
    let dir = TempDir::new().unwrap();
    let pkey = *presentation_hashes().iter().next().unwrap();
    let cls_path = dir.path().join("classes.ron");
    let hash_with = |body: &str| {
        fs::write(&cls_path, body).unwrap();
        fp::digest_val(&fp::class_defs(&cls_path).unwrap()).unwrap()
    };
    let c0 = hash_with(&format!(
        r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "10"), ({pkey}, "sound_a")])]"#
    ));
    assert_eq!(
        c0,
        hash_with(&format!(
            r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "10"), ({pkey}, "sound_b")])]"#
        ))
    );
    assert_ne!(
        c0,
        hash_with(&format!(
            r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "20"), ({pkey}, "sound_b")])]"#
        ))
    );
    assert_ne!(
        c0,
        hash_with(r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "10")])]"#)
    );
}

#[test]
fn station_blast_sphere_saber_poses_and_missing_inputs() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join("models")).unwrap();
    let st = dir.path().join("models/station.glb");
    let tri = unit_tri();
    let gdoc = Value::parse(r#"{"geometries":[{"name":"station","model":"station"}]}"#).unwrap();
    let node0 = Value::parse(r#"{"name":"bone_root","translation":[0.0,0.0,0.0]}"#).unwrap();
    let node1 = Value::parse(r#"{"name":"bone_root","translation":[0.0,1.0,0.0]}"#).unwrap();
    write_glb(&st, &tri, Some(&[0.0, 0.0, 0.0, 1.0]), Some(node0));
    let s0 = fp::digest_val(&fp::model_spheres(&gdoc, dir.path()).unwrap()).unwrap();
    let p0 = fp::pose_hash(&st).unwrap();
    write_glb(&st, &tri, Some(&[0.0, 0.0, 0.0, 20.0]), Some(node1.clone()));
    assert_ne!(
        s0,
        fp::digest_val(&fp::model_spheres(&gdoc, dir.path()).unwrap()).unwrap()
    );
    let p1 = fp::pose_hash(&st).unwrap();
    assert_ne!(p0, p1);
    let mut tri2 = tri.clone();
    tri2.extend_from_slice(&tri);
    write_glb(&st, &tri2, Some(&[0.0, 0.0, 0.0, 20.0]), Some(node1));
    assert_eq!(p1, fp::pose_hash(&st).unwrap());

    // Missing heroes.ron is explicit
    let dir2 = TempDir::new().unwrap();
    let (data, missing) = fp::saber_inputs(dir2.path()).unwrap();
    assert!(data.is_empty());
    assert_eq!(missing, vec!["side_bf2/heroes.ron".to_string()]);

    // Missing combo and weapon nodes are required
    let side = dir2.path().join("side_bf2");
    fs::create_dir_all(side.join("soldiers")).unwrap();
    fs::create_dir_all(dir2.path().join("classes")).unwrap();
    fs::write(
        side.join("heroes.ron"),
        r#"(heroes: [(class: "luke", geometry: "luke", side: "all")], weapons: ["saber"])"#,
    )
    .unwrap();
    fs::write(
        dir2.path().join("classes/bf2_all.ron"),
        format!(
            r#"[(name: "luke", base: "soldier", props: [({}, "saber")]), (name: "saber", base: "melee", props: [({}, "human saber combo")])]"#,
            fnv1a_lowercase("WeaponName"),
            fnv1a_lowercase("ComboAnimationBank")
        ),
    )
    .unwrap();
    write_glb(&side.join("soldiers/luke.glb"), &tri, None, None);
    fs::write(side.join("soldiers/luke.sets.ron"), "[]").unwrap();
    fs::write(side.join("soldiers/luke.motion.ron"), "[]").unwrap();
    let (_, miss2) = fp::saber_inputs(dir2.path()).unwrap();
    assert!(miss2.contains(&"side_bf2/soldiers/luke.combos.ron".to_string()));
    assert!(miss2.contains(&"side_bf2/weapons/saber.nodes.ron".to_string()));
}

#[test]
fn collision_resource_order_is_lookup_only_but_body_order_matters() {
    let dir = TempDir::new().unwrap();
    let a =
        Value::parse(r#"{"geometry":"a","prims":[{"name":"first"},{"name":"second"}]}"#).unwrap();
    let z = Value::parse(r#"{"geometry":"z","prims":[]}"#).unwrap();
    let a_rev =
        Value::parse(r#"{"geometry":"a","prims":[{"name":"second"},{"name":"first"}]}"#).unwrap();
    let hash_coll = |items: Vec<Value>| {
        let doc = Value::obj([("collision", Value::Arr(items))]);
        fp::digest_val(&fp::collisions(&doc, dir.path()).unwrap()).unwrap()
    };
    let c_za = hash_coll(vec![z.clone(), a.clone()]);
    assert_eq!(c_za, hash_coll(vec![a, z.clone()]));
    assert_ne!(c_za, hash_coll(vec![a_rev, z]));
}

#[test]
fn alignment_known_toml_loads_all_entries() {
    let rows = known::load_known_rows(&known::default_known_path()).unwrap();
    assert_eq!(rows.len(), 58);
    assert_eq!(rows[0].map, "bf2_tat3");
    assert_eq!(rows.last().unwrap().geometry, "water_sheet");
    let nulls = rows
        .iter()
        .filter(|r| r.prior_extra_m == Some(None))
        .count();
    assert_eq!(nulls, 11);
}
