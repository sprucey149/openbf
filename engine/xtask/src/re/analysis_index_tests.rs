//! Ports of AnalysisIndexTests (scripts/tests/test_source_tools.py).

use super::{build_index, run};

// Split so the public export's private-block scrub leaves these intact.
const OPEN: &str = concat!("<!-- ", "private -->\n");
const CLOSE: &str = concat!("<!-- /", "private -->\n");

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn check_matches_the_written_index_without_editing_it() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    std::fs::create_dir_all(root.join("analysis")).unwrap();
    std::fs::write(
        root.join("analysis/re-fixture.md"),
        "# Fixture\n\nSummary.\n",
    )
    .unwrap();
    let r = root.to_string_lossy().into_owned();
    assert_eq!(run(args(&["--root", &r])).unwrap(), 0);
    let path = root.join("analysis/INDEX.md");
    let before = std::fs::read_to_string(&path).unwrap();
    // --check prints build_index's text; it must be what was written.
    assert_eq!(build_index(&root.join("analysis")).unwrap().0, before);
    assert_eq!(run(args(&["--root", &r, "--check"])).unwrap(), 0);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn other_notes_never_show_private_text() {
    let t = tempfile::tempdir().unwrap();
    let an = t.path().join("analysis");
    std::fs::create_dir_all(an.join("plan")).unwrap();
    std::fs::write(an.join("re-fixture.md"), "# Fixture\n\nSummary.\n").unwrap();
    std::fs::write(an.join("public-note.md"), "# Public title\n\nBody.\n").unwrap();
    std::fs::write(
        an.join("plan/mixed.md"),
        format!("{OPEN}# Hidden heading\n{CLOSE}# Shown heading\n"),
    )
    .unwrap();
    std::fs::write(
        an.join("all-private.md"),
        format!("{OPEN}# Secret ledger\n\nBody.\n{CLOSE}"),
    )
    .unwrap();
    let (index, _) = build_index(&an).unwrap();
    assert!(index.contains("[public-note.md](public-note.md)"));
    assert!(index.contains("Public title"));
    assert!(index.contains("[plan/mixed.md](plan/mixed.md)"));
    assert!(index.contains("Shown heading"));
    assert!(!index.contains("Hidden heading"));
    assert!(!index.contains("Secret ledger"));
    assert!(!index.contains("all-private.md"));
    // Its one row: link text and target, nothing under Other notes.
    assert_eq!(index.matches("re-fixture.md").count(), 2);
}
