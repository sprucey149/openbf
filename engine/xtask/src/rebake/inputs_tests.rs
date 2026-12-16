//! The old scripts/tests/test_input_scan.py and test_input_matrix.py cases
//! that still apply: the choice rules, the bake env and the shell lines.
//! Recognition itself is the launcher's, tested in its own crate.

use super::inputs::plan as choose;
use super::inputs::*;
use super::testing::*;
use launcher::config::Platform;
use launcher::pipeline::scan::GameId;
use std::path::{Path, PathBuf};

fn p(s: &str) -> PathBuf {
    std::env::temp_dir().join("xtask_rebake_plan").join(s)
}

fn found(games: &[(GameId, Platform, &str)], dlc: &[(&str, &'static str)]) -> Found {
    Found {
        games: games.iter().map(|(g, pl, s)| (*g, *pl, p(s))).collect(),
        dlc: dlc.iter().map(|(s, pl)| (p(s), *pl)).collect(),
    }
}

fn env_of(plan: &Plan) -> Vec<(String, PathBuf)> {
    plan.bake_env()
}

fn names(plan: &Plan) -> Vec<String> {
    env_of(plan).into_iter().map(|(n, _)| n).collect()
}

const B1: GameId = GameId::Bf1;
const B2: GameId = GameId::Bf2;
const PS2: Platform = Platform::Ps2;
const XB: Platform = Platform::Xbox;
const PC: Platform = Platform::Pc;

#[test]
fn two_ps2_discs_tell_the_bake_only_the_bf2_disc() {
    let plan = choose(
        &found(&[(B1, PS2, "a"), (B2, PS2, "b")], &[]),
        [None, None],
        &p("x"),
    );
    assert_eq!(env_of(&plan), vec![("BF2_CONSOLE_ISO".to_owned(), p("b"))]);
    assert!(!plan.pc_only());
}

#[test]
fn the_first_of_two_copies_is_used() {
    let plan = choose(
        &found(&[(B1, PS2, "a"), (B1, PS2, "b"), (B2, PS2, "c")], &[]),
        [None, None],
        &p("x"),
    );
    assert_eq!(plan.bf1.gameplay.as_ref().unwrap().path, p("a"));
}

#[test]
fn two_pc_installs_ignore_an_old_extraction() {
    let trees = [Some(p("t1")), Some(p("t2"))];
    let plan = choose(
        &found(&[(B1, PC, "pc1"), (B2, PC, "pc2")], &[]),
        trees,
        &p("x"),
    );
    assert_eq!(
        env_of(&plan),
        vec![
            ("OPENBF_PC_ONLY".to_owned(), PathBuf::from("1")),
            ("OPENBF_BF1_TREE".to_owned(), p("pc1")),
            ("OPENBF_BF2_TREE".to_owned(), p("pc2")),
        ]
    );
    assert!(plan.bf1.visual.is_empty() && plan.bf2.visual.is_empty());
}

#[test]
fn a_pc_bf2_alone_is_a_bf2_only_build() {
    let plan = choose(&found(&[(B2, PC, "pc2")], &[]), [None, None], &p("x"));
    assert_eq!(
        names(&plan),
        ["OPENBF_PC_ONLY", "OPENBF_HAS_BF1", "OPENBF_BF2_TREE"]
    );
    // An extraction of BF1 is a BF1 input, so the PC BF2 is then only a donor.
    let plan2 = plan_with_tree(&found(&[(B2, PC, "pc2")], &[]), [Some(p("t1")), None]);
    assert!(plan2.bf2.gameplay.is_none());
    assert_eq!(names(&plan2), ["PC2"]);
}

fn plan_with_tree(found: &Found, trees: [Option<PathBuf>; 2]) -> Plan {
    choose(found, trees, &p("x"))
}

#[test]
fn a_pc_bf2_beside_a_bf1_disc_only_lends_textures() {
    let plan = choose(
        &found(&[(B1, PS2, "a"), (B2, PC, "pc2")], &[]),
        [None, None],
        &p("x"),
    );
    assert!(plan.bf2.gameplay.is_none());
    assert_eq!(env_of(&plan), vec![("PC2".to_owned(), p("pc2"))]);
}

#[test]
fn a_pc_bf1_is_primary_without_a_console_bf1() {
    let plan = choose(
        &found(&[(B1, PC, "pc1"), (B2, PS2, "b")], &[]),
        [None, None],
        &p("x"),
    );
    assert_eq!(
        env_of(&plan),
        vec![
            ("OPENBF_BF1_TREE".to_owned(), p("pc1")),
            ("BF2_CONSOLE_ISO".to_owned(), p("b")),
        ]
    );
    // A second PC BF1 lends its textures.
    let plan = plan_with_tree(
        &found(&[(B1, PC, "pc1"), (B1, PC, "pc1b"), (B2, PS2, "b")], &[]),
        [None, None],
    );
    assert_eq!(names(&plan), ["OPENBF_BF1_TREE", "PC1", "BF2_CONSOLE_ISO"]);
}

#[test]
fn xbox_is_primary_only_without_ps2_and_otherwise_a_donor() {
    let x = p("x");
    let plan = choose(
        &found(&[(B1, XB, "x1"), (B2, XB, "x2")], &[]),
        [None, None],
        &x,
    );
    assert_eq!(
        env_of(&plan),
        vec![
            ("OPENBF_BF1_TREE".to_owned(), xbox_tree(&x, B1)),
            ("OPENBF_BF2_TREE".to_owned(), xbox_tree(&x, B2)),
            ("BF2_XBOX_DISC".to_owned(), p("x2")),
        ]
    );
    let plan = choose(
        &found(
            &[
                (B1, PS2, "a"),
                (B1, XB, "x1"),
                (B2, PS2, "b"),
                (B2, PC, "pc2"),
                (B2, XB, "x2"),
            ],
            &[],
        ),
        [None, None],
        &x,
    );
    assert_eq!(
        env_of(&plan),
        vec![
            ("XB1".to_owned(), xbox_tree(&x, B1)),
            ("PC2".to_owned(), p("pc2")),
            ("XB2".to_owned(), xbox_tree(&x, B2)),
            ("BF2_CONSOLE_ISO".to_owned(), p("b")),
        ]
    );
}

#[test]
fn an_extraction_stands_in_for_a_disc_before_xbox() {
    let plan = choose(
        &found(&[(B1, XB, "x1"), (B2, PS2, "b")], &[]),
        [Some(p("t1")), None],
        &p("x"),
    );
    assert_eq!(plan.bf1.gameplay.as_ref().unwrap().kind, Kind::Ps2Extracted);
    assert_eq!(names(&plan), ["XB1", "BF2_CONSOLE_ISO"]);
}

#[test]
fn dlc_prefers_ps2_heroes_and_borrows_pc_textures() {
    let base = [(B1, PS2, "a"), (B2, PS2, "b")];
    let plan = choose(
        &found(&base, &[("pc", "pc"), ("ps2", "ps2")]),
        [None, None],
        &p("x"),
    );
    assert_eq!(
        (plan.dlc.clone(), plan.dlc_donor.clone()),
        (Some(p("ps2")), Some(p("pc")))
    );
    assert_eq!(names(&plan)[1..], ["OPENBF_DLC_DIR", "OPENBF_DLC_DONOR"]);
    let plan = plan_with_tree(&found(&base, &[("a", "pc"), ("b", "pc")]), [None, None]);
    assert_eq!(
        (plan.dlc.clone(), plan.dlc_donor.clone()),
        (Some(p("a")), None)
    );
    let plan = plan_with_tree(&found(&base, &[]), [None, None]);
    assert!(!names(&plan).iter().any(|n| n.starts_with("OPENBF_DLC")));
}

#[test]
fn shell_quote_matches_shlex() {
    assert_eq!(shell_quote(b"/a/b-c_d.iso"), b"/a/b-c_d.iso");
    assert_eq!(shell_quote(b""), b"''");
    assert_eq!(shell_quote(b"a b"), b"'a b'");
    assert_eq!(shell_quote(b"it's"), b"'it'\"'\"'s'");
    assert_eq!(shell_quote(b"$x"), b"'$x'");
}

#[test]
fn shell_lines_leave_out_an_xbox_donor_never_extracted() {
    let t = Temp::new("lines");
    let x = t.path().join("extracted");
    let plan = choose(
        &found(
            &[
                (B1, PS2, "a"),
                (B1, XB, "x1"),
                (B2, PS2, "b"),
                (B2, XB, "x2"),
            ],
            &[],
        ),
        [None, None],
        &x,
    );
    std::fs::create_dir_all(xbox_tree(&x, B2)).unwrap();
    let text = String::from_utf8(shell_lines(&plan)).unwrap();
    let names: Vec<&str> = text.lines().map(|l| l.split('=').next().unwrap()).collect();
    assert_eq!(names, ["SCAN_XB2", "SCAN_BF2_CONSOLE_ISO"]);
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_text_is_passed_as_its_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/d/bad-\xff dir"));
    assert_eq!(shell_quote(&shell_bytes(path)), b"'/d/bad-\xff dir'");
}

#[test]
fn backslashes_become_forward_slashes() {
    assert_eq!(shell_bytes(Path::new("C:\\iso\\a.iso")), b"C:/iso/a.iso");
}

// Through the launcher's scan: what the shell gets for real folders.

// The launcher reads disc images named .iso, .xiso or .img only; the old
// Python scan read any file name.
#[test]
fn scanned_ps2_discs_by_content_not_name() {
    let t = Temp::new("scan_ps2");
    let iso = t.path().join("iso");
    iso_image(&iso.join("SWBF1.iso"), "bf2", "PLAYSTATION");
    iso_image(&iso.join("renamed.img"), "bf1", "PLAYSTATION");
    let (plan, _) = scan(std::slice::from_ref(&iso), &t.path().join("extracted"));
    assert_eq!(plan.bf1.gameplay.unwrap().path, iso.join("renamed.img"));
    assert_eq!(plan.bf2.gameplay.unwrap().path, iso.join("SWBF1.iso"));
}

#[test]
fn scanned_pc_installs_and_dlc() {
    let t = Temp::new("scan_pc");
    let iso = t.path().join("iso");
    let pc1 = pc_install(&iso.join("one"), "bf1");
    let pc2 = pc_install(&iso.join("two"), "bf2");
    let ps2 = dlc_folder(&iso.join("b-ps2"), &HEROES, b"_PS2");
    let pc = dlc_folder(&iso.join("a-pc"), &HEROES, b"VBUF");
    let extracted = t.path().join("extracted");
    tree(&extracted.join("bf1/lvl/DATA/_LVL_PS2"), "bf1", "ps2");
    let (plan, scans) = scan(&[iso], &extracted);
    assert!(plan.pc_only(), "{:?}", summary(&plan, &scans));
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap();
    let tree_of = |g: &GamePlan| canon(&g.gameplay.as_ref().unwrap().path);
    assert_eq!(
        (tree_of(&plan.bf1), tree_of(&plan.bf2)),
        (canon(&pc1), canon(&pc2))
    );
    let dlc = (
        plan.dlc.as_deref().map(canon),
        plan.dlc_donor.as_deref().map(canon),
    );
    assert_eq!(
        dlc.0.as_deref().map(|d| d.starts_with(canon(&ps2))),
        Some(true)
    );
    assert_eq!(
        dlc.1.as_deref().map(|d| d.starts_with(canon(&pc))),
        Some(true)
    );
}

#[cfg(unix)]
#[test]
fn scanned_links_are_followed_and_a_loop_ends() {
    let t = Temp::new("scan_links");
    let iso = t.path().join("iso");
    std::fs::create_dir_all(iso.join("loop")).unwrap();
    let disc = iso_image(&t.path().join("store/disc.bin"), "bf2", "PLAYSTATION");
    std::os::unix::fs::symlink(&disc, iso.join("link.iso")).unwrap();
    std::os::unix::fs::symlink(&iso, iso.join("loop/back")).unwrap();
    let (plan, _) = scan(std::slice::from_ref(&iso), &t.path().join("extracted"));
    let used = plan.bf2.gameplay.unwrap().path;
    assert_eq!(
        std::fs::canonicalize(used).unwrap(),
        std::fs::canonicalize(disc).unwrap()
    );
}

#[test]
fn a_summary_names_what_was_chosen() {
    let t = Temp::new("summary");
    let iso = t.path().join("iso");
    iso_image(&iso.join("a.iso"), "bf1", "PLAYSTATION");
    let (plan, scans) = scan(&[iso], &t.path().join("extracted"));
    let lines = summary(&plan, &scans);
    assert_eq!(lines[0], "Inputs (recognized by content):");
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("  BF1 gameplay: PS2 disc")),
        "{lines:?}"
    );
    assert!(lines.contains(&"  BF2 gameplay: NONE".to_owned()));
    assert!(lines.contains(&"  DLC: absent (optional)".to_owned()));
}

