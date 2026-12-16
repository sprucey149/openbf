//! Unit tests for gameplay_foliage, gameplay_table, gameplay_programs, and gameplay_corrections
//! (ported from scripts/tests/test_gameplay_{foliage,table,corrections}.py).

use super::corrections::{
    compact_numbers, config_nodes, encoded, generate as gen_corrections, model_bounds,
    preserve_hashes, props, root_motion_signature, world_difference, ProgramsDoc, ResLoc,
    WorldEntry, WorldRecord,
};
use super::corrections_terrain::{in_bounds, supports_bounds, terrain_record, water_mask_record};
use super::foliage::{addresses, elf_bytes, extract as extract_foliage, fnv};
use super::programs::{chunk, digest, BankClipProgram};
use super::table::{
    convert as convert_table, generate as gen_table, mission_facts, presentation_hashes, scalar,
    GameplayTableDoc, TableManifest,
};
use crate::json::{self, Style, Value};
use crate::util::repo_root;
use crate::version::geometry::{self, CountOrNm};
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

fn sample_census() -> Value {
    Value::parse(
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

fn obj_get_mut<'a>(val: &'a mut Value, key: &str) -> &'a mut Value {
    let Value::Obj(entries) = val else {
        panic!("expected object");
    };
    entries
        .iter_mut()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .unwrap_or_else(|| panic!("missing key {key}"))
}

fn set_first(source: &mut Value, category: &str, field: &str, value: Value) {
    let Value::Arr(rows) = obj_get_mut(source, category) else {
        panic!("{category} must be array");
    };
    rows[0].set(field, value);
}

fn push_entity_clone(source: &mut Value, edits: &[(&str, Value)]) {
    let Value::Arr(rows) = obj_get_mut(source, "entities") else {
        panic!("entities must be array");
    };
    let mut clone = rows[0].clone();
    for (k, v) in edits {
        clone.set(k, v.clone());
    }
    rows.push(clone);
}

