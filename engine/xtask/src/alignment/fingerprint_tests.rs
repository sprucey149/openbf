//! Ports of scripts/tests/test_world_fingerprint.py (one test per Python case)
//! plus a load check of engine/xtask/data/alignment_known.toml.

use crate::alignment::fingerprint as fp;
use crate::alignment::known;
use crate::gameplay::table::presentation_hashes;
use crate::version::py_json::PyJson;
use mungefs::fnv1a_lowercase;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn write_glb(path: &Path, positions: &[[f32; 3]], sphere: Option<&[f32; 4]>, node: Option<PyJson>) {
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
        let nv: serde_json::Value = serde_json::from_str(&n.dumps_compact().unwrap()).unwrap();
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

// test_glb_decodes_only_positions_and_indices
#[test]
fn glb_decodes_only_positions_and_indices() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("mesh.glb");
    let mut pts = vec![[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    write_glb(&path, &pts, None, None);
    let (pos, ix) = fp::glb_geometry(&path).unwrap();
    assert_eq!(pos, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    assert_eq!(ix, vec![0, 1, 2]);
    let to_j = |(p, i): (Vec<[f64; 3]>, Vec<u32>)| {
        PyJson::Arr(vec![
            PyJson::Arr(
                p.into_iter()
                    .map(|v| PyJson::Arr(v.into_iter().map(PyJson::Float).collect()))
                    .collect(),
            ),
            PyJson::Arr(i.into_iter().map(|x| PyJson::Int(i64::from(x))).collect()),
        ])
    };
    let before = fp::digest(&to_j((pos, ix))).unwrap();
    pts[1][0] = 2.0;
    write_glb(&path, &pts, None, None);
    assert_ne!(
        fp::digest(&to_j(fp::glb_geometry(&path).unwrap())).unwrap(),
        before
    );
}

// test_playable_cells_include_outside_interpolation_corner
#[test]
fn playable_cells_include_outside_interpolation_corner() {
    let square = vec![vec![(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)]];
    assert!(fp::cell_in_play(&square, 0.0, 0.0, 1.0, 1.0));
    assert!(!fp::cell_in_play(&square, 2.0, 2.0, 3.0, 3.0));
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("t.glb");
    let mut pts: Vec<[f32; 3]> = (0..3)
        .flat_map(|z| (0..3).map(move |x| [x as f32, 0.0, z as f32]))
        .collect();
    write_glb(&path, &pts, None, None);
    let nodes: Vec<PyJson> = square[0]
        .iter()
        .map(|&(x, z)| {
            PyJson::Arr(vec![
                PyJson::Arr(vec![PyJson::Float(x), PyJson::Float(0.0), PyJson::Float(z)]),
                PyJson::Arr(vec![]),
            ])
        })
        .collect();
    let doc = PyJson::obj([
        ("terrain_glb", PyJson::Str("t.glb".into())),
        (
            "paths",
            PyJson::Arr(vec![PyJson::obj([
                ("name", PyJson::Str("boundary".into())),
                ("nodes", PyJson::Arr(nodes)),
            ])]),
        ),
    ]);
    let res = fp::terrain(&doc, dir.path()).unwrap();
    assert_eq!(res.playable.as_arr().unwrap().len(), 4);
    assert_eq!(res.counts["boundary_paths"], PyJson::Int(1));
    pts[0][1] = 4.0;
    write_glb(&path, &pts, None, None);
    assert_ne!(
        fp::digest(&res.playable).unwrap(),
        fp::digest(&fp::terrain(&doc, dir.path()).unwrap().playable).unwrap()
    );
    pts[0][1] = 0.0;
    *pts.last_mut().unwrap() = [2.0, 7.0, 2.0];
    write_glb(&path, &pts, None, None);
    let after = fp::terrain(&doc, dir.path()).unwrap();
    assert_eq!(
        fp::digest(&res.playable).unwrap(),
        fp::digest(&after.playable).unwrap()
    );
    assert_ne!(
        fp::digest(&res.grid).unwrap(),
        fp::digest(&after.grid).unwrap()
    );
}

// test_canonical_query_window_keeps_render_extent_out_of_playable_hash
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
        &PyJson::obj([("terrain_glb", PyJson::Str("ps2.glb".into()))]),
        dir.path(),
    )
    .unwrap();
    let b = fp::terrain(
        &PyJson::obj([
            ("terrain_glb", PyJson::Str("pc.glb".into())),
            ("terrain_query_size", PyJson::Int(4)),
        ]),
        dir.path(),
    )
    .unwrap();
    assert_eq!(a.playable, b.playable);
    assert_ne!(fp::digest(&a.grid).unwrap(), fp::digest(&b.grid).unwrap());
    for bad in [
        PyJson::Int(1),
        PyJson::Int(3),
        PyJson::Int(9),
        PyJson::Float(4.5),
        PyJson::Float(f64::INFINITY),
        PyJson::Float(f64::NAN),
    ] {
        let d = PyJson::obj([
            ("terrain_glb", PyJson::Str("pc.glb".into())),
            ("terrain_query_size", bad),
        ]);
        assert!(fp::terrain(&d, dir.path()).is_err());
    }
}

// test_nav_sidecars_are_required_and_hashed
#[test]
fn nav_sidecars_are_required_and_hashed() {
    let dir = TempDir::new().unwrap();
    let doc = PyJson::obj([(
        "nav",
        PyJson::obj([(
            "plan",
            PyJson::obj([
                ("routes", PyJson::Str("route.bin".into())),
                (
                    "plnp",
                    PyJson::obj([("records", PyJson::Str("patch.bin".into()))]),
                ),
            ]),
        )]),
    )]);
    let err = fp::world(&doc, dir.path()).unwrap_err().to_string();
    assert!(err.contains("required gameplay input missing"), "{err}");
    fs::write(dir.path().join("route.bin"), b"route-a").unwrap();
    fs::write(dir.path().join("patch.bin"), b"patch-a").unwrap();
    let before = fp::digest(&fp::world(&doc, dir.path()).unwrap()).unwrap();
    fs::write(dir.path().join("route.bin"), b"route-b").unwrap();
    assert_ne!(
        before,
        fp::digest(&fp::world(&doc, dir.path()).unwrap()).unwrap()
    );
}

// test_presentation_values_are_excluded_but_setter_presence_remains
#[test]
fn presentation_values_are_excluded_but_setter_presence_remains() {
    let dir = TempDir::new().unwrap();
    let pkey = *presentation_hashes().iter().next().unwrap();
    let cls_path = dir.path().join("classes.ron");
    fs::write(
        &cls_path,
        format!(r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "10"), ({pkey}, "sound_a")])]"#),
    )
    .unwrap();
    let c0 = fp::digest(&fp::class_defs(&cls_path).unwrap()).unwrap();
    fs::write(
        &cls_path,
        format!(r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "10"), ({pkey}, "sound_b")])]"#),
    )
    .unwrap();
    assert_eq!(c0, fp::digest(&fp::class_defs(&cls_path).unwrap()).unwrap());
    fs::write(
        &cls_path,
        format!(r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "20"), ({pkey}, "sound_b")])]"#),
    )
    .unwrap();
    assert_ne!(c0, fp::digest(&fp::class_defs(&cls_path).unwrap()).unwrap());
    fs::write(
        &cls_path,
        r#"[(name: "a", kind: "entc", base: "soldier", props: [(2822513700, "10")])]"#,
    )
    .unwrap();
    assert_ne!(c0, fp::digest(&fp::class_defs(&cls_path).unwrap()).unwrap());
}

