//! Unit tests ported from test_parity_bake.py and test_parity_inputs.py (Parity),
//! plus PNG decode/encode and parity scoring checks.

use super::png_io::{decode_png_rgb, encode_png_rgb, RgbImage};
use super::*;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    baked: PathBuf,
    manifest: PathBuf,
    head: String,
    paths: ParityPaths,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let baked = root.join("baked");
        let manifest = baked.join("map/manifest.ron");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::write(&manifest, "bake A").unwrap();
        let source = root.join("engine/crates/game/examples/pose_render.rs");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "").unwrap();

        let status = Command::new("git")
            .args(["init", "--initial-branch=main"])
            .arg(&root)
            .output()
            .unwrap();
        assert!(status.status.success());
        let status = Command::new("git")
            .arg("-C")
            .arg(&root)
            .arg("add")
            .arg(&source)
            .output()
            .unwrap();
        assert!(status.status.success());
        let status = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "fixture",
            ])
            .output()
            .unwrap();
        assert!(status.status.success());
        let head = git_head(&root);
        let paths = ParityPaths {
            repo: root.clone(),
            main_root: root.clone(),
            art: root.clone(),
            ref_dir: root.join("ref"),
            pub_dir: root.join("pub"),
            lock: root.join("ci.lock"),
            gpu_lock: root.join("gpu.lock"),
            baked: baked.clone(),
        };
        Self {
            _tmp: tmp,
            root,
            baked,
            manifest,
            head,
            paths,
        }
    }

    fn write_scores(&self, out: &Path, value: f64) -> RunTreeResult {
        fs::create_dir_all(out).unwrap();
        let row = ScoreRow {
            map: "map".into(),
            spot: "spot".into(),
            bearing: String::new(),
            block: value,
            dluma: 0.0,
            p99_ps2: 0.0,
            p99_port: 0.0,
            dp99: 0.0,
            eye_error_m: 0.0,
        };
        write_scores_csv(&out.join("scores.csv"), &[row]).unwrap();
        let mut pm = BTreeMap::new();
        pm.insert(
            "map".into(),
            MapSummary {
                n: 1,
                block: value,
                dluma: 0.0,
                dp99: 0.0,
            },
        );
        RunTreeResult {
            pm,
            allm: value,
            head: self.head.clone(),
        }
    }
}

#[test]
fn a_worktree_run_caches_main_scores_without_touching_mains_tracked_files() {
    let mut fx = Fixture::new();
    let tracked = ["latest.csv", "summary.md", "history.csv"];
    // Run from a worktree: only the ignored cache is written.
    fx.paths.repo = fx.root.join("worktree");
    fs::create_dir_all(&fx.paths.repo).unwrap();
    let cache = main_scores_with(&fx.paths, false, |_t, _tg, out| {
        Ok(fx.write_scores(out, 2.0))
    })
    .unwrap()
    .unwrap();
    assert_eq!(read_csv(&cache).unwrap()[0].block, 2.0);
    for f in tracked {
        assert!(
            !fx.paths.pub_dir.join(f).exists(),
            "{f} written from a worktree"
        );
    }
    // The main checkout itself still publishes.
    fx.paths.repo = fx.root.clone();
    fs::remove_file(&cache).unwrap();
    main_scores_with(&fx.paths, false, |_t, _tg, out| {
        Ok(fx.write_scores(out, 2.0))
    })
    .unwrap();
    assert!(fx.paths.pub_dir.join("latest.csv").exists());
    assert!(fx.paths.pub_dir.join("history.csv").exists());
}