#[test]
fn table_repeated_properties_presentation_pooling_and_reproducibility() {
    assert_eq!(
        scalar(&Value::Str("all\\allwook;all_1st_wookie".into())).unwrap(),
        Value::Str("all\\allwook;all_1st_wookie".into())
    );
    let mut source = sample_census();
    push_entity_clone(
        &mut source,
        &[
            ("scope", Value::Arr(vec![Value::Int(13)])),
            (
                "properties",
                Value::parse(r#"[[34, 99], [34, 2], [56, "NM"]]"#).unwrap(),
            ),
        ],
    );
    let (game, files, omitted, dropped) = convert_table(&source).unwrap();
    assert_eq!(game, "bf1");
    assert_eq!((omitted, dropped), (2, 0));
    assert_eq!(files["side/all.lvl"].classes.len(), 2);

    // Presentation properties dropped
    let label = i64::from(fnv1a_lowercase("Label"));
    let sound = i64::from(fnv1a_lowercase("VOSound"));
    let health = i64::from(fnv1a_lowercase("MaxHealth"));
    let mut src2 = sample_census();
    set_first(
        &mut src2,
        "entities",
        "properties",
        Value::Arr(vec![
            Value::Arr(vec![Value::Int(label), Value::Str("Stormtrooper".into())]),
            Value::Arr(vec![
                Value::Int(sound),
                Value::Str("imp_inf_chatter".into()),
            ]),
            Value::Arr(vec![Value::Int(health), Value::Int(300)]),
        ]),
    );
    let (_, f2, om2, dr2) = convert_table(&src2).unwrap();
    assert_eq!((om2, dr2), (0, 2));
    assert_eq!(
        f2["side/all.lvl"].classes[0].properties,
        vec![(health, Value::Int(300))]
    );

    // Typed names, empty strings, flat vectors, and unknown mission shapes
    let mut src_shapes = sample_census();
    set_first(
        &mut src_shapes,
        "entities",
        "name",
        Value::Str("construction create".into()),
    );
    set_first(
        &mut src_shapes,
        "entities",
        "properties",
        Value::parse(r#"[[1, ""], [2, ["body", 1, -0.5]]]"#).unwrap(),
    );
    let facts = Value::parse(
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
    set_first(&mut src_shapes, "missions", "facts", facts.clone());
    let (_, fs, _, _) = convert_table(&src_shapes).unwrap();
    assert_eq!(fs["side/all.lvl"].classes[0].name, "construction create");
    assert_eq!(
        fs["side/all.lvl"].classes[0].properties,
        vec![
            (1, Value::Str(String::new())),
            (
                2,
                Value::Arr(vec![
                    Value::Str("body".into()),
                    Value::Int(1),
                    Value::Float(-0.5)
                ])
            ),
        ]
    );
    assert_eq!(fs["mission.lvl"].missions[0].facts, facts);
    assert_eq!(
        fs["mission.lvl"].missions[0].unresolved_arguments,
        CountOrNm::Nm("NM".into())
    );

    // Pooling across LVLs + strips foreign fields + reproducible bytes
    let mut src3 = sample_census();
    src3.set(
        "script_bytecode",
        Value::Str("not part of exported data".into()),
    );
    set_first(
        &mut src3,
        "entities",
        "localized_text",
        Value::Str("not part of exported data".into()),
    );
    push_entity_clone(
        &mut src3,
        &[
            ("file", Value::Str("tat/tat1.lvl".into())),
            ("scope", Value::Arr(vec![Value::Int(99)])),
        ],
    );
    push_entity_clone(
        &mut src3,
        &[
            ("file", Value::Str("tat/tat1.lvl".into())),
            ("scope", Value::Arr(vec![Value::Int(99)])),
            ("ordinal", Value::Int(1)),
            ("properties", Value::parse("[[34, 7]]").unwrap()),
        ],
    );
    let tmp = tempfile::tempdir().unwrap();
    let cpath = tmp.path().join("census.json");
    std::fs::write(&cpath, src3.text(Style::indent(2).sorted()).unwrap()).unwrap();
    let first = gen_table(std::slice::from_ref(&cpath), &tmp.path().join("one")).unwrap();
    let second = gen_table(&[cpath], &tmp.path().join("two")).unwrap();
    assert_eq!(first, second);
    let doc: GameplayTableDoc =
        json::from_str(&std::fs::read_to_string(tmp.path().join("one/bf1.json")).unwrap()).unwrap();
    assert_eq!(doc.class_pool.len(), 2);
    for name in ["bf1.json", "manifest.json"] {
        let one = std::fs::read(tmp.path().join("one").join(name)).unwrap();
        let two = std::fs::read(tmp.path().join("two").join(name)).unwrap();
        assert_eq!(one, two);
        assert!(!one.windows(8).any(|w| w == b"not part"));
    }
}

#[test]
fn table_committed_ps2_v1_holds_only_names_and_numbers() {
    let root = repo_root().join("engine/crates/manifest/data/gameplay/ps2-v1");
    let manifest: TableManifest =
        json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap()).unwrap();
    let pres = presentation_hashes();
    for source in &manifest.sources {
        let doc: GameplayTableDoc =
            json::from_str(&std::fs::read_to_string(root.join(&source.table)).unwrap()).unwrap();
        assert_eq!(doc.class_pool.len() as i64, source.distinct_class_records);
        let defs: usize = doc.files.iter().map(|(_, f)| f.classes.len()).sum();
        assert_eq!(defs as i64, source.class_definitions);
        for rec in &doc.class_pool {
            for (key, val) in &rec.properties {
                assert!(!pres.contains(&(*key as u32)));
                scalar(val).unwrap();
            }
        }
    }
}

#[test]
fn table_rejects_bad_inputs_payloads_and_stale_outputs() {
    let mut non_ps2 = sample_census();
    obj_get_mut(&mut non_ps2, "source").set("platform", Value::Str("pc".into()));
    assert!(convert_table(&non_ps2)
        .unwrap_err()
        .to_string()
        .contains("PS2"));

    for bad_path in ["../escape.lvl", "/tmp/escape.lvl", "..\\escape.lvl"] {
        let mut s = sample_census();
        set_first(&mut s, "entities", "file", Value::Str(bad_path.into()));
        assert!(convert_table(&s)
            .unwrap_err()
            .to_string()
            .contains("unsafe"));
    }

    let mut nonfinite = sample_census();
    set_first(
        &mut nonfinite,
        "entities",
        "properties",
        Value::Arr(vec![Value::Arr(vec![
            Value::Int(1),
            Value::Float(f64::NAN),
        ])]),
    );
    assert!(convert_table(&nonfinite)
        .unwrap_err()
        .to_string()
        .contains("nonfinite"));

    let bad_rel = Value::parse(r#"{"local_team_relations": [[0, 3, true]]}"#).unwrap();
    assert!(mission_facts(&bad_rel)
        .unwrap_err()
        .to_string()
        .contains("invalid Lua team"));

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
        set_first(&mut source, category, field, Value::parse(value).unwrap());
        assert!(
            convert_table(&source).is_err(),
            "{category}.{field} = {value} was accepted"
        );
    }

    let tmp = tempfile::tempdir().unwrap();
    let cpath = tmp.path().join("census.json");
    std::fs::write(
        &cpath,
        sample_census().text(Style::indent(2).sorted()).unwrap(),
    )
    .unwrap();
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

    let mut bad_mission = sample_census();
    set_first(
        &mut bad_mission,
        "missions",
        "ordinal",
        Value::Str("bad prose".into()),
    );
    let invalid = tmp.path().join("invalid.json");
    std::fs::write(
        &invalid,
        bad_mission.text(Style::indent(2).sorted()).unwrap(),
    )
    .unwrap();
    assert!(gen_table(&[invalid], &tmp.path().join("never")).is_err());
    assert!(!tmp.path().join("never").exists());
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

fn mock_census_for_file(plat: &str, name: &str, sha: &str) -> Value {
    Value::parse(&format!(
        r#"{{"schema":1,"source":{{"game":"bf1","platform":"{plat}"}},"files":[{{"name":"{name}","sha256":"{sha}"}}],"entities":[],"missions":[]}}"#
    ))
    .unwrap()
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
    assert_eq!(rec.grid, 4);
    assert_eq!(rec.sha256, digest(&expected_cells));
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
    let loc = ResLoc {
        scope: vec![],
        name: "ground".into(),
        ordinal: 0,
    };
    let polygon = vec![vec![(-8.0, -8.0), (8.0, -8.0), (8.0, 8.0), (-8.0, 8.0)]];
    let (row, report) =
        terrain_record(&loc, &make_terrain(6, 16), &make_terrain(4, 16), &polygon).unwrap();
    let row = row.unwrap();
    assert_eq!(row.height_samples.len(), 25);
    assert_eq!(report.changed_inside, 25);
    assert_eq!(report.changed_outside, 231);
    assert_eq!(report.changed_filled, Some(231));
    assert!(row.render_height_fills.is_none());
    assert!(!supports_bounds(&polygon, 24.0, 0.0, 8.0));
    assert!(!in_bounds(&polygon, 16.0, 0.0));

    // Larger donor without boundary
    let (row2, rep2) =
        terrain_record(&loc, &make_terrain(4, 16), &make_terrain(4, 32), &[]).unwrap();
    let row2 = row2.unwrap();
    assert_eq!(row2.grid_size, 16);
    assert_eq!(row2.height_samples.len(), 0);
    assert!(rep2.missing_boundary);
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
    assert!(row3.height_fills.is_none());
    assert!(row3.render_height_fills.is_some());
    assert_eq!(rep3.changed_outside, 256);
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
    let report = gen_corrections(
        &ref_dir,
        &donor_dir,
        &tmp.path().join("table.json"),
        &tmp.path().join("programs.json"),
        Some(mock_census_for_file(
            "ps2",
            "side/gun.lvl",
            &digest(&ref_raw),
        )),
        Some(mock_census_for_file(
            "pc",
            "side/gun.lvl",
            &digest(&donor_raw),
        )),
    )
    .unwrap();
    assert_eq!(report.programs.bank, 1);
    assert_eq!(report.instructions.get("root_tracks_written"), Some(&1));
    let progs: ProgramsDoc =
        json::from_str(&std::fs::read_to_string(tmp.path().join("programs.json")).unwrap())
            .unwrap();
    assert!(matches!(
        progs.bank[0].clips[0],
        BankClipProgram::Copied { from: 0, .. }
    ));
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
    let loc = ResLoc {
        scope: vec![],
        name: "station".into(),
        ordinal: 0,
    };
    let rec = model_bounds(&loc, &payload).unwrap();
    assert_eq!(rec.sphere.as_ref().unwrap().len(), 4);
    assert!(model_bounds(&loc, &chunk(b"INFO", &info))
        .unwrap()
        .sphere
        .is_none());

    // World order uses donor indices without exporting long names
    let bad_name = "c".repeat(100);
    let mk_entry = |name: String, x: f64| WorldEntry {
        kind: "inst".into(),
        name,
        class: String::new(),
        transform: vec![x],
        properties: vec![],
        size: None,
        flags: None,
        ordinal: 0,
        preserve_hashes: vec![],
        preserve_name_from: None,
        region_setting: None,
    };
    let a = mk_entry(bad_name.clone(), 1.0);
    let b = mk_entry("cp1".into(), 2.0);
    let target = WorldRecord {
        scope: vec![],
        name: "world".into(),
        ordinal: 0,
        terrain_name: String::new(),
        sky_name: String::new(),
        records: vec![a.clone(), b.clone()],
    };
    let existing = WorldRecord {
        scope: vec![],
        name: "world".into(),
        ordinal: 0,
        terrain_name: String::new(),
        sky_name: String::new(),
        records: vec![b, a],
    };
    let patch = world_difference(&target, Some(&existing)).unwrap().unwrap();
    assert_eq!(patch.records.len(), 0);
    assert!(!json::to_string(&patch, Style::compact())
        .unwrap()
        .contains(&bad_name));

    // Compact decimal numbers preserve f32 bits
    let vals: Vec<f32> = vec![0.1, -75.314, 1e-20, 1e20, 0.0, 1.0 / 3.0];
    let arr: Vec<f64> = vals.iter().map(|&v| f64::from(v)).collect();
    let raw = encoded(&arr).unwrap();
    let parsed = Value::parse(std::str::from_utf8(&raw).unwrap()).unwrap();
    for (p, &orig) in parsed.as_arr().unwrap().iter().zip(&vals) {
        assert_eq!(
            (p.as_f64().unwrap() as f32).to_le_bytes(),
            orig.to_le_bytes()
        );
    }
    assert_eq!(
        compact_numbers(&Value::Float(0.123_456_789_012_3)),
        Value::Float(0.123_456_789_012_3)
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
    assert_eq!(nodes[0].hash, 12);
    assert!(config_nodes(&chunk(b"DATA", &data_p[..data_p.len() - 1]))
        .unwrap_err()
        .to_string()
        .contains("short"));

    // Unknown properties remain explicit preserves
    let mut prop_p = 9u32.to_le_bytes().to_vec();
    prop_p.extend_from_slice(b"Words that are free form prose.\0");
    let prop_chunk = chunk(b"PROP", &prop_p);
    assert!(props(&prop_chunk).unwrap().is_empty());
    assert_eq!(preserve_hashes(&prop_chunk).unwrap(), vec![9]);

    // Fingerprint mismatch refuses before writing output
    let tmp = tempfile::tempdir().unwrap();
    let ref_dir = tmp.path().join("ref");
    let donor_dir = tmp.path().join("donor");
    std::fs::create_dir_all(&ref_dir).unwrap();
    std::fs::create_dir_all(&donor_dir).unwrap();
    let raw = chunk(b"ucfb", &chunk(b"tern", &make_terrain(3, 16)));
    std::fs::write(ref_dir.join("map.lvl"), &raw).unwrap();
    std::fs::write(donor_dir.join("map.lvl"), &raw).unwrap();
    let ref_c = mock_census_for_file("ps2", "map.lvl", &digest(&raw));
    let donor_c = mock_census_for_file("pc", "map.lvl", &"0".repeat(64));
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