// test_station_blast_sphere_and_saber_poses_change_identity
#[test]
fn station_blast_sphere_and_saber_poses_change_identity() {
    let dir = TempDir::new().unwrap();
    fs::create_dir_all(dir.path().join("models")).unwrap();
    let st = dir.path().join("models/station.glb");
    let tri = vec![[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let gdoc = PyJson::obj([(
        "geometries",
        PyJson::Arr(vec![PyJson::obj([
            ("name", PyJson::Str("station".into())),
            ("model", PyJson::Str("station".into())),
        ])]),
    )]);
    let node0 = PyJson::obj([
        ("name", PyJson::Str("bone_root".into())),
        ("translation", PyJson::Arr(vec![PyJson::Float(0.0); 3])),
    ]);
    let node1 = PyJson::obj([
        ("name", PyJson::Str("bone_root".into())),
        (
            "translation",
            PyJson::Arr(vec![
                PyJson::Float(0.0),
                PyJson::Float(1.0),
                PyJson::Float(0.0),
            ]),
        ),
    ]);
    write_glb(&st, &tri, Some(&[0.0, 0.0, 0.0, 1.0]), Some(node0));
    let s0 = fp::digest(&fp::model_spheres(&gdoc, dir.path()).unwrap()).unwrap();
    let p0 = fp::pose_hash(&st).unwrap();
    write_glb(&st, &tri, Some(&[0.0, 0.0, 0.0, 20.0]), Some(node1.clone()));
    assert_ne!(
        s0,
        fp::digest(&fp::model_spheres(&gdoc, dir.path()).unwrap()).unwrap()
    );
    let p1 = fp::pose_hash(&st).unwrap();
    assert_ne!(p0, p1);
    let mut tri2 = tri.clone();
    tri2.extend_from_slice(&tri);
    write_glb(&st, &tri2, Some(&[0.0, 0.0, 0.0, 20.0]), Some(node1));
    assert_eq!(p1, fp::pose_hash(&st).unwrap());
}

// test_missing_saber_inputs_are_explicit
#[test]
fn missing_saber_inputs_are_explicit() {
    let dir2 = TempDir::new().unwrap();
    let (data, missing) = fp::saber_inputs(dir2.path()).unwrap();
    assert_eq!(data, PyJson::Arr(vec![]));
    assert_eq!(missing, vec!["side_bf2/heroes.ron".to_string()]);
}

// test_missing_saber_combo_and_weapon_nodes_are_required
#[test]
fn missing_saber_combo_and_weapon_nodes_are_required() {
    let dir2 = TempDir::new().unwrap();
    let tri = vec![[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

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

// test_collision_resource_order_is_lookup_only_but_body_order_matters
#[test]
fn collision_resource_order_is_lookup_only_but_body_order_matters() {
    let dir = TempDir::new().unwrap();
    let a = PyJson::obj([
        ("geometry", PyJson::Str("a".into())),
        (
            "prims",
            PyJson::Arr(vec![
                PyJson::obj([("name", PyJson::Str("first".into()))]),
                PyJson::obj([("name", PyJson::Str("second".into()))]),
            ]),
        ),
    ]);
    let z = PyJson::obj([
        ("geometry", PyJson::Str("z".into())),
        ("prims", PyJson::Arr(vec![])),
    ]);
    let c_za = fp::digest(
        &fp::collisions(
            &PyJson::obj([("collision", PyJson::Arr(vec![z.clone(), a.clone()]))]),
            dir.path(),
        )
        .unwrap(),
    )
    .unwrap();
    let c_az = fp::digest(
        &fp::collisions(
            &PyJson::obj([("collision", PyJson::Arr(vec![a, z.clone()]))]),
            dir.path(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(c_za, c_az);
    let a_rev = PyJson::obj([
        ("geometry", PyJson::Str("a".into())),
        (
            "prims",
            PyJson::Arr(vec![
                PyJson::obj([("name", PyJson::Str("second".into()))]),
                PyJson::obj([("name", PyJson::Str("first".into()))]),
            ]),
        ),
    ]);
    assert_ne!(
        c_za,
        fp::digest(
            &fp::collisions(
                &PyJson::obj([("collision", PyJson::Arr(vec![a_rev, z]))]),
                dir.path()
            )
            .unwrap()
        )
        .unwrap()
    );
}

// test_crossing_edges_are_not_missed
#[test]
fn crossing_edges_are_not_missed() {
    let strip = vec![vec![(-1.0, 0.4), (2.0, 0.4), (2.0, 0.6), (-1.0, 0.6)]];
    assert!(fp::cell_in_play(&strip, 0.0, 0.0, 1.0, 1.0));
    assert!(!fp::intersects(
        (0.0, 0.0),
        (1.0, 0.0),
        (2.0, 0.0),
        (3.0, 0.0)
    ));
}

#[test]
fn alignment_known_toml_loads_all_entries() {
    let rows = known::load_known(&known::default_known_path()).unwrap();
    assert_eq!(rows.len(), 58);
    assert_eq!(
        rows[0].get("map").and_then(|v| v.as_str()),
        Some("bf2_tat3")
    );
    assert_eq!(
        rows.last()
            .unwrap()
            .get("geometry")
            .and_then(|v| v.as_str()),
        Some("water_sheet")
    );
    // Python had prior_extra_m=None on 11 rows; "none" in the TOML.
    let nulls = rows
        .iter()
        .filter(|r| r.get("prior_extra_m") == Some(&PyJson::Null))
        .count();
    assert_eq!(nulls, 11);
}
