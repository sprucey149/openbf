//! Unit tests for alignment/input_stability.rs.

use crate::alignment::collision_check::{MARGIN_REASON, METHOD, SCHEMA};
use crate::alignment::collision_cli::report_problems;
use crate::alignment::fingerprint::digest_val;
use crate::alignment::input_stability::{
    capture_typed, capture_with_typed, finish_typed, finish_with_typed, problems_with_val,
    source_snapshot_typed, to_value, InputSnapshot, StabilityReceipt,
};
use crate::alignment::port_fixtures::TempDir;
use crate::json::Value;
use std::fs;
use std::path::PathBuf;

struct Inputs {
    tmp: TempDir,
    reference: PathBuf,
    source: PathBuf,
    cases: Vec<(String, PathBuf)>,
    program: PathBuf,
    repo: PathBuf,
}

impl Inputs {
    fn new() -> Self {
        let tmp = TempDir::new("inputs");
        let reference = tmp.0.join("ref");
        let source = tmp.0.join("src");
        for root in [&reference, &source] {
            fs::create_dir_all(root).unwrap();
            fs::write(root.join("manifest.ron"), "control").unwrap();
        }
        let repo = tmp.0.join("repo");
        fs::create_dir_all(repo.join("scripts")).unwrap();
        let program = repo.join("scripts/program.py");
        fs::write(&program, "measuring program").unwrap();
        let cases = vec![("source".to_string(), source.clone())];
        Self {
            tmp,
            reference,
            source,
            cases,
            program,
            repo,
        }
    }

    fn capture(&self) -> InputSnapshot {
        capture_with_typed(&self.reference, &self.cases, || {
            source_snapshot_typed(&self.repo)
        })
    }

    fn finish(&self, before: &InputSnapshot) -> StabilityReceipt {
        finish_with_typed(before, &self.reference, &self.cases, || {
            source_snapshot_typed(&self.repo)
        })
    }

    fn receipt(&self) -> Value {
        let before = self.capture();
        to_value(&self.finish(&before))
    }

    fn problems(&self, receipt: &Value) -> Vec<String> {
        problems_with_val(receipt, &self.reference, &self.cases, || {
            source_snapshot_typed(&self.repo)
        })
    }
}

fn val_at_mut<'a>(root: &'a mut Value, path: &[&str]) -> &'a mut Value {
    let mut cur = root;
    for &key in path {
        let Value::Obj(entries) = cur else {
            panic!("expected object at {key}");
        };
        cur = entries
            .iter_mut()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .unwrap_or_else(|| panic!("missing key {key}"));
    }
    cur
}

fn val_remove(obj: &mut Value, key: &str) {
    if let Value::Obj(entries) = obj {
        entries.retain(|(k, _)| k != key);
    }
}

#[test]
fn unchanged_content_and_public_validator_pass() {
    let t = Inputs::new();
    assert_eq!(t.problems(&t.receipt()), Vec::<String>::new());

    // The public validator always checks the real repo source catalog.
    let before = capture_typed(&t.reference, &t.cases);
    let receipt = finish_typed(&before, &t.reference, &t.cases);
    let report = Value::obj([
        ("schema", Value::Int(SCHEMA)),
        ("complete", Value::Bool(true)),
        ("method", Value::Str(METHOD.into())),
        ("tolerance_m", Value::Float(0.01)),
        ("margin_reason", Value::Str(MARGIN_REASON.into())),
        ("reference", Value::Str(t.reference.display().to_string())),
        ("maps", Value::Arr(Vec::new())),
        ("input_stability", to_value(&receipt)),
    ]);
    let case = format!("source={}", t.source.display());
    assert_eq!(
        report_problems(&report, &t.reference, &[case], 0.01),
        vec!["report has no source/map rows".to_string()]
    );
}

#[test]
fn content_sidecar_and_post_receipt_mutations_are_detected() {
    let t = Inputs::new();
    let before = t.capture();
    fs::write(t.source.join("manifest.ron"), "changed").unwrap();
    let receipt = t.finish(&before);
    assert_eq!(receipt.status, "unmeasured");
    assert!(!t.problems(&to_value(&receipt)).is_empty());

    for name in ["soldier.render-clips.glb", "sheet.tier2.ktx2", "sets.json"] {
        let before = t.capture();
        let path = t.source.join(name);
        fs::write(&path, b"new dependency").unwrap();
        assert_eq!(t.finish(&before).status, "unmeasured", "{name}");
        let before = t.capture();
        fs::remove_file(&path).unwrap();
        assert_eq!(t.finish(&before).status, "unmeasured", "{name}");
    }

    let receipt = t.receipt();
    fs::write(t.reference.join("manifest.ron"), "later control").unwrap();
    assert!(!t.problems(&receipt).is_empty());

    let before = t.capture();
    fs::write(&t.program, "changed program").unwrap();
    assert_eq!(t.finish(&before).status, "unmeasured");
    let receipt = t.receipt();
    fs::write(&t.program, "changed again").unwrap();
    assert!(!t.problems(&receipt).is_empty());
}

