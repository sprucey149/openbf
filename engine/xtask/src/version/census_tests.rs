//! Unit tests for version census.

use super::census_compare::{value_summary, FieldAtom};
use super::census_missions::{build_proto40_meta, build_proto50_meta, mission_facts_from_parsed};
use super::*;
use crate::json::Value;
use missiongen::lua40::{Op40, Proto40};
use missiongen::lua50_calls::{calls50_isolated, ProtoTree};
use missiongen::vm::{new_table, snapshot_tables, Call, TableKey, Val};
use mungefs::lua50::{LuaConst, Proto as Proto50};

fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len() + 3);
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    let pad = (4 - (payload.len() % 4)) % 4;
    out.resize(out.len() + pad, 0);
    out
}

#[test]
fn sublevels_direct_resources_and_plnp_are_walked_and_truncated_rejected() {
    let resource = chunk(b"entc", &chunk(b"TYPE", b"unit\0"));
    let mut lvl_body = chunk(&31u32.to_le_bytes(), &resource);
    lvl_body.extend(chunk(&42u32.to_le_bytes(), &resource));
    lvl_body.extend(&resource);
    let data = chunk(b"ucfb", &chunk(b"lvl_", &lvl_body));
    let rows = walk_resources(&data).unwrap();
    let scopes: Vec<Vec<u32>> = rows.iter().map(|r| r.scope.clone()).collect();
    let tags: Vec<[u8; 4]> = rows.iter().map(|r| r.tag).collect();
    assert_eq!(scopes, vec![vec![31], vec![42], vec![]]);
    assert_eq!(tags, vec![*b"entc"; 3]);

    let plnp = chunk(
        b"ucfb",
        &chunk(
            b"lvl_",
            &chunk(&31u32.to_le_bytes(), &chunk(b"plnp", &[1, 2, 3, 4])),
        ),
    );
    let plnp_rows = walk_resources(&plnp).unwrap();
    assert_eq!(plnp_rows.len(), 1);
    assert_eq!(plnp_rows[0].scope, vec![31]);
    assert_eq!(plnp_rows[0].tag, *b"plnp");
    assert_eq!(plnp_rows[0].payload, &[1, 2, 3, 4]);

    let mut bad = b"ucfb".to_vec();
    bad.extend_from_slice(&100u32.to_le_bytes());
    bad.extend_from_slice(b"abc");
    assert!(iter_chunks(&bad).is_err());
}

#[test]
fn addon_mission_tree_does_not_hide_the_base_install_and_paths_normalize() {
    let temp = tempfile::tempdir().unwrap();
    for rel in [
        "GameData/Data/_LVL_PC/mission.lvl",
        "GameData/AddOn/tat3/Data/_lvl_pc/mission.lvl",
    ] {
        let f = temp.path().join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(
            &f,
            if rel.contains("AddOn") {
                b"addon".as_slice()
            } else {
                b"base".as_slice()
            },
        )
        .unwrap();
    }
    let rows = input_files(temp.path(), None).unwrap();
    assert_eq!(rows, vec![("mission.lvl".into(), b"base".to_vec())]);
    assert_eq!(canonical_path("DATA/_LVL_PS2/SIDE/ALL.LVL"), "side/all.lvl");
    assert_eq!(canonical_path("data/_lvl_pc/SIDE/ALL.lvl"), "side/all.lvl");
}

#[test]
fn property_values_exclude_free_text_and_labels_but_preserve_tokens_numbers_and_names() {
    assert_eq!(
        safe_str("localized sentence is forbidden"),
        Value::Str("NM".into())
    );
    assert_eq!(
        safe_str("1.25, -2, 3e2"),
        Value::Arr(vec![Value::Float(1.25), Value::Int(-2), Value::Int(300)])
    );
    assert_eq!(
        safe_str("all_inf_rifleman"),
        Value::Str("all_inf_rifleman".into())
    );
    assert_eq!(safe_str(""), Value::Str(String::new()));
    assert_eq!(safe_val(&Val::Num(f64::NAN)), Value::Str("NM".into()));
    assert_eq!(
        safe_val(&Val::Unknown("dynamic".into())),
        Value::Str("NM".into())
    );
    assert!(mission_facts(b"not a Lua dump").is_err());

    let label = fnv1a_lowercase("Label");
    assert_eq!(
        property_value_val(label, "Stormtrooper"),
        Value::Str("NM".into())
    );
    assert_eq!(
        property_value_val(label, "Control Zone"),
        Value::Str("NM".into())
    );
    assert_eq!(
        property_value_val(fnv1a_lowercase("GeometryName"), "imp_inf_trooper"),
        Value::Str("imp_inf_trooper".into())
    );
    assert_eq!(
        property_value_val(fnv1a_lowercase("ControlSpeed"), "stand 1 .7 .2"),
        Value::Arr(vec![
            Value::Str("stand".into()),
            Value::Int(1),
            Value::Float(0.7),
            Value::Float(0.2),
        ])
    );
    assert_eq!(
        resource_name(b"construction create\0").unwrap(),
        "construction create"
    );
}

