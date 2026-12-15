//! The old scripts/tests/test_pc_inputs.py InputPolicy cases (the content
//! readers; the rebake.sh cases are in tests/rebake_sh.rs).

use super::content::*;
use super::testing::*;
use std::path::Path;

fn geometry(platform: &[u8; 4]) -> Vec<u8> {
    chunk(
        b"ucfb",
        &chunk(b"modl", &chunk(b"segm", &chunk(platform, &[0; 4]))),
    )
}

fn console_tree(root: &Path) {
    write(&root.join("CORE.LVL"), &chunk(b"ucfb", b""));
    write(&root.join("SHELL.LVL"), &chunk(b"ucfb", b""));
    write(&root.join("INGAME.LVL"), &geometry(b"_PS2"));
}

fn pc_tree(root: &Path) {
    console_tree(root);
    write(&root.join("INGAME.LVL"), &geometry(b"VBUF"));
}

#[test]
fn console_content_and_pc_refusal() {
    let t = Temp::new("console");
    pc_tree(t.path());
    assert_eq!(pc_game(t.path()), Some("bf2"));
    assert!(!is_ps2_bf2_tree(t.path()));
    console_tree(t.path());
    assert!(is_ps2_bf2_tree(t.path()));
    assert_eq!(pc_game(t.path()), None);
    assert!(MISSING_CONSOLE_BF2.contains("add a PS2 BF2 disc"));
}

#[test]
fn a_pc_bf1_tree_is_bf1_and_no_tree_is_nothing() {
    let t = Temp::new("pc_bf1");
    tree(t.path(), "bf1", "pc");
    assert_eq!(pc_game(t.path()), Some("bf1"));
    assert_eq!(pc_game(&t.path().join("missing")), None);
    // An Xbox tree has PC-shaped geometry and still is not a PC install.
    let x = Temp::new("xbox_tree");
    tree(x.path(), "bf2", "xbox");
    assert_eq!(pc_game(x.path()), None);
    assert_eq!(
        geometry_platform(&x.path().join("INGAME.LVL")),
        Some("xbox")
    );
}

#[test]
fn truncated_lvl_and_tag_inside_payload_are_not_platform_evidence() {
    let t = Temp::new("truncated");
    let path = t.path().join("ingame.lvl");
    let mut cut = geometry(b"_PS2");
    cut.pop();
    let cases: [Vec<u8>; 4] = [
        [b"_PS2".as_slice(), &[0; 4]].concat(),
        chunk(b"ucfb", &chunk(b"tex_", b"_PS2")),
        cut,
        b"ucfb\xff\xff\xff\xff".to_vec(),
    ];
    for data in cases {
        std::fs::write(&path, &data).unwrap();
        assert!(!is_ps2_lvl(&path), "{data:?}");
    }
    std::fs::write(&path, geometry(b"_PS2")).unwrap();
    assert!(is_ps2_lvl(&path));
}

#[test]
fn an_early_answer_stands_before_a_later_truncated_chunk() {
    // The old reader walked chunks lazily: PS2 geometry ahead of a broken
    // chunk in the same list still counts; a broken chunk read first does not.
    let t = Temp::new("lazy");
    let path = t.path().join("a.lvl");
    let mut segm = chunk(b"_PS2", &[0; 4]);
    segm.extend_from_slice(b"brok\x40\0\0\0");
    std::fs::write(
        &path,
        chunk(b"ucfb", &chunk(b"modl", &chunk(b"segm", &segm))),
    )
    .unwrap();
    assert!(is_ps2_lvl(&path));
    let mut body = chunk(b"modl", &chunk(b"segm", &chunk(b"_PS2", &[0; 4])));
    body.extend_from_slice(b"brok\x40\0\0\0");
    std::fs::write(&path, chunk(b"ucfb", &body)).unwrap();
    assert!(!is_ps2_lvl(&path));
}

#[test]
fn missing_bf1_reference_is_explicit() {
    let t = Temp::new("bf1ref");
    assert!(!has_ps2_bf1_reference(t.path()));
    assert!(MISSING_BF1_REFERENCE.contains("BF1 PS2 gameplay input"));
    tree(t.path(), "bf1", "ps2");
    assert!(has_ps2_bf1_reference(t.path()));
}

#[test]
fn iso_identified_by_contents_and_hostile_extents() {
    use launcher::pipeline::scan::GameId;
    use launcher::sources::ps2_disc_game;
    let t = Temp::new("iso");
    let path = t.path().join("not-a-game-name.dat");
    iso_image(&path, "bf2", "PLAYSTATION");
    let original = std::fs::read(&path).unwrap();
    assert_eq!(ps2_disc_game(&path), Some(GameId::Bf2));
    for offset in [16 * SECTOR + 166, 20 * SECTOR + 10, 20 * SECTOR + 2] {
        let mut data = original.clone();
        data[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        std::fs::write(&path, &data).unwrap();
        assert_eq!(ps2_disc_game(&path), None, "word at {offset}");
    }
    for size in [0, 16 * SECTOR, 16 * SECTOR + 156, 21 * SECTOR] {
        std::fs::write(&path, &original[..size]).unwrap();
        assert_eq!(ps2_disc_game(&path), None, "cut at {size}");
    }
    std::fs::write(&path, b"XBOX_DVD_LAYOUT_TOOL_SIG").unwrap();
    assert_eq!(ps2_disc_game(&path), None);
}