#[test]
fn scanned_xbox_discs_are_primary_without_ps2() {
    let t = Temp::new("scan_xbox");
    let iso = t.path().join("iso");
    xbox_image(&iso.join("x1.iso"), "bf1");
    let x2 = xbox_image(&iso.join("x2.xiso"), "bf2");
    let extracted = t.path().join("extracted");
    let (plan, _) = scan(&[iso], &extracted);
    let names: Vec<String> = plan.bake_env().into_iter().map(|(n, _)| n).collect();
    assert_eq!(
        names,
        ["OPENBF_BF1_TREE", "OPENBF_BF2_TREE", "BF2_XBOX_DISC"]
    );
    assert_eq!(plan.bf2.gameplay.unwrap().path, x2);
}

#[test]
fn no_correction_table_names_a_private_file() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../crates/manifest/data/gameplay/corrections-v1");
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(&path).unwrap();
            assert!(!text.contains("private_file"), "{path:?}");
        }
    }
}

#[test]
fn dlc_heroes_without_an_addon_script_are_still_found() {
    let t = Temp::new("loose_dlc");
    let iso = t.path().join("iso");
    let heroes = dlc_folder(&iso.join("heroes"), &HEROES, b"VBUF");
    std::fs::remove_file(heroes.join("addme.script")).unwrap();
    pc_install(&iso.join("pc2"), "bf2");
    let (plan, scans) = scan(std::slice::from_ref(&iso), &t.path().join("extracted"));
    assert_eq!(
        plan.dlc.as_deref(),
        Some(heroes.as_path()),
        "{:?}",
        summary(&plan, &scans)
    );
    assert_eq!(loose_dlc(&scans[0]), vec![heroes.clone()]);
}

#[test]
fn a_large_file_the_scan_skips_is_named_in_the_summary() {
    let t = Temp::new("ignored_root");
    let iso = t.path().join("iso");
    iso_image(&iso.join("a.iso"), "bf1", "PLAYSTATION");
    std::fs::write(iso.join("disc.bin"), vec![0u8; 17 * 2048]).unwrap();
    std::fs::write(iso.join("notes.txt"), b"small").unwrap();
    let (plan, scans) = scan(std::slice::from_ref(&iso), &t.path().join("extracted"));
    let ignored: Vec<String> = summary(&plan, &scans)
        .into_iter()
        .filter(|l| l.starts_with("  ignored: "))
        .collect();
    assert_eq!(ignored.len(), 1, "{ignored:?}");
    assert!(ignored[0].contains("disc.bin"), "{ignored:?}");
}