#[test]
fn repeated_properties_and_missing_are_separate() {
    let row = |props: Vec<(i64, Value)>| EntityRow {
        base: Value::Str("soldier".into()),
        file: "side/a.lvl".into(),
        kind: "entc".into(),
        name: "a".into(),
        ordinal: 0,
        properties: props,
        scope: vec![10],
    };
    let a = CensusDoc {
        source: SourceInfo {
            game: "bf1".into(),
            ..Default::default()
        },
        entities: vec![row(vec![
            (1, Value::Int(2)),
            (1, Value::Int(3)),
            (9, Value::Str("NM".into())),
        ])],
        ..Default::default()
    };
    let b = CensusDoc {
        source: SourceInfo {
            game: "bf1".into(),
            ..Default::default()
        },
        entities: vec![row(vec![
            (1, Value::Int(2)),
            (1, Value::Int(7)),
            (2, Value::Int(8)),
            (9, Value::Str("NM".into())),
        ])],
        ..Default::default()
    };
    let res = compare_docs(&a, &b).unwrap();
    assert_eq!(res.properties.compared, 2);
    assert_eq!(res.properties.changed, 1);
    assert_eq!(res.properties.unmeasured, 1);
    assert_eq!(res.properties.right_only, 1);
    assert_eq!(
        res.properties.differences[0].field,
        vec![FieldAtom::Int(1), FieldAtom::Int(1)]
    );
}

#[test]
fn mission_branch_and_missing_defaults_are_explicit() {
    let mut child = Proto40 {
        source: None,
        kstr: vec![],
        knum: vec![],
        protos: vec![],
        code: vec![],
    };
    let mut root = Proto40 {
        source: None,
        kstr: vec![Some("ScriptInit".into())],
        knum: vec![],
        protos: vec![child.clone()],
        code: vec![Op40::Closure as u32, Op40::SetGlobal as u32],
    };
    let calls = vec![
        Call {
            name: "SetUnitCount".into(),
            args: vec![Val::Num(1.0), Val::Num(20.0)],
            proto_id: 1,
        },
        Call {
            name: "AddUnitClass".into(),
            args: vec![Val::Num(1.0), Val::Str("unit".into())],
            proto_id: 1,
        },
        Call {
            name: "SetNumBirdTypes".into(),
            args: vec![Val::Num(8.0)],
            proto_id: 1,
        },
    ];
    let (paths, br, named) = build_proto40_meta(&root);
    let (facts, _, _, static_calls) =
        mission_facts_from_parsed("4.0".into(), &calls, 0, &paths, &br, &named).unwrap();
    assert_eq!(facts["units"], Value::obj([("1", Value::Int(20))]));
    assert_eq!(
        facts["classes"].get("1").unwrap().as_arr().unwrap()[0]
            .as_arr()
            .unwrap()[1],
        Value::Str("NM".into())
    );
    assert_eq!(facts["bird_count"], Value::Float(8.0));
    assert_eq!(static_calls[0].function, "ScriptInit");

    child.code = vec![Op40::Jmp as u32];
    root.protos = vec![child];
    let (paths2, br2, named2) = build_proto40_meta(&root);
    let (facts2, _, _, static_calls2) =
        mission_facts_from_parsed("4.0".into(), &calls, 0, &paths2, &br2, &named2).unwrap();
    assert_eq!(facts2["units"], Value::Str("NM".into()));
    assert_eq!(static_calls2[0].control_flow, "NM");
}

#[test]
fn dormant_prototype_does_not_change_startup_global() {
    let ins_abx = |op: u32, a: u32, bx: u32| op | (a << 24) | (bx << 6);
    let ins_abc = |op: u32, a: u32, b: u32, c: u32| op | (a << 24) | (b << 15) | (c << 6);
    // LOADK=1, GETGLOBAL=5, SETGLOBAL=7, CALL=25, CLOSURE=34
    let dormant = Proto50 {
        source: None,
        nups: 0,
        numparams: 0,
        is_vararg: 0,
        maxstack: 4,
        constants: vec![LuaConst::Str("TEAM".into()), LuaConst::Num(2.0)],
        code: vec![ins_abx(1, 0, 1), ins_abx(7, 0, 0)],
        protos: vec![],
    };
    let init = Proto50 {
        source: None,
        nups: 0,
        numparams: 0,
        is_vararg: 0,
        maxstack: 4,
        constants: vec![
            LuaConst::Str("SetUnitCount".into()),
            LuaConst::Str("TEAM".into()),
            LuaConst::Num(20.0),
        ],
        code: vec![
            ins_abx(5, 0, 0),
            ins_abx(5, 1, 1),
            ins_abx(1, 2, 2),
            ins_abc(25, 0, 3, 1),
        ],
        protos: vec![],
    };
    let root = Proto50 {
        source: None,
        nups: 0,
        numparams: 0,
        is_vararg: 0,
        maxstack: 4,
        constants: vec![
            LuaConst::Str("TEAM".into()),
            LuaConst::Num(1.0),
            LuaConst::Str("Dormant".into()),
            LuaConst::Str("ScriptInit".into()),
        ],
        code: vec![
            ins_abx(1, 0, 1),
            ins_abx(7, 0, 0),
            ins_abx(34, 0, 0),
            ins_abx(7, 0, 2),
            ins_abx(34, 0, 1),
            ins_abx(7, 0, 3),
        ],
        protos: vec![dormant, init],
    };
    let tree = ProtoTree::build(&root, 0);
    let mut globs = BTreeMap::new();
    let mut calls = Vec::new();
    calls50_isolated(&tree, tree.root_id(), &mut globs, &[], true, &mut calls);
    let (paths, br, named) = build_proto50_meta(&tree);
    let (facts, _, _, _) =
        mission_facts_from_parsed("5.0".into(), &calls, tree.root_id(), &paths, &br, &named)
            .unwrap();
    assert_eq!(facts["units"], Value::obj([("1", Value::Int(20))]));
}

