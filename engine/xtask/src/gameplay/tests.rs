//! Unit tests for gameplay_foliage, gameplay_table, gameplay_programs, and gameplay_corrections
//! (ported from scripts/tests/test_gameplay_{foliage,table,corrections}.py).

use super::corrections::{
    compact_numbers, config_nodes, encoded, generate as gen_corrections, model_bounds,
    preserve_hashes, props, root_motion_signature, world_difference,
};
use super::corrections_terrain::{in_bounds, supports_bounds, terrain_record, water_mask_record};
use super::foliage::{addresses, elf_bytes, extract as extract_foliage, fnv};
use super::programs::{chunk, digest};
use super::table::{
    convert as convert_table, generate as gen_table, mission_facts, presentation_hashes, scalar,
};
use crate::util::repo_root;
use crate::version::geometry;
use crate::version::py_json::PyJson;
use mungefs::fnv1a_lowercase;

// ---- foliage tests ----

fn mock_elf(payload: &[u8], address: u32) -> Vec<u8> {
    let mut result = vec![0u8; 84];
    result[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    result[18..20].copy_from_slice(&8u16.to_le_bytes());
    result[28..32].copy_from_slice(&52u32.to_le_bytes());
    result[42..44].copy_from_slice(&32u16.to_le_bytes());
    result[44..46].copy_from_slice(&1u16.to_le_bytes());
    result[52..56].copy_from_slice(&1u32.to_le_bytes());
    result[56..60].copy_from_slice(&84u32.to_le_bytes());
    result[60..64].copy_from_slice(&address.to_le_bytes());
    result[64..68].copy_from_slice(&address.to_le_bytes());
    result[68..72].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    result.extend_from_slice(payload);
    result
}

#[test]
fn foliage_virtual_range_and_rejections() {
    assert_eq!(
        elf_bytes(&mock_elf(b"lookup", 0x1000), 0x1001, 3).unwrap(),
        b"ook"
    );
    assert!(elf_bytes(b"", 0, 1)
        .unwrap_err()
        .to_string()
        .contains("ELF32"));
    let mut mz = b"MZ".to_vec();
    mz.resize(92, 0);
    assert!(elf_bytes(&mz, 0, 1)
        .unwrap_err()
        .to_string()
        .contains("ELF32"));

    let mut bad_arch = mock_elf(b"lookup", 0x1000);
    bad_arch[18..20].copy_from_slice(&62u16.to_le_bytes());
    assert!(elf_bytes(&bad_arch, 0x1000, 1)
        .unwrap_err()
        .to_string()
        .contains("MIPS"));

    assert!(elf_bytes(&mock_elf(b"lookup", 0x1000), 0x1005, 2)
        .unwrap_err()
        .to_string()
        .contains("one LOAD"));
    assert!(elf_bytes(&mock_elf(b"lookup", 0x1000)[..75], 0x1000, 1)
        .unwrap_err()
        .to_string()
        .contains("header table"));
    let trunc = mock_elf(b"lookup", 0x1000);
    assert!(elf_bytes(&trunc[..trunc.len() - 2], 0x1000, 6)
        .unwrap_err()
        .to_string()
        .contains("beyond executable"));

    let (first, second) = addresses("bf1").unwrap();
    let low = first.min(second);
    let len = ((first + 1024).max(second + 0x110) - low) as usize;
    let zero_elf = mock_elf(&vec![0u8; len], low);
    assert!(extract_foliage(&zero_elf, "bf1")
        .unwrap_err()
        .to_string()
        .contains("checksum mismatch"));
    assert_eq!(fnv(b"hello"), 0x4F9F_2CAB);
}

// ---- table tests ----

fn sample_census() -> PyJson {
    PyJson::parse(
        r#"{
            "schema": 1,
            "source": {"game": "bf1", "platform": "ps2"},
            "entities": [{
                "file": "side/all.lvl", "scope": [12], "ordinal": 0,
                "kind": "entc", "name": "soldier", "base": "unit",
                "properties": [[34, 1], [34, 2], [56, "NM"]]
            }],
            "missions": [{
                "file": "mission.lvl", "scope": [78], "name": "tat1a",
                "facts": {"units": {"1": 16}}
            }]
        }"#,
    )
    .unwrap()
}

