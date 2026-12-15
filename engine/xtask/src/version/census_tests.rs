//! Unit tests for version census (ported from scripts/tests/test_version_census.py).

use super::census_compare::{value_summary, FieldAtom};
use super::census_missions::{build_proto40_meta, build_proto50_meta, mission_facts_from_parsed};
use super::*;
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
fn multiple_sublevels_and_direct_resource_are_not_dropped() {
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
}

#[test]
fn addon_mission_tree_does_not_hide_the_base_install() {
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
}

#[test]
fn binary_dynamic_planning_is_a_resource_inside_a_sublevel() {
    let data = chunk(
        b"ucfb",
        &chunk(
            b"lvl_",
            &chunk(&31u32.to_le_bytes(), &chunk(b"plnp", &[1, 2, 3, 4])),
        ),
    );
    let rows = walk_resources(&data).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].scope, vec![31]);
    assert_eq!(rows[0].tag, *b"plnp");
    assert_eq!(rows[0].payload, &[1, 2, 3, 4]);
}

#[test]
fn truncated_size_rejected() {
    let mut bad = b"ucfb".to_vec();
    bad.extend_from_slice(&100u32.to_le_bytes());
    bad.extend_from_slice(b"abc");
    assert!(iter_chunks(&bad).is_err());
}

#[test]
fn values_exclude_free_text_but_preserve_numbers_and_names() {
    assert_eq!(
        safe_str("localized sentence is forbidden"),
        PyJson::Str("NM".into())
    );
    assert_eq!(
        safe_str("1.25, -2, 3e2"),
        PyJson::Arr(vec![PyJson::Float(1.25), PyJson::Int(-2), PyJson::Int(300),])
    );
    assert_eq!(
        safe_str("all_inf_rifleman"),
        PyJson::Str("all_inf_rifleman".into())
    );
    assert_eq!(safe_val(&Val::Num(f64::NAN)), PyJson::Str("NM".into()));
}

#[test]
fn a_one_word_label_is_text_not_a_name() {
    let label = fnv1a_lowercase("Label");
    assert_eq!(
        property_value(label, "Stormtrooper"),
        PyJson::Str("NM".into())
    );
    assert_eq!(
        property_value(fnv1a_lowercase("GeometryName"), "imp_inf_trooper"),
        PyJson::Str("imp_inf_trooper".into())
    );
}

#[test]
fn repeated_properties_and_missing_are_separate() {
    let row = |props: Vec<PyJson>| -> PyJson {
        PyJson::obj([
            ("file", PyJson::Str("side/a.lvl".into())),
            ("scope", PyJson::Arr(vec![PyJson::Int(10)])),
            ("kind", PyJson::Str("entc".into())),
            ("name", PyJson::Str("a".into())),
            ("ordinal", PyJson::Int(0)),
            ("base", PyJson::Str("soldier".into())),
            ("properties", PyJson::Arr(props)),
        ])
    };
    let p = |k: i64, v: PyJson| PyJson::Arr(vec![PyJson::Int(k), v]);
    let a = PyJson::obj([
        ("source", PyJson::obj([("game", PyJson::Str("bf1".into()))])),
        (
            "entities",
            PyJson::Arr(vec![row(vec![
                p(1, PyJson::Int(2)),
                p(1, PyJson::Int(3)),
                p(9, PyJson::Str("NM".into())),
            ])]),
        ),
        ("missions", PyJson::Arr(vec![])),
        ("content", PyJson::Arr(vec![])),
    ]);
    let b = PyJson::obj([
        ("source", PyJson::obj([("game", PyJson::Str("bf1".into()))])),
        (
            "entities",
            PyJson::Arr(vec![row(vec![
                p(1, PyJson::Int(2)),
                p(1, PyJson::Int(7)),
                p(2, PyJson::Int(8)),
                p(9, PyJson::Str("NM".into())),
            ])]),
        ),
        ("missions", PyJson::Arr(vec![])),
        ("content", PyJson::Arr(vec![])),
    ]);
    let res = compare(&a, &b).unwrap();
    let props = res.get("properties").unwrap();
    assert_eq!(props.get("compared"), Some(&PyJson::Int(2)));
    assert_eq!(props.get("changed"), Some(&PyJson::Int(1)));
    assert_eq!(props.get("unmeasured"), Some(&PyJson::Int(1)));
    assert_eq!(props.get("right_only"), Some(&PyJson::Int(1)));
    assert_eq!(
        props.get("differences").unwrap().as_arr().unwrap()[0].get("field"),
        Some(&PyJson::Arr(vec![PyJson::Int(1), PyJson::Int(1)]))
    );
}