#[test]
fn vm_snapshot_isolates_nested_tables_preserving_aliases() {
    let table = new_table();
    table
        .borrow_mut()
        .insert(TableKey::Str("team".into()), Val::Num(1.0));
    let mut globs = BTreeMap::new();
    globs.insert("table".into(), Val::Table(table.clone()));
    globs.insert("closure".into(), Val::Closure(7));
    let ups = vec![Val::Table(table.clone())];
    let (globs_copy, ups_copy) = snapshot_tables(&globs, &ups);
    let t_glob = globs_copy["table"].as_table().unwrap();
    let t_up = ups_copy[0].as_table().unwrap();
    assert!(std::rc::Rc::ptr_eq(t_glob, t_up));
    assert_eq!(globs_copy["closure"].as_closure(), Some(7));
    t_up.borrow_mut()
        .insert(TableKey::Str("team".into()), Val::Num(2.0));
    assert_eq!(
        table.borrow().get_str("team").and_then(Val::as_f64),
        Some(1.0)
    );
}

#[test]
fn unknown_subtree_is_not_a_missing_platform_value() {
    let a = BTreeMap::from([(
        vec![FieldAtom::Str("units".into())],
        Value::Str("NM".into()),
    )]);
    let b = BTreeMap::from([(
        vec![FieldAtom::Str("units".into()), FieldAtom::Str("1".into())],
        Value::Int(32),
    )]);
    let res = value_summary(vec![(Value::Arr(vec![]), a, b)]);
    assert_eq!(res.compared, 0);
    assert_eq!(res.left_only, 0);
    assert_eq!(res.right_only, 0);
    assert_eq!(res.unmeasured, 1);
}

#[test]
fn invalid_discs_and_empty_installs_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let err_empty = scan_doc(dir.path(), true).unwrap_err().to_string();
    assert!(err_empty.contains("no ucfb LVLs"), "got: {err_empty}");

    let bad_iso = dir.path().join("misleading.iso");
    std::fs::write(&bad_iso, vec![0u8; 40 * 2048]).unwrap();
    let err_fmt = disc_entries(&bad_iso).unwrap_err().to_string();
    assert!(err_fmt.contains("unknown disc format"), "got: {err_fmt}");

    let record = |name: &[u8], lba: u32, size: u32| -> Vec<u8> {
        let mut data = vec![0u8; 34 + name.len()];
        data[0] = data.len() as u8;
        data[2..6].copy_from_slice(&lba.to_le_bytes());
        data[10..14].copy_from_slice(&size.to_le_bytes());
        data[25] = 2;
        data[32] = name.len() as u8;
        data[33..33 + name.len()].copy_from_slice(name);
        data
    };
    let p = dir.path().join("disc");
    let mut data = vec![0u8; 40 * 2048];
    data[16 * 2048..16 * 2048 + 7].copy_from_slice(b"\x01CD001\x01");
    data[16 * 2048 + 158..16 * 2048 + 162].copy_from_slice(&20u32.to_le_bytes());
    data[16 * 2048 + 166..16 * 2048 + 170].copy_from_slice(&2048u32.to_le_bytes());
    let child = record(b"cycle", 20, 2048);
    data[20 * 2048..20 * 2048 + child.len()].copy_from_slice(&child);
    std::fs::write(&p, &data).unwrap();
    let err1 = disc_entries(&p).unwrap_err().to_string();
    assert!(err1.contains("cyclic ISO9660"), "got: {err1}");

    data[16 * 2048 + 158..16 * 2048 + 162].copy_from_slice(&50u32.to_le_bytes());
    std::fs::write(&p, &data).unwrap();
    let err2 = disc_entries(&p).unwrap_err().to_string();
    assert!(err2.contains("truncated disc extent"), "got: {err2}");
}
