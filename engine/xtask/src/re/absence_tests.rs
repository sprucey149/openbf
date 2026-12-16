//! Ports of scripts/tests/test_absence.py: absence claims need a receipt.

use crate::re::check::{self, CheckCtx, CorpusCache};
use std::collections::HashMap;
use std::fs;

fn ctx(dir: &std::path::Path) -> CheckCtx {
    fs::write(
        dir.join("a.c"),
        "/* ==== 00100000 FUN_a ==== */\nx = DAT_1;\n/* ==== 00100010 FUN_b ==== */\ny = DAT_2;\nz = DAT_1;\n",
    )
    .unwrap();
    fs::write(dir.join("blob.bin"), b"\0\0needle\0\0needle").unwrap();
    let both = |f: &str| -> HashMap<String, String> {
        [("b1", f), ("b2", f)]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    CheckCtx {
        root: dir.to_path_buf(),
        loop_dir: dir.join("loop"),
        corp: both("a.c"),
        elf: both("blob.bin"),
        max_src_files: check::MAX_SRC_FILES,
    }
}

fn search(c: &CheckCtx, terms: &[&str], srcs: &[&str], elf: bool) -> serde_json::Value {
    let mut cache = CorpusCache::new();
    let terms: Vec<String> = terms.iter().map(|s| s.to_string()).collect();
    let srcs: Vec<String> = srcs.iter().map(|s| s.to_string()).collect();
    check::search(
        c,
        &mut cache,
        &terms,
        &srcs,
        elf,
        true,
        false,
        &mut Vec::new(),
    )
    .unwrap()
}

#[test]
fn receipt_contents_and_file() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path());
    let mut rec = search(&c, &["DAT_1", "nothere"], &["blob.bin"], false);
    // DAT_1 twice, in each of two corpora.
    assert_eq!(rec["total_hits"], 4);
    let rid = check::write_receipt(&c, &mut rec, Some("CARD1")).unwrap();
    let f = t.path().join(format!("loop/receipts/CARD1_{rid}.json"));
    let r: serde_json::Value = serde_json::from_str(&fs::read_to_string(f).unwrap()).unwrap();
    assert_eq!(r["card"], "CARD1");
    assert_eq!(r["terms"], serde_json::json!(["DAT_1", "nothere"]));
    assert_eq!(r["version"], check::VERSION);
    assert_eq!(r["sources"][0]["bytes"], 16);
    assert!(r["timestamp"].as_str().is_some_and(|s| !s.is_empty()));
    let rec = search(&c, &["needle"], &[], true);
    let hits: Vec<i64> = rec["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["hits"].as_i64().unwrap())
        .collect();
    assert_eq!(hits, [2, 2]);
}

#[test]
fn claims_without_a_receipt_are_reported() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path());
    let mut rec = search(&c, &["DAT_2"], &[], false);
    let rid = check::write_receipt(&c, &mut rec, Some("C")).unwrap();
    let doc = t.path().join("re-x.md");
    fs::write(
        &doc,
        format!(
            "# t\nNo class authors DAT_9.\n\nAbsent from both ELFs [receipt:{rid}].\n\n\
             Never authored anywhere.\n  see [receipt:deadbeef]\n\n```\nnone of the classes absent\n```\nfine text\n"
        ),
    )
    .unwrap();
    let (bad, rep) = check::check_absence(&c, &doc.to_string_lossy(), None, None).unwrap();
    // Line 2 (no tag) and line 6 (its tag names no receipt); the fence is fine.
    assert_eq!(bad, 2, "{rep:?}");
    assert!(rep[0].contains(":2:"), "{rep:?}");
    assert!(rep[1].contains("deadbeef"), "{rep:?}");
}

#[test]
fn only_added_lines_are_checked() {
    let t = tempfile::tempdir().unwrap();
    let c = ctx(t.path());
    let doc = t.path().join("r.md");
    fs::write(&doc, "old: no class authors it.\n").unwrap();
    let g = |a: &[&str]| {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(t.path())
            .args([
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(a)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    g(&["init", "-q", "-b", "main"]);
    g(&["add", "r.md"]);
    g(&["commit", "-q", "-m", "i"]);
    fs::write(&doc, "old: no class authors it.\nnew: absent everywhere.\n").unwrap();
    let (bad, rep) =
        check::check_absence(&c, &doc.to_string_lossy(), Some("HEAD"), Some(t.path())).unwrap();
    assert_eq!(bad, 1, "{rep:?}");
    // The committed claim on line 1 is not re-checked.
    assert!(rep[0].contains(":2:"), "{rep:?}");
}