#[test]
fn changed_bake_rescores_same_sha_and_ignores_legacy_cache() {
    let fx = Fixture::new();
    let legacy = fx.paths.pub_dir.join(format!("main/{}.csv", fx.head));
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(&legacy, "legacy score must not be reused").unwrap();

    let mut calls = 0usize;
    let first = main_scores_with(&fx.paths, false, |_t, _tg, out| {
        calls += 1;
        let v = if fs::read_to_string(&fx.manifest).unwrap() == "bake A" {
            1.0
        } else {
            9.0
        };
        Ok(fx.write_scores(out, v))
    })
    .unwrap()
    .unwrap();

    let repeat = main_scores_with(&fx.paths, false, |_t, _tg, out| {
        calls += 1;
        Ok(fx.write_scores(out, 1.0))
    })
    .unwrap()
    .unwrap();
    assert_eq!(repeat, first);
    assert_eq!(calls, 1);

    fs::write(&fx.manifest, "bake B").unwrap();
    let second = main_scores_with(&fx.paths, false, |_t, _tg, out| {
        calls += 1;
        let v = if fs::read_to_string(&fx.manifest).unwrap() == "bake A" {
            1.0
        } else {
            9.0
        };
        Ok(fx.write_scores(out, v))
    })
    .unwrap()
    .unwrap();
    assert_ne!(first, second);
    assert_eq!(calls, 2);

    let repeat2 = main_scores_with(&fx.paths, false, |_t, _tg, out| {
        calls += 1;
        Ok(fx.write_scores(out, 9.0))
    })
    .unwrap()
    .unwrap();
    assert_eq!(repeat2, second);
    assert_eq!(calls, 2);

    assert_eq!(read_csv(&first).unwrap()[0].block, 1.0);
    assert_eq!(read_csv(&second).unwrap()[0].block, 9.0);
    assert_eq!(
        fs::read_to_string(&legacy).unwrap(),
        "legacy score must not be reused"
    );
}

#[test]
fn fingerprint_tracks_contents_paths_and_inventory() {
    let fx = Fixture::new();
    let first = bake_fingerprint(&fx.baked).unwrap();
    assert_eq!(first, bake_fingerprint(&fx.baked).unwrap());

    let extra = fx.baked.join("common/common.ron");
    fs::create_dir_all(extra.parent().unwrap()).unwrap();
    fs::write(&extra, "common").unwrap();
    let added = bake_fingerprint(&fx.baked).unwrap();
    assert_ne!(first, added);

    fs::write(&extra, "commoN").unwrap();
    assert_ne!(added, bake_fingerprint(&fx.baked).unwrap());
    fs::write(&extra, "common").unwrap();
    assert_eq!(added, bake_fingerprint(&fx.baked).unwrap());

    let other = extra.parent().unwrap().join("other.ron");
    fs::rename(&extra, &other).unwrap();
    assert_ne!(added, bake_fingerprint(&fx.baked).unwrap());
    fs::remove_file(&other).unwrap();
    assert_eq!(first, bake_fingerprint(&fx.baked).unwrap());

    let moved = fx.baked.join("map2/manifest.ron");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&fx.manifest, &moved).unwrap();
    assert_ne!(first, bake_fingerprint(&fx.baked).unwrap());

    fs::rename(&moved, &other).unwrap();
    assert!(bake_fingerprint(&fx.baked).is_err());
}