#[test]
fn mission_dynamic_unknown_not_equality() {
    assert_eq!(
        safe_val(&Val::Unknown("dynamic".into())),
        PyJson::Str("NM".into())
    );
    assert!(mission_facts(b"not a Lua dump").is_err());
}

#[test]
fn typed_property_tokens_and_resource_spaces() {
    assert_eq!(
        property_value(fnv1a_lowercase("ControlSpeed"), "stand 1 .7 .2"),
        PyJson::Arr(vec![
            PyJson::Str("stand".into()),
            PyJson::Int(1),
            PyJson::Float(0.7),
            PyJson::Float(0.2),
        ])
    );
    assert_eq!(
        property_value(fnv1a_lowercase("Label"), "Control Zone"),
        PyJson::Str("NM".into())
    );
    assert_eq!(
        resource_name(b"construction create\0").unwrap(),
        "construction create"
    );
    assert_eq!(safe_str(""), PyJson::Str(String::new()));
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
    assert_eq!(facts["units"], PyJson::obj([("1", PyJson::Int(20))]));
    assert_eq!(
        facts["classes"].get("1").unwrap().as_arr().unwrap()[0]
            .as_arr()
            .unwrap()[1],
        PyJson::Str("NM".into())
    );
    assert_eq!(facts["bird_count"], PyJson::Float(8.0));
    assert_eq!(
        static_calls[0].get("function"),
        Some(&PyJson::Str("ScriptInit".into()))
    );

    child.code = vec![Op40::Jmp as u32];
    root.protos = vec![child];
    let (paths2, br2, named2) = build_proto40_meta(&root);
    let (facts2, _, _, static_calls2) =
        mission_facts_from_parsed("4.0".into(), &calls, 0, &paths2, &br2, &named2).unwrap();
    assert_eq!(facts2["units"], PyJson::Str("NM".into()));
    assert_eq!(
        static_calls2[0].get("control_flow"),
        Some(&PyJson::Str("NM".into()))
    );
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
    assert_eq!(facts["units"], PyJson::obj([("1", PyJson::Int(20))]));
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
        PyJson::Str("NM".into()),
    )]);
    let b = BTreeMap::from([(
        vec![FieldAtom::Str("units".into()), FieldAtom::Str("1".into())],
        PyJson::Int(32),
    )]);
    let res = value_summary(vec![(PyJson::Arr(vec![]), a, b)]);
    assert_eq!(res.get("compared"), Some(&PyJson::Int(0)));
    assert_eq!(res.get("left_only"), Some(&PyJson::Int(0)));
    assert_eq!(res.get("right_only"), Some(&PyJson::Int(0)));
    assert_eq!(res.get("unmeasured"), Some(&PyJson::Int(1)));
}

#[test]
fn unknown_disc_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("misleading.iso");
    std::fs::write(&p, vec![0u8; 40 * 2048]).unwrap();
    let err = disc_entries(&p).unwrap_err().to_string();
    assert!(err.contains("unknown disc format"), "got: {err}");
}

#[test]
fn cyclic_iso_and_truncated_extent_rejected() {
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
    let dir = tempfile::tempdir().unwrap();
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

#[test]
fn unknown_install_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let err = scan(dir.path(), true).unwrap_err().to_string();
    assert!(err.contains("no ucfb LVLs"), "got: {err}");
}

#[test]
fn iso_directory_extent_and_case_normalization() {
    assert_eq!(canonical_path("DATA/_LVL_PS2/SIDE/ALL.LVL"), "side/all.lvl");
    assert_eq!(canonical_path("data/_lvl_pc/SIDE/ALL.lvl"), "side/all.lvl");
}