#[cfg(unix)]
#[test]
fn symlinked_directories_cycles_and_missing_roots() {
    let t = Inputs::new();
    let external = t.tmp.0.join("shared");
    fs::create_dir_all(&external).unwrap();
    fs::write(external.join("body.glb"), b"geometry").unwrap();
    std::os::unix::fs::symlink(&external, t.source.join("common")).unwrap();
    let before = t.capture();
    let case_scan = before
        .records
        .iter()
        .find(|(k, _)| k == "case:source")
        .map(|(_, v)| v)
        .unwrap();
    assert!(case_scan
        .files
        .iter()
        .any(|row| row.path == "common/body.glb"));
    fs::write(external.join("body.render-clips.glb"), b"pose").unwrap();
    assert_eq!(t.finish(&before).status, "unmeasured");

    let t2 = Inputs::new();
    std::os::unix::fs::symlink(&t2.source, t2.source.join("cycle")).unwrap();
    assert!(!t2.capture().errors.is_empty());
    let missing = capture_with_typed(&t2.tmp.0.join("missing"), &t2.cases, || {
        source_snapshot_typed(&t2.repo)
    });
    assert!(!missing.errors.is_empty());
}

#[test]
fn forged_flags_wrong_root_malformed_stat_and_catalog_deletion_refused() {
    let t = Inputs::new();
    let mut receipt = t.receipt();
    *val_at_mut(&mut receipt, &["complete"]) = Value::Str("true".into());
    assert!(!t.problems(&receipt).is_empty());

    let mut receipt = t.receipt();
    *val_at_mut(&mut receipt, &["before", "roots", "reference"]) = Value::Str("/stale/root".into());
    assert!(!t.problems(&receipt).is_empty());

    let mut receipt = t.receipt();
    for side in ["before", "after"] {
        let row = val_at_mut(&mut receipt, &[side, "records", "reference"]);
        let Value::Arr(files) = val_at_mut(row, &["files"]) else {
            panic!("files array");
        };
        if let Value::Arr(stat) = val_at_mut(&mut files[0], &["stat"]) {
            stat[0] = Value::Bool(true);
        }
        let sha = digest_val(&Value::Arr(vec![
            row.get("files").unwrap().clone(),
            row.get("directory_links").unwrap().clone(),
        ]))
        .unwrap();
        row.set("sha256", Value::Str(sha));
    }
    assert!(!t.problems(&receipt).is_empty());

    let mut receipt = t.receipt();
    for side in ["before", "after"] {
        val_remove(val_at_mut(&mut receipt, &[side, "records"]), "case:source");
    }
    assert!(!t.problems(&receipt).is_empty());
}

#[test]
fn multi_part_source_receipt_survives_json_round_trip() {
    use crate::alignment::input_stability::{
        capture_with_typed, finish_with_typed, problems_with_val, source_snapshot_typed,
    };
    let tmp = TempDir::new("stab_rt");
    let ref_dir = tmp.0.join("ref");
    let src_dir = tmp.0.join("src");
    let repo = tmp.0.join("repo");
    for d in [
        ref_dir.clone(),
        src_dir.clone(),
        repo.join("scripts"),
        repo.join("engine/crates/a"),
        repo.join("engine/xtask/src"),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(ref_dir.join("a.ron"), "(x: 1)").unwrap();
    fs::write(src_dir.join("a.ron"), "(x: 1)").unwrap();
    fs::write(repo.join("scripts/gates.py"), "# ok\n").unwrap();
    fs::write(repo.join("engine/crates/a/lib.rs"), "// a\n").unwrap();
    fs::write(repo.join("engine/xtask/src/main.rs"), "// x\n").unwrap();
    fs::write(repo.join("engine/Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(repo.join("engine/Cargo.lock"), "# lock\n").unwrap();
    let src = || source_snapshot_typed(&repo);
    let cases = vec![("c".to_string(), src_dir.clone())];
    let before = capture_with_typed(&ref_dir, &cases, src);
    let done = finish_with_typed(&before, &ref_dir, &cases, src);
    assert_eq!(done.status, "pass");
    let text = crate::json::to_string(&done, crate::json::Style::indent(2)).unwrap();
    let read = Value::parse(&text).unwrap();
    assert_eq!(
        problems_with_val(&read, &ref_dir, &cases, src),
        Vec::<String>::new()
    );
}

// Restored from commit2_tests.rs (dropped in 057b4c46c).
#[test]
fn input_stability_detects_mutations() {
    use crate::alignment::input_stability::scan_typed;
    let tmp = TempDir::new("stab");
    let ref_dir = tmp.0.join("ref");
    let src_dir = tmp.0.join("src");
    fs::create_dir_all(&ref_dir).unwrap();
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(ref_dir.join("a.ron"), "(x: 1)").unwrap();
    fs::write(src_dir.join("a.ron"), "(x: 1)").unwrap();

    let repo = tmp.0.join("fake_repo");
    fs::create_dir_all(repo.join("scripts")).unwrap();
    fs::write(repo.join("scripts/dummy.rs"), "// ok\n").unwrap();
    let fake_src = || source_snapshot_typed(&repo);
    let cases = vec![("c".to_string(), src_dir.clone())];
    let before = capture_with_typed(&ref_dir, &cases, fake_src);
    let clean = finish_with_typed(&before, &ref_dir, &cases, fake_src);
    assert_eq!(clean.status, "pass");
    assert!(problems_with_val(&to_value(&clean), &ref_dir, &cases, fake_src).is_empty());

    fs::write(src_dir.join("a.ron"), "(x: 222)").unwrap();
    let dirty = finish_with_typed(&before, &ref_dir, &cases, fake_src);
    assert_eq!(dirty.status, "unmeasured");
    assert!(!problems_with_val(&to_value(&dirty), &ref_dir, &cases, fake_src).is_empty());

    let scanned = scan_typed(&ref_dir, &[".ron"]).unwrap();
    assert_eq!(scanned.files.len(), 1);
}