#[test]
fn rebake_waits_across_tree_and_main_and_publication() {
    let fx = Fixture::new();
    let probe_locked = |lock_path: &Path| -> bool {
        let f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(lock_path)
            .unwrap();
        f.try_lock().is_err()
    };

    let gate_out = fx.root.join("gate");
    let called = std::cell::RefCell::new(Vec::new());
    let rc = gate_with(
        &fx.paths,
        &gate_out,
        &HashSet::new(),
        0.5,
        None,
        |tree_out| {
            assert!(probe_locked(&fx.paths.lock));
            called.borrow_mut().push("candidate");
            Ok(fx.write_scores(tree_out, 2.0))
        },
        || {
            assert!(probe_locked(&fx.paths.lock));
            main_scores_with(&fx.paths, true, |_t, _tg, out| {
                assert!(probe_locked(&fx.paths.lock));
                called.borrow_mut().push("main");
                Ok(fx.write_scores(out, 2.0))
            })
        },
    )
    .unwrap();
    assert_eq!(rc, 0);
    assert_eq!(*called.borrow(), vec!["candidate", "main"]);
    // Lock must be released after gate_with returns. A git child forked by a
    // parallel test can hold the inherited fd until its exec, so poll briefly.
    let freed = (0..200).any(|_| {
        let free = !probe_locked(&fx.paths.lock);
        if !free {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        free
    });
    assert!(freed);
}

#[test]
fn selected_inventory_rejects_partial_results() {
    let selected = vec![
        PoseEntry {
            map: "a".into(),
            spot: "one".into(),
            json_path: PathBuf::new(),
            ps2_png: PathBuf::new(),
        },
        PoseEntry {
            map: "a".into(),
            spot: "two".into(),
            json_path: PathBuf::new(),
            ps2_png: PathBuf::new(),
        },
        PoseEntry {
            map: "b".into(),
            spot: "one".into(),
            json_path: PathBuf::new(),
            ps2_png: PathBuf::new(),
        },
    ];
    let full: Vec<ScoreRow> = selected
        .iter()
        .map(|e| ScoreRow {
            map: e.map.clone(),
            spot: e.spot.clone(),
            bearing: String::new(),
            block: 1.0,
            dluma: 0.0,
            p99_ps2: 0.0,
            p99_port: 0.0,
            dp99: 0.0,
            eye_error_m: 0.0,
        })
        .collect();
    assert!(validate_inventory(&selected, &full).is_ok());
    assert!(validate_inventory(&selected, &full[..1]).is_err());
    assert!(validate_inventory(&selected, &full[..2]).is_err());
    assert!(validate_inventory(&selected, &[]).is_err());
}

#[test]
fn gate_and_historical_intersection() {
    let fx = Fixture::new();
    let d = fx.root.join("g");
    fs::create_dir_all(d.join("tree")).unwrap();

    let write_keys = |p: &Path, keys: &[(&str, &str)]| {
        let rows: Vec<ScoreRow> = keys
            .iter()
            .map(|&(m, s)| ScoreRow {
                map: m.into(),
                spot: s.into(),
                bearing: String::new(),
                block: 2.0,
                dluma: 0.0,
                p99_ps2: 0.0,
                p99_port: 0.0,
                dp99: 0.0,
                eye_error_m: 0.0,
            })
            .collect();
        write_scores_csv(p, &rows).unwrap();
    };

    type PairList<'a> = &'a [(&'a str, &'a str)];
    let cases: [(PairList<'_>, PairList<'_>, bool); 3] = [
        (&[], &[], false),
        (&[("a", "old")], &[("b", "new")], false),
        (
            &[("a", "old"), ("a", "common")],
            &[("a", "common"), ("a", "added")],
            true,
        ),
    ];
    for (old, new, expected_ok) in cases {
        let base_csv = d.join("base.csv");
        write_keys(&base_csv, old);
        write_keys(&d.join("tree/scores.csv"), new);
        let rc = gate_with(
            &fx.paths,
            &d,
            &HashSet::new(),
            0.5,
            Some(&base_csv),
            |_| {
                Ok(RunTreeResult {
                    pm: BTreeMap::new(),
                    allm: 2.0,
                    head: "head".into(),
                })
            },
            || Ok(None),
        )
        .unwrap();
        assert_eq!(rc == 0, expected_ok);
        let payload: Value =
            serde_json::from_str(&fs::read_to_string(d.join("parity.json")).unwrap()).unwrap();
        assert_eq!(
            payload["status"],
            if expected_ok { "compared" } else { "error" }
        );
    }

    let rc = gate_with(
        &fx.paths,
        &d,
        &HashSet::new(),
        0.5,
        None,
        |_| {
            Ok(RunTreeResult {
                pm: BTreeMap::new(),
                allm: 2.0,
                head: "head".into(),
            })
        },
        || Ok(None),
    )
    .unwrap();
    assert_eq!(rc, 3);
}

#[test]
fn png_roundtrip_and_identical_score_is_zero() {
    let tmp = tempdir().unwrap();
    let img = RgbImage::new(W, H, [120, 80, 40]);
    let p1 = tmp.path().join("a.png");
    let p2 = tmp.path().join("b.png");
    encode_png_rgb(&p1, &img).unwrap();
    let img2 = RgbImage::new(W, H, [130, 80, 40]);
    encode_png_rgb(&p2, &img2).unwrap();

    let dec = decode_png_rgb(&p1).unwrap();
    assert_eq!((dec.width, dec.height), (W, H));
    assert_eq!(&dec.data[..3], &[120, 80, 40]);

    let sc_same = score_files(&p1, &p1, "bf1").unwrap();
    assert_eq!(sc_same.block, 0.0);
    assert_eq!(sc_same.dluma, 0.0);
    assert_eq!(sc_same.dp99, 0.0);

    let sc_diff = score_files(&p1, &p2, "bf2").unwrap();
    assert!((sc_diff.block - 10.0 / 3.0).abs() < 1e-9);
    assert!((sc_diff.dluma - 10.0 * 0.299).abs() < 1e-9);
}
