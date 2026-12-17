//! The gpu gate's golden snapshot: moved goldens are found by hash, since
//! git does not track the PNGs, and restored from the snapshot bytes.

use super::super::goldens::{moved_between, restore_from_snapshot, snapshot};
use std::path::Path;

const A: &str = "engine/goldens/maps/a.png";
const B: &str = "engine/goldens/maps/b.png";
const RON: &str = "engine/goldens/walkabout_stats.ron";

fn put(tree: &Path, rel: &str, data: &[u8]) {
    let p = tree.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

fn seed() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    put(t.path(), A, b"\x89PNG fake a");
    put(t.path(), RON, b"(mean: 1.0)");
    // Not a golden: other files under engine/goldens are not snapshotted.
    put(t.path(), "engine/goldens/deps.toml", b"x = 1");
    t
}

#[test]
fn snapshot_holds_pngs_and_ron_only() {
    let t = seed();
    let s = snapshot(t.path()).unwrap();
    let keys: Vec<&str> = s.keys().map(String::as_str).collect();
    assert_eq!(keys, [A, RON]);
    assert_eq!(s[A].1, b"\x89PNG fake a");
}

#[test]
fn unchanged_goldens_do_not_move() {
    let t = seed();
    let s1 = snapshot(t.path()).unwrap();
    let s2 = snapshot(t.path()).unwrap();
    assert!(moved_between(&s1, &s2).is_empty());
}

#[test]
fn changed_byte_and_new_file_move() {
    let t = seed();
    let before = snapshot(t.path()).unwrap();
    // Same length, one byte different: only the content tells.
    put(t.path(), A, b"\x89PNG fake b");
    put(t.path(), B, b"\x89PNG new");
    let after = snapshot(t.path()).unwrap();
    assert_eq!(moved_between(&before, &after), [A, B]);
}

#[test]
fn removed_golden_moves() {
    let t = seed();
    let before = snapshot(t.path()).unwrap();
    std::fs::remove_file(t.path().join(RON)).unwrap();
    let after = snapshot(t.path()).unwrap();
    assert_eq!(moved_between(&before, &after), [RON]);
}

#[test]
fn restore_puts_back_bytes_and_drops_new() {
    let t = seed();
    let before = snapshot(t.path()).unwrap();
    put(t.path(), A, b"\x89PNG fake b");
    put(t.path(), B, b"\x89PNG new");
    let after = snapshot(t.path()).unwrap();
    for rel in moved_between(&before, &after) {
        restore_from_snapshot(t.path(), &before, &rel).unwrap();
    }
    assert_eq!(std::fs::read(t.path().join(A)).unwrap(), b"\x89PNG fake a");
    assert!(!t.path().join(B).exists());
    let again = snapshot(t.path()).unwrap();
    assert!(moved_between(&before, &again).is_empty());
}
