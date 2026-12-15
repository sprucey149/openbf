//! Ports of scripts/tests/test_render_input_stability.py, one test per Python case.
//! Python patched source_snapshot to hash one program file; these ports pass a
//! fake repo whose scripts/ holds that file through the *_with entry points.

use crate::alignment::collision_check::{MARGIN_REASON, METHOD, SCHEMA};
use crate::alignment::collision_cli::report_problems;
use crate::alignment::fingerprint::digest;
use crate::alignment::input_stability::{
    capture, capture_with, finish, finish_with, problems_with, source_snapshot_at,
};
use crate::alignment::port_fixtures::{arr_mut, at_mut, remove_key, s, TempDir};
use crate::version::py_json::PyJson;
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

    fn capture(&self) -> PyJson {
        capture_with(&self.reference, &self.cases, || {
            source_snapshot_at(&self.repo)
        })
    }

    fn finish(&self, before: &PyJson) -> PyJson {
        finish_with(before, &self.reference, &self.cases, || {
            source_snapshot_at(&self.repo)
        })
    }

    fn receipt(&self) -> PyJson {
        let before = self.capture();
        self.finish(&before)
    }

    fn problems(&self, receipt: &PyJson) -> Vec<String> {
        problems_with(receipt, &self.reference, &self.cases, || {
            source_snapshot_at(&self.repo)
        })
    }
}

// test_unchanged_content_stats_roots_and_source_pass
#[test]
fn unchanged_content_stats_roots_and_source_pass() {
    let t = Inputs::new();
    assert_eq!(t.problems(&t.receipt()), Vec::<String>::new());
}

// test_public_report_validator_passes_cli_cases_to_real_input_validator
// The validator always uses the real repository source catalog, so this port
// captures with the real one instead of the patched program file.
#[test]
fn public_report_validator_passes_cli_cases_to_real_input_validator() {
    let t = Inputs::new();
    let before = capture(&t.reference, &t.cases);
    let receipt = finish(&before, &t.reference, &t.cases);
    let report = PyJson::obj_ord([
        ("schema", PyJson::Int(SCHEMA)),
        ("complete", PyJson::Bool(true)),
        ("method", PyJson::Str(METHOD.into())),
        ("tolerance_m", PyJson::Float(0.01)),
        ("margin_reason", PyJson::Str(MARGIN_REASON.into())),
        ("reference", PyJson::Str(t.reference.display().to_string())),
        ("maps", PyJson::Arr(Vec::new())),
        ("input_stability", receipt),
    ]);
    let case = format!("source={}", t.source.display());
    assert_eq!(
        report_problems(&report, &t.reference, &[case], 0.01),
        vec!["report has no source/map rows".to_string()]
    );
}

// test_same_size_changed_content_cannot_reuse_early_rows
#[test]
fn same_size_changed_content_cannot_reuse_early_rows() {
    let t = Inputs::new();
    let before = t.capture();
    fs::write(t.source.join("manifest.ron"), "changed").unwrap();
    let receipt = t.finish(&before);
    assert_eq!(s(&receipt, "status"), "unmeasured");
    assert!(!t.problems(&receipt).is_empty());
}

// test_optional_clip_or_texture_addition_and_deletion_are_detected
#[test]
fn optional_clip_or_texture_addition_and_deletion_are_detected() {
    let t = Inputs::new();
    for name in ["soldier.render-clips.glb", "sheet.tier2.ktx2", "sets.json"] {
        let before = t.capture();
        let path = t.source.join(name);
        fs::write(&path, b"new dependency").unwrap();
        assert_eq!(s(&t.finish(&before), "status"), "unmeasured", "{name}");
        let before = t.capture();
        fs::remove_file(&path).unwrap();
        assert_eq!(s(&t.finish(&before), "status"), "unmeasured", "{name}");
    }
}

