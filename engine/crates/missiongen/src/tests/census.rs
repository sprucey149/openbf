//! Port of missiongen-applicable tests from scripts/tests/test_version_census.py.
//!
//! Offline multi-platform census diffing cases from test_version_census.py
//! (walk_resources, safe_value, property_value, compare, _value_summary,
//! static mission_facts analyzer, scan), test_version_geometry.py, and
//! test_version_sky.py have no missiongen counterpart; their runtime/bake
//! format readers live in mungefs.

use super::unique_temp_dir;
use crate::build::parse_script_bytes;
use crate::census::{canonical_path, iter_chunks, read_mission_lvl};
use crate::facts::facts_from_calls;
use crate::lua50_calls::{calls50_isolated, ProtoTree};
use crate::vm::{new_table, snapshot_tables, TableKey, Val};
use mungefs::lua50::{LuaConst, Proto};
use std::collections::BTreeMap;
use std::rc::Rc;

fn enc_abx(op: u32, a: u32, bx: u32) -> u32 {
    op | (a << 24) | (bx << 6)
}

fn enc_abc(op: u32, a: u32, b: u32, c: u32) -> u32 {
    op | (a << 24) | (b << 15) | (c << 6)
}

#[test]
fn addon_mission_tree_does_not_hide_the_base_install() {
    let dir = unique_temp_dir("addon-tree");
    let base = dir.join("GameData/Data/_LVL_PC/mission.lvl");
    let addon = dir.join("GameData/AddOn/tat3/Data/_lvl_pc/mission.lvl");
    std::fs::create_dir_all(base.parent().unwrap()).unwrap();
    std::fs::create_dir_all(addon.parent().unwrap()).unwrap();
    std::fs::write(&base, b"base").unwrap();
    std::fs::write(&addon, b"addon").unwrap();

    let got = read_mission_lvl(&dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(got, b"base");
}

#[test]
fn truncated_chunk_size_rejected() {
    let mut raw = Vec::new();
    raw.extend_from_slice(b"ucfb");
    raw.extend_from_slice(&100u32.to_le_bytes());
    raw.extend_from_slice(b"abc");
    assert!(iter_chunks(&raw).is_err());
}

#[test]
fn invalid_lua_dump_returns_none_or_err() {
    // Non-Lua bytes are rejected as None (no Lua signature).
    assert!(parse_script_bytes(b"not a Lua dump").unwrap().is_none());
    // Truncated Lua 4.0 and Lua 5.0 dumps return Err.
    assert!(parse_script_bytes(b"\x1bLua\x40\x01").is_err());
    assert!(parse_script_bytes(b"\x1bLua\x50\x01").is_err());
}

#[test]
fn dormant_prototype_does_not_change_startup_global() {
    // Lua 5.0 opcodes: LOADK=1, GETGLOBAL=5, SETGLOBAL=7, CALL=25, CLOSURE=34.
    let dormant = Proto {
        source: None,
        nups: 0,
        numparams: 0,
        is_vararg: 0,
        maxstack: 2,
        code: vec![enc_abx(1, 0, 1), enc_abx(7, 0, 0)],
        constants: vec![LuaConst::Str("TEAM".to_owned()), LuaConst::Num(2.0)],
        protos: vec![],
    };
    let init = Proto {
        source: None,
        nups: 0,
        numparams: 0,
        is_vararg: 0,
        maxstack: 4,
        code: vec![
            enc_abx(5, 0, 0),
            enc_abx(5, 1, 1),
            enc_abx(1, 2, 2),
            enc_abc(25, 0, 3, 1),
        ],
        constants: vec![
            LuaConst::Str("SetUnitCount".to_owned()),
            LuaConst::Str("TEAM".to_owned()),
            LuaConst::Num(20.0),
        ],
        protos: vec![],
    };
    let root = Proto {
        source: None,
        nups: 0,
        numparams: 0,
        is_vararg: 0,
        maxstack: 4,
        code: vec![
            enc_abx(1, 0, 1),
            enc_abx(7, 0, 0),
            enc_abx(34, 0, 0),
            enc_abx(7, 0, 2),
            enc_abx(34, 0, 1),
            enc_abx(7, 0, 3),
        ],
        constants: vec![
            LuaConst::Str("TEAM".to_owned()),
            LuaConst::Num(1.0),
            LuaConst::Str("Dormant".to_owned()),
            LuaConst::Str("ScriptInit".to_owned()),
        ],
        protos: vec![dormant, init],
    };

    let tree = ProtoTree::build(&root, 0);
    let mut globs = BTreeMap::new();
    let mut seq = Vec::new();
    calls50_isolated(&tree, tree.root_id(), &mut globs, &[], true, &mut seq);
    let facts = facts_from_calls(&seq).unwrap();
    assert_eq!(facts.units.get(&1), Some(&20));
    assert!(!facts.units.contains_key(&2));
}

#[test]
fn vm_snapshot_isolates_nested_tables_preserving_aliases() {
    let table = new_table();
    table
        .borrow_mut()
        .insert(TableKey::Str("team".to_owned()), Val::Num(1.0));
    let mut globs = BTreeMap::new();
    globs.insert("table".to_owned(), Val::Table(Rc::clone(&table)));
    globs.insert("closure".to_owned(), Val::Closure(7));
    let ups = vec![Val::Table(Rc::clone(&table))];

    let (globs_copy, ups_copy) = snapshot_tables(&globs, &ups);
    let g_tbl = globs_copy["table"].as_table().unwrap();
    let u_tbl = ups_copy[0].as_table().unwrap();
    assert!(
        Rc::ptr_eq(g_tbl, u_tbl),
        "aliased tables must stay aliased in snapshot"
    );
    assert!(
        !Rc::ptr_eq(g_tbl, &table),
        "snapshot must isolate from original table"
    );
    assert_eq!(globs_copy["closure"].as_closure(), Some(7));

    u_tbl
        .borrow_mut()
        .insert(TableKey::Str("team".to_owned()), Val::Num(2.0));
    assert_eq!(
        g_tbl.borrow().get_str("team").and_then(Val::as_int),
        Some(2)
    );
    assert_eq!(
        table.borrow().get_str("team").and_then(Val::as_int),
        Some(1)
    );
}

#[test]
fn unknown_disc_rejected() {
    let dir = unique_temp_dir("unknown-disc");
    let path = dir.join("misleading.iso");
    std::fs::write(&path, vec![0u8; 40 * 2048]).unwrap();
    let err = read_mission_lvl(&path).unwrap_err().to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.contains("unknown disc format"),
        "expected unknown disc format error, got: {err}"
    );
}

