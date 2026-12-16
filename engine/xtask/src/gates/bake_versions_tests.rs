//! cargo xtask bake-versions (port of scripts/bake_versions.py).

use super::bake_versions::{
    closures, parse_versions, problems, read_lock, read_versions, refresh, strip_trailing_tests,
};
use std::path::Path;

#[test]
fn strip_trailing_tests_drops_only_a_closing_test_module() {
    let body = "fn a() {}\n";
    let t = format!(
        "{body}#[cfg(test)]\nmod tests {{\n    #[test]\n    fn t() {{ let _ = {{ 1 }}; }}\n}}\n"
    );
    assert_eq!(strip_trailing_tests(&t), body);
    let t = format!("{body}#[cfg(test)]\npub(crate) mod t {{ }}\n");
    assert_eq!(strip_trailing_tests(&t), body);
    // Code after the module keeps the file whole.
    let t = format!("{body}#[cfg(test)]\nmod tests {{ }}\nfn b() {{}}\n");
    assert_eq!(strip_trailing_tests(&t), t);
    // An unclosed module keeps it whole too.
    let t = format!("{body}#[cfg(test)]\nmod tests {{ {{\n");
    assert_eq!(strip_trailing_tests(&t), t);
    // The LAST cfg(test) module is the one judged.
    let t = format!("#[cfg(test)]\nmod a {{ }}\n{body}#[cfg(test)]\nmod b {{ }}\n");
    assert_eq!(
        strip_trailing_tests(&t),
        format!("#[cfg(test)]\nmod a {{ }}\n{body}")
    );
}

#[test]
fn parse_versions_table() {
    let v = parse_versions(
        "pub const GROUP_VERSIONS: &[(&str, u32)] = &[(\"maps\", 3), (\"global-sound\", 1)];",
    )
    .unwrap();
    assert_eq!(v.get("maps"), Some(&3));
    assert_eq!(v.get("global-sound"), Some(&1));
    assert!(parse_versions("nothing").is_err());
    assert!(parse_versions("GROUP_VERSIONS: &[(&str, u32)] = &[(\"a\", 1), (\"a\", 2)];").is_err());
}

#[test]
fn the_committed_lock_matches_the_code() {
    let root = crate::util::repo_root();
    let now = closures(&root).unwrap();
    let lock = read_lock(&root);
    let versions = read_versions(&root).unwrap();
    for (g, c) in &now {
        let e = lock.get(g).unwrap_or_else(|| panic!("{g} not in the lock"));
        assert_eq!(
            e.closure.as_deref(),
            Some(c.as_str()),
            "closure of {g}: run cargo xtask bake-versions check"
        );
        assert_eq!(e.version, versions.get(g).copied(), "version of {g}");
    }
}

const GROUPS: &str = "tat1 tat2 maps common side dlc classes sounds global-sound load beep catalog";

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn git(root: &Path, args: &[&str]) {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

/// A tiny bake tree: every group at version 1, nothing recorded.
fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let r = t.path();
    let rows: Vec<String> = GROUPS
        .split_whitespace()
        .chain(["extract-iso"])
        .map(|g| format!("(\"{g}\", 1)"))
        .collect();
    write(
        r,
        "engine/crates/bake/src/versions.rs",
        &format!(
            "pub const GROUP_VERSIONS: &[(&str, u32)] = &[{}];\n",
            rows.join(", ")
        ),
    );
    write(
        r,
        "scripts/rebake.sh",
        &format!("#!/bin/sh\nREBAKE_GROUPS=\"{GROUPS}\"\n"),
    );
    write(
        r,
        "engine/crates/bake/Cargo.toml",
        "[package]\nname = \"bake\"\n",
    );
    write(
        r,
        "engine/crates/bake/src/main.rs",
        "mod sounds;\nmod beep;\nfn main() {}\n",
    );
    write(r, "engine/crates/bake/src/lib.rs", "pub mod maps;\n");
    write(r, "engine/crates/bake/src/maps.rs", "pub fn m() {}\n");
    write(r, "engine/crates/bake/src/sounds.rs", "pub fn s() {}\n");
    write(r, "engine/crates/bake/src/beep.rs", "pub fn b() {}\n");
    write(r, "engine/crates/bake/src/xbox.rs", "pub fn x() {}\n");
    write(r, "engine/crates/audio/src/lib.rs", "pub fn a() {}\n");
    write(r, "engine/Cargo.toml", "[workspace]\n");
    write(
        r,
        "engine/Cargo.lock",
        "version = 4\n\n[[package]]\nname = \"bake\"\nversion = \"0.1.0\"\ndependencies = [\n \"audio\",\n]\n\n[[package]]\nname = \"audio\"\nversion = \"0.1.0\"\n",
    );
    git(r, &["init", "-q", "-b", "main"]);
    t
}