// test_current_files_must_still_equal_the_completed_receipt
#[test]
fn current_files_must_still_equal_the_completed_receipt() {
    let t = Inputs::new();
    let receipt = t.receipt();
    fs::write(t.reference.join("manifest.ron"), "later control").unwrap();
    assert!(!t.problems(&receipt).is_empty());
}

// test_wrong_root_or_forged_complete_flag_refused
#[test]
fn wrong_root_or_forged_complete_flag_refused() {
    let t = Inputs::new();
    let mut receipt = t.receipt();
    *at_mut(&mut receipt, &["complete"]) = PyJson::Str("true".into());
    assert!(!t.problems(&receipt).is_empty());
    let mut receipt = t.receipt();
    *at_mut(&mut receipt, &["before", "roots", "reference"]) = PyJson::Str("/stale/root".into());
    assert!(!t.problems(&receipt).is_empty());
}

// test_symlinked_directories_and_optional_sidecars_are_inventoried
#[cfg(unix)]
#[test]
fn symlinked_directories_and_optional_sidecars_are_inventoried() {
    let t = Inputs::new();
    let external = t.tmp.0.join("shared");
    fs::create_dir_all(&external).unwrap();
    fs::write(external.join("body.glb"), b"geometry").unwrap();
    std::os::unix::fs::symlink(&external, t.source.join("common")).unwrap();
    let before = t.capture();
    let files = before
        .get("records")
        .and_then(|r| r.get("case:source"))
        .and_then(|r| r.get("files"))
        .and_then(PyJson::as_arr)
        .unwrap();
    assert!(files.iter().any(|row| s(row, "path") == "common/body.glb"));
    fs::write(external.join("body.render-clips.glb"), b"pose").unwrap();
    assert_eq!(s(&t.finish(&before), "status"), "unmeasured");
}

// test_directory_cycles_and_missing_roots_fail_closed
#[cfg(unix)]
#[test]
fn directory_cycles_and_missing_roots_fail_closed() {
    let t = Inputs::new();
    std::os::unix::fs::symlink(&t.source, t.source.join("cycle")).unwrap();
    let errors = |v: &PyJson| {
        v.get("errors")
            .and_then(PyJson::as_arr)
            .map(<[PyJson]>::len)
            .unwrap_or(0)
    };
    assert!(errors(&t.capture()) > 0);
    let missing = capture_with(&t.tmp.0.join("missing"), &t.cases, || {
        source_snapshot_at(&t.repo)
    });
    assert!(errors(&missing) > 0);
}

// test_measuring_source_changes_invalidate_the_receipt
#[test]
fn measuring_source_changes_invalidate_the_receipt() {
    let t = Inputs::new();
    let before = t.capture();
    fs::write(&t.program, "changed program").unwrap();
    assert_eq!(s(&t.finish(&before), "status"), "unmeasured");
    let receipt = t.receipt();
    fs::write(&t.program, "changed again").unwrap();
    assert!(!t.problems(&receipt).is_empty());
}

// test_malformed_stat_boolean_and_catalog_deletion_refused
#[test]
fn malformed_stat_boolean_and_catalog_deletion_refused() {
    let t = Inputs::new();
    let mut receipt = t.receipt();
    for side in ["before", "after"] {
        let row = at_mut(&mut receipt, &[side, "records", "reference"]);
        let files = arr_mut(row, &["files"]);
        if let PyJson::Arr(stat) = at_mut(&mut files[0], &["stat"]) {
            stat[0] = PyJson::Bool(true);
        }
        let sha = digest(&PyJson::Arr(vec![
            row.get("files").unwrap().clone(),
            row.get("directory_links").unwrap().clone(),
        ]))
        .unwrap();
        *at_mut(row, &["sha256"]) = PyJson::Str(sha);
    }
    assert!(!t.problems(&receipt).is_empty());
    let mut receipt = t.receipt();
    for side in ["before", "after"] {
        remove_key(at_mut(&mut receipt, &[side, "records"]), "case:source");
    }
    assert!(!t.problems(&receipt).is_empty());
}