#[test]
fn cyclic_iso_and_truncated_extent_rejected() {
    fn dir_record(name: &[u8], lba: u32, size: u32) -> Vec<u8> {
        let mut data = vec![0u8; 34 + name.len()];
        data[0] = data.len() as u8;
        data[2..6].copy_from_slice(&lba.to_le_bytes());
        data[10..14].copy_from_slice(&size.to_le_bytes());
        data[25] = 2;
        data[32] = name.len() as u8;
        data[33..33 + name.len()].copy_from_slice(name);
        data
    }

    let dir = unique_temp_dir("iso-bounds");
    let path = dir.join("disc");
    let mut data = vec![0u8; 40 * 2048];
    data[16 * 2048..16 * 2048 + 7].copy_from_slice(b"\x01CD001\x01");
    data[16 * 2048 + 158..16 * 2048 + 162].copy_from_slice(&20u32.to_le_bytes());
    data[16 * 2048 + 166..16 * 2048 + 170].copy_from_slice(&2048u32.to_le_bytes());
    let child = dir_record(b"cycle", 20, 2048);
    data[20 * 2048..20 * 2048 + child.len()].copy_from_slice(&child);
    std::fs::write(&path, &data).unwrap();
    // Cyclic directory does not loop forever and fails to find MISSION.LVL.
    let err = read_mission_lvl(&path).unwrap_err().to_string();
    assert!(err.contains("expected one base MISSION.LVL"), "{err}");

    // Truncated extent (LBA 50 in a 40-sector image) fails cleanly.
    data[16 * 2048 + 158..16 * 2048 + 162].copy_from_slice(&50u32.to_le_bytes());
    std::fs::write(&path, &data).unwrap();
    assert!(read_mission_lvl(&path).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_install_dir_rejected() {
    let dir = unique_temp_dir("empty-install");
    let err = read_mission_lvl(&dir).unwrap_err().to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.contains("MISSION.LVL"),
        "expected missing MISSION.LVL error, got: {err}"
    );
}

#[test]
fn iso_directory_extent_and_case_normalization() {
    assert_eq!(canonical_path("DATA/_LVL_PS2/SIDE/ALL.LVL"), "side/all.lvl");
    assert_eq!(canonical_path("data/_lvl_pc/SIDE/ALL.lvl"), "side/all.lvl");
}
