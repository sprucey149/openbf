//! size-report on small fixture trees.

use super::*;

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn lines(n: usize) -> String {
    "x\n".repeat(n)
}

fn run_on(root: &Path, check_map: bool, strict: bool) -> (i32, String) {
    let mut out = Vec::new();
    let rc = report(root, check_map, strict, &mut out).unwrap();
    (rc, String::from_utf8(out).unwrap())
}

fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    write(r, "engine/crates/core/Cargo.toml", "");
    write(r, "engine/crates/core/src/lib.rs", &lines(10));
    write(r, "engine/crates/core/src/big.rs", &lines(2100));
    write(r, "engine/crates/core/src/sim/tests.rs", &lines(1600));
    write(r, "engine/crates/core/src/tests/x.rs", &lines(1700));
    write(r, "engine/crates/core/tests/a.rs", &lines(3));
    write(r, "engine/crates/core/examples/b.rs", &lines(4));
    write(r, "engine/crates/notacrate/src/z.rs", &lines(1));
    t
}

#[test]
fn totals_and_big_files() {
    let t = fixture();
    let (rc, out) = run_on(t.path(), false, false);
    assert_eq!(rc, 0);
    let want = "\
crate      src files src lines   tests+examples files  lines
core               4      5410                      2      7
total              4      5410                      2      7

non-test src files over 1,500 lines: 1
   2100  core/src/big.rs
";
    assert_eq!(out, want);
}

#[test]
fn strict_fails_unwaived_and_waivers_are_read() {
    let t = fixture();
    let (rc, out) = run_on(t.path(), false, true);
    assert_eq!(rc, 1);
    assert!(out.ends_with("\n--strict: 1 src files over 2,000 lines without a waiver\n  UNWAIVED   2100  core/src/big.rs\n"), "{out}");
    write(
        t.path(),
        "scripts/size_waivers.txt",
        "# comment\nengine/crates/core/src/big.rs one big table\ncore/src/lib.rs\ncore/src/gone.rs old\n",
    );
    let (rc, out) = run_on(t.path(), false, true);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("   2100  core/src/big.rs  [waived: one big table]\n"),
        "{out}"
    );
    assert!(out.contains("  WARNING scripts/size_waivers.txt:3: core/src/lib.rs has no reason, so it waives nothing\n"));
    assert!(
        out.contains("  stale waiver: core/src/gone.rs no longer exists \u{2014} delete its line")
    );
}

#[test]
fn check_map_rows_paths_and_drift() {
    let t = fixture();
    let (rc, out) = run_on(t.path(), true, false);
    assert_eq!(rc, 2);
    assert!(out.ends_with("\n--check-map: engine/CRATES.md is missing\n"));
    let map = "\
| `core` | sim | 1,000 |
- `core/src/lib.rs` 10 the root
- `core/src/big.rs` 2000 a table
- `core/src/sim/tests.rs` 1600 tests
See `engine/crates/core/src/lib.rs`, `no/such/file.rs`, `engine/assets_baked/`, `a::b` and `core/src/`.
";
    write(t.path(), "engine/CRATES.md", map);
    let (rc, out) = run_on(t.path(), true, false);
    assert_eq!(rc, 1, "{out}");
    let tail = out.split("\n--check-map: ").nth(1).unwrap();
    assert_eq!(
        tail,
        "4 src files, 1 not in engine/CRATES.md; 1 named paths missing; 2 stale line counts
  NOT IN MAP  core/src/tests/x.rs
  NO SUCH PATH  no/such/file.rs
  stale count (info)  core/src/big.rs: 2000 in the map, 2100 now
  stale count (info)  crate core: 1,000 src lines in the map, 5,410 now
"
    );
}

#[test]
fn helpers() {
    assert_eq!(commas(0), "0");
    assert_eq!(commas(999), "999");
    assert_eq!(commas(1500), "1,500");
    assert_eq!(commas(1234567), "1,234,567");
    assert!(is_test_module("core/src/tests.rs"));
    assert!(is_test_module("core/src/a/tests/b.rs"));
    assert!(!is_test_module("tests/src/a.rs"));
    assert!(!is_test_module("core/src/tests_x.rs"));
    assert_eq!(parse_int("0123").unwrap(), 123);
    assert!(parse_int("").is_err());
}

#[test]
fn check_map_reads_every_part_of_a_split_map() {
    let t = fixture();
    write(
        t.path(),
        "engine/CRATES.md",
        "- `core/src/lib.rs` 10 the root\n",
    );
    write(
        t.path(),
        "engine/CRATES_MORE.md",
        "- `core/src/big.rs` 2100 a table\n- `core/src/sim/tests.rs` 1600 tests\n- `core/src/tests/x.rs` 1700 more\nSee `no/such/part.rs`.\n",
    );
    write(
        t.path(),
        "engine/CRATES_NOTES.txt",
        "- `core/src/never.rs` 1 not a map part\n",
    );
    let (rc, out) = run_on(t.path(), true, false);
    assert_eq!(rc, 1, "{out}");
    let tail = out.split("\n--check-map: ").nth(1).unwrap();
    assert_eq!(
        tail,
        "4 src files, 0 not in engine/CRATES.md; 1 named paths missing; 0 stale line counts
  NO SUCH PATH  no/such/part.rs
"
    );
}