#[test]
fn table_repeated_properties_presentation_and_pooling() {
    assert_eq!(
        scalar(&PyJson::Str("all\\allwook;all_1st_wookie".into())).unwrap(),
        PyJson::Str("all\\allwook;all_1st_wookie".into())
    );
    let mut source = sample_census();
    if let PyJson::Obj(ref mut map) = source {
        if let Some(PyJson::Arr(ref mut ents)) = map.get_mut("entities") {
            let mut other = ents[0].clone();
            if let PyJson::Obj(ref mut om) = other {
                om.insert("scope".into(), PyJson::Arr(vec![PyJson::Int(13)]));
                om.insert(
                    "properties".into(),
                    PyJson::Arr(vec![
                        PyJson::Arr(vec![PyJson::Int(34), PyJson::Int(99)]),
                        PyJson::Arr(vec![PyJson::Int(34), PyJson::Int(2)]),
                        PyJson::Arr(vec![PyJson::Int(56), PyJson::Str("NM".into())]),
                    ]),
                );
            }
            ents.push(other);
        }
    }
    let (game, files, omitted, dropped) = convert_table(&source).unwrap();
    assert_eq!(game, "bf1");
    assert_eq!(omitted, 2);
    assert_eq!(dropped, 0);
    assert_eq!(files["side/all.lvl"].classes.len(), 2);

    // Presentation properties dropped
    let label = i64::from(fnv1a_lowercase("Label"));
    let sound = i64::from(fnv1a_lowercase("VOSound"));
    let health = i64::from(fnv1a_lowercase("MaxHealth"));
    let mut src2 = sample_census();
    if let PyJson::Obj(ref mut map) = src2 {
        if let Some(PyJson::Arr(ref mut ents)) = map.get_mut("entities") {
            if let PyJson::Obj(ref mut e0) = ents[0] {
                e0.insert(
                    "properties".into(),
                    PyJson::Arr(vec![
                        PyJson::Arr(vec![PyJson::Int(label), PyJson::Str("Stormtrooper".into())]),
                        PyJson::Arr(vec![
                            PyJson::Int(sound),
                            PyJson::Str("imp_inf_chatter".into()),
                        ]),
                        PyJson::Arr(vec![PyJson::Int(health), PyJson::Int(300)]),
                    ]),
                );
            }
        }
    }
    let (_, f2, om2, dr2) = convert_table(&src2).unwrap();
    assert_eq!((om2, dr2), (0, 2));
    assert_eq!(
        f2["side/all.lvl"].classes[0].get("properties"),
        Some(&PyJson::Arr(vec![PyJson::Arr(vec![
            PyJson::Int(health),
            PyJson::Int(300)
        ])]))
    );

    // Pooling across LVLs
    let mut src3 = sample_census();
    if let PyJson::Obj(ref mut map) = src3 {
        if let Some(PyJson::Arr(ref mut ents)) = map.get_mut("entities") {
            let mut copy = ents[0].clone();
            if let PyJson::Obj(ref mut cm) = copy {
                cm.insert("file".into(), PyJson::Str("tat/tat1.lvl".into()));
                cm.insert("scope".into(), PyJson::Arr(vec![PyJson::Int(99)]));
            }
            let mut changed = copy.clone();
            if let PyJson::Obj(ref mut ch) = changed {
                ch.insert("ordinal".into(), PyJson::Int(1));
                ch.insert(
                    "properties".into(),
                    PyJson::Arr(vec![PyJson::Arr(vec![PyJson::Int(34), PyJson::Int(7)])]),
                );
            }
            ents.push(copy);
            ents.push(changed);
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let cpath = tmp.path().join("census.json");
    std::fs::write(&cpath, src3.dumps_sorted_indent2().unwrap()).unwrap();
    gen_table(&[cpath], &tmp.path().join("out")).unwrap();
    let doc =
        PyJson::parse(&std::fs::read_to_string(tmp.path().join("out/bf1.json")).unwrap()).unwrap();
    assert_eq!(doc.get("class_pool").unwrap().as_arr().unwrap().len(), 2);
}

#[test]
fn table_committed_ps2_v1_holds_only_names_and_numbers() {
    let root = repo_root().join("engine/crates/manifest/data/gameplay/ps2-v1");
    let manifest =
        PyJson::parse(&std::fs::read_to_string(root.join("manifest.json")).unwrap()).unwrap();
    let pres = presentation_hashes();
    for source in manifest.get("sources").unwrap().as_arr().unwrap() {
        let tbl = source.get("table").unwrap().as_str().unwrap();
        let doc = PyJson::parse(&std::fs::read_to_string(root.join(tbl)).unwrap()).unwrap();
        let pool = doc.get("class_pool").unwrap().as_arr().unwrap();
        assert_eq!(
            pool.len() as i64,
            source
                .get("distinct_class_records")
                .unwrap()
                .as_i64()
                .unwrap()
        );
        let defs: usize = doc
            .get("files")
            .unwrap()
            .as_obj()
            .unwrap()
            .values()
            .map(|f| f.get("classes").unwrap().as_arr().unwrap().len())
            .sum();
        assert_eq!(
            defs as i64,
            source.get("class_definitions").unwrap().as_i64().unwrap()
        );
        for rec in pool {
            for pair in rec.get("properties").unwrap().as_arr().unwrap() {
                let arr = pair.as_arr().unwrap();
                let key = arr[0].as_i64().unwrap() as u32;
                assert!(!pres.contains(&key));
                scalar(&arr[1]).unwrap();
            }
        }
    }
}

#[test]
fn table_rejects_bad_inputs_and_stale_outputs() {
    let mut non_ps2 = sample_census();
    if let PyJson::Obj(ref mut m) = non_ps2 {
        if let Some(PyJson::Obj(ref mut s)) = m.get_mut("source") {
            s.insert("platform".into(), PyJson::Str("pc".into()));
        }
    }
    assert!(convert_table(&non_ps2)
        .unwrap_err()
        .to_string()
        .contains("PS2"));

    for bad_path in ["../escape.lvl", "/tmp/escape.lvl", "..\\escape.lvl"] {
        let mut s = sample_census();
        if let PyJson::Obj(ref mut m) = s {
            if let Some(PyJson::Arr(ref mut e)) = m.get_mut("entities") {
                if let PyJson::Obj(ref mut e0) = e[0] {
                    e0.insert("file".into(), PyJson::Str(bad_path.into()));
                }
            }
        }
        assert!(convert_table(&s)
            .unwrap_err()
            .to_string()
            .contains("unsafe"));
    }

    let mut nonfinite = sample_census();
    if let PyJson::Obj(ref mut m) = nonfinite {
        if let Some(PyJson::Arr(ref mut e)) = m.get_mut("entities") {
            if let PyJson::Obj(ref mut e0) = e[0] {
                e0.insert(
                    "properties".into(),
                    PyJson::Arr(vec![PyJson::Arr(vec![
                        PyJson::Int(1),
                        PyJson::Float(f64::NAN),
                    ])]),
                );
            }
        }
    }
    assert!(convert_table(&nonfinite)
        .unwrap_err()
        .to_string()
        .contains("nonfinite"));

    let bad_rel = PyJson::parse(r#"{"local_team_relations": [[0, 3, true]]}"#).unwrap();
    assert!(mission_facts(&bad_rel)
        .unwrap_err()
        .to_string()
        .contains("invalid Lua team"));

    let tmp = tempfile::tempdir().unwrap();
    let cpath = tmp.path().join("census.json");
    std::fs::write(&cpath, sample_census().dumps_sorted_indent2().unwrap()).unwrap();
    let out_dir = tmp.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    std::fs::write(out_dir.join("foreign.json"), "{}").unwrap();
    assert!(gen_table(&[cpath], &out_dir)
        .unwrap_err()
        .to_string()
        .contains("stale or foreign"));
    let left: Vec<_> = std::fs::read_dir(&out_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["foreign.json"]);
}

// ---- corrections tests ----

fn make_terrain(value: u8, n: usize) -> Vec<u8> {
    let mut heights = Vec::new();
    for _ in 0..(n * n / 128) {
        heights.push(127u8);
        heights.extend(std::iter::repeat_n(value, 128));
    }
    let mut info = Vec::new();
    info.extend_from_slice(&8.0f32.to_le_bytes());
    info.extend_from_slice(&0.5f32.to_le_bytes());
    info.extend_from_slice(&(-100.0f32).to_le_bytes());
    info.extend_from_slice(&100.0f32.to_le_bytes());
    info.extend_from_slice(&(n as u16).to_le_bytes());
    info.resize(info.len() + 10, 0);
    let mut out = chunk(b"NAME", b"ground\0");
    out.extend_from_slice(&chunk(b"INFO", &info));
    out.extend_from_slice(&chunk(b"HGT8", &heights));
    out.extend_from_slice(&chunk(b"HEXP", &vec![0u8; (n * n / 256) * 8]));
    out
}

fn make_anim_bank(root_z: f32, frames: u16, root_name: &str) -> Vec<u8> {
    let mut mina = Vec::new();
    mina.extend_from_slice(&0u64.to_le_bytes());
    mina.extend_from_slice(&123u32.to_le_bytes());
    mina.extend_from_slice(&frames.to_le_bytes());
    mina.extend_from_slice(&1u16.to_le_bytes());
    let mut track = Vec::new();
    track.extend_from_slice(&geometry::crc32_lower(root_name).to_le_bytes());
    for _ in 0..7 {
        track.extend_from_slice(&0u32.to_le_bytes());
    }
    track.extend_from_slice(&0.0f32.to_le_bytes());
    track.extend_from_slice(&0.0f32.to_le_bytes());
    track.extend_from_slice(&root_z.to_le_bytes());
    track.extend_from_slice(&1.0f32.to_le_bytes());
    let streams = vec![0u8; 2 + usize::from(frames.saturating_sub(1))];
    let mut header = b"SMNA".to_vec();
    header.extend_from_slice(&0u32.to_le_bytes());
    header.extend_from_slice(&8u32.to_le_bytes());
    header.extend_from_slice(&1u32.to_le_bytes());
    header.extend_from_slice(&(streams.len() as u32).to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&0u16.to_le_bytes());
    let mut body = header;
    body.extend_from_slice(&chunk(b"MINA", &mina));
    body.extend_from_slice(&chunk(b"TNJA", &track));
    body.extend_from_slice(&chunk(b"TADA", &streams));
    let mut out = chunk(b"NAME", b"rep_walk_kaadu\0");
    out.extend_from_slice(&chunk(b"BIN_", &body));
    out
}

#[test]
fn water_mask_uses_only_in_bounds_dry_runs() {
    let grid = |size: u32, packed: &[u8], height: f32| -> Vec<u8> {
        let mut info = Vec::new();
        info.extend_from_slice(&size.to_le_bytes());
        info.extend_from_slice(&2u32.to_le_bytes());
        info.extend_from_slice(&(8.0f32 / size as f32).to_le_bytes());
        info.extend_from_slice(&4.0f32.to_le_bytes());
        info.extend_from_slice(&4.0f32.to_le_bytes());
        info.extend_from_slice(&1u32.to_le_bytes());
        let mut layer = vec![0u8];
        layer.extend_from_slice(&10u32.to_le_bytes());
        layer.extend_from_slice(&height.to_le_bytes());
        layer.resize(layer.len() + 20, 0);
        let mut inner = chunk(b"INFO", &info);
        inner.extend_from_slice(&chunk(b"LAYR", &layer));
        inner.extend_from_slice(&chunk(b"WMAP", packed));
        chunk(b"WATR", &inner)
    };
    let reference = grid(4, &[17, 17, 16, 1, 17, 17, 17, 17], -2.0);
    let donor = grid(2, &[17, 17], -2.0);
    let polygons = vec![vec![(-2.0, -2.0), (2.0, -2.0), (2.0, 0.0), (-2.0, 0.0)]];
    let rec = water_mask_record(&reference, &donor, &polygons).unwrap();
    let mut expected_cells = vec![1u8; 5];
    expected_cells.extend_from_slice(&[0, 0]);
    expected_cells.extend(std::iter::repeat_n(1u8, 9));
    assert_eq!(rec.get("grid").unwrap().as_i64(), Some(4));
    assert_eq!(
        rec.get("sha256").unwrap().as_str(),
        Some(digest(&expected_cells).as_str())
    );
    assert!(water_mask_record(&reference, &donor, &[])
        .unwrap_err()
        .to_string()
        .contains("playable bounds"));
    assert!(
        water_mask_record(&reference, &grid(2, &[17, 17], 2.0), &polygons)
            .unwrap_err()
            .to_string()
            .contains("same extent and height")
    );
    assert!(
        water_mask_record(&reference, &grid(2, &[16, 17], -2.0), &polygons)
            .unwrap_err()
            .to_string()
            .contains("cannot wet")
    );
}

#[test]
fn terrain_record_boundary_fills_and_larger_donor() {
    let loc = vec![
        ("scope".into(), PyJson::Arr(vec![])),
        ("name".into(), PyJson::Str("ground".into())),
        ("ordinal".into(), PyJson::Int(0)),
    ];
    let polygon = vec![vec![(-8.0, -8.0), (8.0, -8.0), (8.0, 8.0), (-8.0, 8.0)]];
    let (row, report) =
        terrain_record(&loc, &make_terrain(6, 16), &make_terrain(4, 16), &polygon).unwrap();
    let row = row.unwrap();
    assert_eq!(
        row.get("height_samples").unwrap().as_arr().unwrap().len(),
        25
    );
    assert_eq!(report.get("changed_inside").unwrap().as_i64(), Some(25));
    assert_eq!(report.get("changed_outside").unwrap().as_i64(), Some(231));
    assert_eq!(report.get("changed_filled").unwrap().as_i64(), Some(231));
    assert!(row.get("render_height_fills").is_none());
    assert!(!supports_bounds(&polygon, 24.0, 0.0, 8.0));
    assert!(!in_bounds(&polygon, 16.0, 0.0));

    // Larger donor without boundary
    let (row2, rep2) =
        terrain_record(&loc, &make_terrain(4, 16), &make_terrain(4, 32), &[]).unwrap();
    let row2 = row2.unwrap();
    assert_eq!(row2.get("grid_size").unwrap().as_i64(), Some(16));
    assert_eq!(
        row2.get("height_samples").unwrap().as_arr().unwrap().len(),
        0
    );
    assert_eq!(rep2.get("missing_boundary").unwrap().as_bool(), Some(true));
    assert!(
        terrain_record(&loc, &make_terrain(4, 16), &make_terrain(4, 16), &[])
            .unwrap()
            .0
            .is_none()
    );

    // Missing boundary exports only render heights
    let (row3, rep3) =
        terrain_record(&loc, &make_terrain(6, 16), &make_terrain(4, 16), &[]).unwrap();
    let row3 = row3.unwrap();
    assert!(row3.get("height_fills").is_none());
    assert!(row3.get("render_height_fills").is_some());
    assert_eq!(rep3.get("changed_outside").unwrap().as_i64(), Some(256));
}

#[test]
fn root_signature_and_bank_program_over_donor() {
    let a = make_anim_bank(0.000_002_861, 2, "DummyRoot");
    let b = make_anim_bank(6.514_825_3, 2, "DummyRoot");
    assert_ne!(
        root_motion_signature(&a, "bf1").unwrap(),
        root_motion_signature(&b, "bf1").unwrap()
    );
    assert_ne!(
        root_motion_signature(&a, "bf1").unwrap(),
        root_motion_signature(&make_anim_bank(0.000_002_861, 3, "DummyRoot"), "bf1").unwrap()
    );
    assert!(
        root_motion_signature(&make_anim_bank(1.0, 2, "bone_head"), "bf1")
            .unwrap()
            .is_empty()
    );

    let tmp = tempfile::tempdir().unwrap();
    let ref_dir = tmp.path().join("ref");
    let donor_dir = tmp.path().join("donor");
    std::fs::create_dir_all(ref_dir.join("side")).unwrap();
    std::fs::create_dir_all(donor_dir.join("side")).unwrap();
    let ref_raw = chunk(b"ucfb", &chunk(b"zaa_", &a));
    let donor_raw = chunk(b"ucfb", &chunk(b"zaa_", &b));
    std::fs::write(ref_dir.join("side/gun.lvl"), &ref_raw).unwrap();
    std::fs::write(donor_dir.join("side/gun.lvl"), &donor_raw).unwrap();
    let mk_census = |plat: &str, sha: String| {
        PyJson::parse(&format!(
            r#"{{"schema":1,"source":{{"game":"bf1","platform":"{plat}"}},"files":[{{"name":"side/gun.lvl","sha256":"{sha}"}}],"entities":[],"missions":[]}}"#
        ))
        .unwrap()
    };
    let report = gen_corrections(
        &ref_dir,
        &donor_dir,
        &tmp.path().join("table.json"),
        &tmp.path().join("programs.json"),
        Some(mk_census("ps2", digest(&ref_raw))),
        Some(mk_census("pc", digest(&donor_raw))),
    )
    .unwrap();
    assert_eq!(
        report
            .get("programs")
            .unwrap()
            .get("bank")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    assert_eq!(
        report
            .get("instructions")
            .unwrap()
            .get("root_tracks_written")
            .unwrap()
            .as_i64(),
        Some(1)
    );
    let progs =
        PyJson::parse(&std::fs::read_to_string(tmp.path().join("programs.json")).unwrap()).unwrap();
    assert_eq!(
        progs.get("bank").unwrap().as_arr().unwrap()[0]
            .get("clips")
            .unwrap()
            .as_arr()
            .unwrap()[0]
            .get("from")
            .unwrap()
            .as_i64(),
        Some(0)
    );
}

#[test]
fn model_bounds_world_order_compact_config_and_fingerprint_mismatch() {
    let mut info = vec![0u8; 16];
    for i in 0..12 {
        info.extend_from_slice(&(i as f32).to_le_bytes());
    }
    info.extend_from_slice(&5u32.to_le_bytes());
    info.extend_from_slice(&[0u8; 4]);
    let mut sphr = Vec::new();
    for i in 1..=4 {
        sphr.extend_from_slice(&(i as f32).to_le_bytes());
    }
    let mut payload = chunk(b"INFO", &info);
    payload.extend_from_slice(&chunk(b"SPHR", &sphr));
    let loc = vec![
        ("scope".into(), PyJson::Arr(vec![])),
        ("name".into(), PyJson::Str("station".into())),
        ("ordinal".into(), PyJson::Int(0)),
    ];
    let rec = model_bounds(&loc, &payload).unwrap();
    assert_eq!(rec.get("sphere").unwrap().as_arr().unwrap().len(), 4);
    assert!(rec.get("vertex_box").is_none());
    assert!(matches!(
        model_bounds(&loc, &chunk(b"INFO", &info))
            .unwrap()
            .get("sphere"),
        Some(PyJson::Null)
    ));

    // World order uses donor indices without exporting long names
    let bad_name = "c".repeat(100);
    let a = PyJson::obj_ord([
        ("kind", PyJson::Str("inst".into())),
        ("name", PyJson::Str(bad_name.clone())),
        ("ordinal", PyJson::Int(0)),
        ("transform", PyJson::Arr(vec![PyJson::Int(1)])),
    ]);
    let b = PyJson::obj_ord([
        ("kind", PyJson::Str("inst".into())),
        ("name", PyJson::Str("cp1".into())),
        ("ordinal", PyJson::Int(0)),
        ("transform", PyJson::Arr(vec![PyJson::Int(2)])),
    ]);
    let target = PyJson::obj_ord([
        ("scope", PyJson::Arr(vec![])),
        ("name", PyJson::Str("world".into())),
        ("ordinal", PyJson::Int(0)),
        ("terrain_name", PyJson::Str(String::new())),
        ("sky_name", PyJson::Str(String::new())),
        ("records", PyJson::Arr(vec![a.clone(), b.clone()])),
    ]);
    let existing = PyJson::obj_ord([
        ("scope", PyJson::Arr(vec![])),
        ("name", PyJson::Str("world".into())),
        ("ordinal", PyJson::Int(0)),
        ("terrain_name", PyJson::Str(String::new())),
        ("sky_name", PyJson::Str(String::new())),
        ("records", PyJson::Arr(vec![b, a])),
    ]);
    let patch = world_difference(&target, Some(&existing)).unwrap().unwrap();
    assert_eq!(patch.get("records").unwrap().as_arr().unwrap().len(), 0);
    assert!(!patch.dumps_compact().unwrap().contains(&bad_name));

    // Compact decimal numbers preserve f32 bits
    let vals: Vec<f32> = vec![0.1, -75.314, 1e-20, 1e20, 0.0, 1.0 / 3.0];
    let arr = PyJson::Arr(vals.iter().map(|&v| PyJson::Float(f64::from(v))).collect());
    let raw = encoded(&arr).unwrap();
    let parsed = PyJson::parse(std::str::from_utf8(&raw).unwrap()).unwrap();
    for (p, &orig) in parsed.as_arr().unwrap().iter().zip(&vals) {
        assert_eq!(
            (p.as_f64().unwrap() as f32).to_le_bytes(),
            orig.to_le_bytes()
        );
    }
    assert_eq!(
        compact_numbers(&PyJson::Float(0.123_456_789_012_3)),
        PyJson::Float(0.123_456_789_012_3)
    );

    // Config decode + truncation refusal
    let mut data_p = Vec::new();
    data_p.extend_from_slice(&12u32.to_le_bytes());
    data_p.push(2u8);
    data_p.extend_from_slice(&8u32.to_le_bytes());
    data_p.extend_from_slice(&6.0f32.to_le_bytes());
    data_p.extend_from_slice(&5u32.to_le_bytes());
    data_p.extend_from_slice(b"sky0\0");
    let nodes = config_nodes(&chunk(b"DATA", &data_p)).unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].get("hash").unwrap().as_i64(), Some(12));
    assert!(config_nodes(&chunk(b"DATA", &data_p[..data_p.len() - 1]))
        .unwrap_err()
        .to_string()
        .contains("short"));

    // Unknown properties remain explicit preserves
    let mut prop_p = 9u32.to_le_bytes().to_vec();
    prop_p.extend_from_slice(b"Words that are free form prose.\0");
    let prop_chunk = chunk(b"PROP", &prop_p);
    assert!(props(&prop_chunk).unwrap().is_empty());
    assert_eq!(preserve_hashes(&prop_chunk).unwrap(), vec![PyJson::Int(9)]);

    // Fingerprint mismatch refuses before writing output
    let tmp = tempfile::tempdir().unwrap();
    let ref_dir = tmp.path().join("ref");
    let donor_dir = tmp.path().join("donor");
    std::fs::create_dir_all(&ref_dir).unwrap();
    std::fs::create_dir_all(&donor_dir).unwrap();
    let raw = chunk(b"ucfb", &chunk(b"tern", &make_terrain(3, 16)));
    std::fs::write(ref_dir.join("map.lvl"), &raw).unwrap();
    std::fs::write(donor_dir.join("map.lvl"), &raw).unwrap();
    let ref_c = PyJson::parse(&format!(
        r#"{{"schema":1,"source":{{"game":"bf1","platform":"ps2"}},"files":[{{"name":"map.lvl","sha256":"{}"}}],"entities":[],"missions":[]}}"#,
        digest(&raw)
    ))
    .unwrap();
    let donor_c = PyJson::parse(&format!(
        r#"{{"schema":1,"source":{{"game":"bf1","platform":"pc"}},"files":[{{"name":"map.lvl","sha256":"{}"}}],"entities":[],"missions":[]}}"#,
        "0".repeat(64)
    ))
    .unwrap();
    assert!(gen_corrections(
        &ref_dir,
        &donor_dir,
        &tmp.path().join("out.json"),
        &tmp.path().join("prog.json"),
        Some(ref_c),
        Some(donor_c),
    )
    .unwrap_err()
    .to_string()
    .contains("fingerprint changed"));
    assert!(!tmp.path().join("out.json").exists());
}

// ---- table tests (rest of test_gameplay_table.py) ----

fn set_first(source: &mut PyJson, category: &str, field: &str, value: PyJson) {
    let PyJson::Obj(map) = source else {
        panic!("census is an object")
    };
    let Some(PyJson::Arr(rows)) = map.get_mut(category) else {
        panic!("census has {category}")
    };
    let PyJson::Obj(row) = &mut rows[0] else {
        panic!("{category} row is an object")
    };
    row.insert(field.into(), value);
}

#[test]
fn table_copies_only_known_sections_and_is_reproducible() {
    let mut source = sample_census();
    if let PyJson::Obj(ref mut map) = source {
        map.insert(
            "script_bytecode".into(),
            PyJson::Str("not part of exported data".into()),
        );
    }
    set_first(
        &mut source,
        "entities",
        "localized_text",
        PyJson::Str("not part of exported data".into()),
    );
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("census.json");
    std::fs::write(&input, source.dumps_sorted_indent2().unwrap()).unwrap();
    let first = gen_table(std::slice::from_ref(&input), &tmp.path().join("one")).unwrap();
    let second = gen_table(&[input], &tmp.path().join("two")).unwrap();
    assert_eq!(first, second);
    let mut names: Vec<_> = std::fs::read_dir(tmp.path().join("one"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert!(!names.is_empty());
    for name in names {
        let one = std::fs::read(tmp.path().join("one").join(&name)).unwrap();
        let two = std::fs::read(tmp.path().join("two").join(&name)).unwrap();
        assert_eq!(one, two);
        assert!(!one.windows(8).any(|w| w == b"not part"));
    }
}

#[test]
fn table_rejects_payloads_inside_exported_fields() {
    let mutations = [
        (
            "entities",
            "ordinal",
            r#""localized prose copied verbatim""#,
        ),
        ("entities", "ordinal", "true"),
        ("entities", "scope", r#"{"script_bytecode": [1, 2, 3]}"#),
        ("entities", "scope", "[4294967296]"),
        ("entities", "scope", "[-1]"),
        ("entities", "kind", r#""modl""#),
        ("entities", "properties", r#"[[1, {"mesh": [[1, 2, 3]]}]]"#),
        ("entities", "properties", "[[1, [[1, 2, 3]]]]"),
        (
            "entities",
            "properties",
            r#"[[1, "localized sentence is forbidden"]]"#,
        ),
        (
            "missions",
            "unresolved_arguments",
            r#"{"caption": "localized prose"}"#,
        ),
        ("missions", "facts", r#"{"script_bytecode": [1, 2, 3]}"#),
        ("missions", "facts", r#"{"units": {"1": [1, 2, 3]}}"#),
        (
            "missions",
            "facts",
            r#"{"classes": {"1": [["soldier", 1, {"mesh": [1]}]]}}"#,
        ),
        ("missions", "facts", r#"{"ai_capture": {"post/1": 1}}"#),
    ];
    for (category, field, value) in mutations {
        let mut source = sample_census();
        set_first(&mut source, category, field, PyJson::parse(value).unwrap());
        assert!(
            convert_table(&source).is_err(),
            "{category}.{field} = {value} was accepted"
        );
    }
}

#[test]
fn table_preserves_typed_names_empty_values_and_flat_vectors() {
    let mut source = sample_census();
    set_first(
        &mut source,
        "entities",
        "name",
        PyJson::Str("construction create".into()),
    );
    let props = PyJson::parse(r#"[[1, ""], [2, ["body", 1, -0.5]]]"#).unwrap();
    set_first(&mut source, "entities", "properties", props.clone());
    let (_, files, _, _) = convert_table(&source).unwrap();
    let row = &files["side/all.lvl"].classes[0];
    assert_eq!(
        row.get("name"),
        Some(&PyJson::Str("construction create".into()))
    );
    assert_eq!(row.get("properties"), Some(&props));
}

#[test]
fn table_known_mission_shapes_preserve_unknowns() {
    let facts = PyJson::parse(
        r#"{
            "units": {"1": 16}, "tickets": {"1": "NM"}, "ai_aggr": {"1": 0.5},
            "names": {"1": "all"}, "heroes": {"1": "hero"},
            "classes": {"1": [["soldier", 4, null], ["pilot", "NM", 2]]},
            "spawn": [10, 0.25], "bird_types": {"0": [1.0, "bird"]},
            "bird_count": 1, "attacking": 1, "fly": null, "ai_view": "NM",
            "death_regions": ["Death Region"], "posts": [], "killed": [], "layers": [],
            "cps": [["cp1", 1]], "ai_damage": [["cp1", 0.25]],
            "class_load_order": [["all", "soldier"]], "ai_capture": {"cp1/1": false},
            "local_team_relations": [[3, 1, true], [2, 3, false]]
        }"#,
    )
    .unwrap();
    let mut source = sample_census();
    set_first(&mut source, "missions", "facts", facts.clone());
    let (_, files, _, _) = convert_table(&source).unwrap();
    let row = &files["mission.lvl"].missions[0];
    assert_eq!(row.get("facts"), Some(&facts));
    assert_eq!(
        row.get("unresolved_arguments"),
        Some(&PyJson::Str("NM".into()))
    );
}

#[test]
fn table_invalid_input_never_creates_output() {
    let mut source = sample_census();
    set_first(
        &mut source,
        "missions",
        "ordinal",
        PyJson::Str("bad prose".into()),
    );
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("invalid.json");
    std::fs::write(&input, source.dumps_sorted_indent2().unwrap()).unwrap();
    assert!(gen_table(&[input], &tmp.path().join("out")).is_err());
    assert!(!tmp.path().join("out").exists());
}