fn strs(s: &str) -> Vec<String> {
    s.split_whitespace().map(String::from).collect()
}

#[test]
fn check_neutral_and_bump_on_a_fixture() {
    let t = fixture();
    let r = t.path();
    let found = problems(r, None, None).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("the code behind"), "{found:?}");
    let all: Vec<String> = read_versions(r).unwrap().keys().cloned().collect();
    refresh(r, &all, false, None).unwrap();
    assert!(problems(r, None, None).unwrap().is_empty());
    git(r, &["add", "-A"]);
    git(r, &["commit", "-qm", "base"]);

    // A test-only edit moves nothing.
    write(
        r,
        "engine/crates/bake/src/beep.rs",
        "pub fn b() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n",
    );
    write(r, "engine/crates/audio/tests/a.rs", "x");
    assert!(problems(r, None, None).unwrap().is_empty());

    // A shared file moves every group.
    write(
        r,
        "engine/crates/audio/src/lib.rs",
        "pub fn a() { let _ = 1; }\n",
    );
    let found = problems(r, None, None).unwrap();
    assert!(
        found[0].contains("maps") && found[0].contains("beep"),
        "{found:?}"
    );
    refresh(r, &all, false, None).unwrap();
    assert!(problems(r, None, None).unwrap().is_empty());

    // A declared rebake must raise the version from the base.
    let maps = strs("maps tat1 tat2");
    let found = problems(r, Some("main"), Some(&maps)).unwrap();
    assert!(
        found.iter().any(|f| f.contains("did not rise")),
        "{found:?}"
    );
    let done = refresh(r, &maps, true, Some("main")).unwrap();
    assert_eq!(
        done,
        vec![
            ("maps".to_string(), 2),
            ("tat1".to_string(), 2),
            ("tat2".to_string(), 2)
        ]
    );
    // Once per branch: a second bump against the same base keeps 2.
    let done = refresh(r, &strs("maps"), true, Some("main")).unwrap();
    assert_eq!(done, vec![("maps".to_string(), 2)]);
    assert!(problems(r, Some("main"), Some(&maps)).unwrap().is_empty());
    assert_eq!(read_versions(r).unwrap()["maps"], 2);
    let lock = std::fs::read_to_string(r.join("engine/crates/bake/bake_versions.lock")).unwrap();
    assert!(
        lock.starts_with("{\n \"groups\": {\n") && lock.ends_with("}\n"),
        "{lock}"
    );

    // A version edited by hand without the lock.
    let v = std::fs::read_to_string(r.join("engine/crates/bake/src/versions.rs")).unwrap();
    write(
        r,
        "engine/crates/bake/src/versions.rs",
        &v.replace("(\"beep\", 1)", "(\"beep\", 5)"),
    );
    let found = problems(r, None, None).unwrap();
    assert!(
        found.iter().any(|f| f.contains("disagree on beep")),
        "{found:?}"
    );
    assert!(refresh(r, &strs("nosuch"), false, None).is_err());
}

#[test]
fn group_set_must_match_rebake_sh() {
    let t = fixture();
    let r = t.path();
    write(r, "scripts/rebake.sh", "REBAKE_GROUPS=\"maps newgroup\"\n");
    let found = problems(r, None, None).unwrap();
    assert!(
        found.len() == 1 && found[0].contains("must name exactly"),
        "{found:?}"
    );
}
