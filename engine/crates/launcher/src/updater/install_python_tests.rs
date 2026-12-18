//! The update from v0.2.0, which bundled CPython, to a release without it.

use super::tests::{
    fake_fetch, install_version_from_payload, linux_tree_v1, manifest_files, write_tree,
};
use super::*;

// Releases after v0.2.0 ship no bin/python. The updater code here was
// unchanged since v0.2.0 when this was written (2026-12-14), so this is the
// update a v0.2.0 install runs.
#[cfg(not(windows))]
#[test]
fn update_from_v020_to_a_release_without_python() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_nopy_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let old = dir.join("versions").join("v0.2.0");
    write_tree(&old, &linux_tree_v1());
    VersionPointer {
        current: "v0.2.0".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    let url = |f: &str| {
        Some(
            format!("https://github.com/sprucey149/openbf/releases/download/v99.0.0/{f}").leak()
                as &str,
        )
    };
    let files = manifest_files(
        &[
            ("OpenBF", b"v3-launcher", url("l")),
            ("bin/openbf-engine", b"v3-engine", url("e")),
            ("bin/openbf-bake", b"same-bake", url("b")),
            ("bin/ffmpeg", b"same-ffmpeg", url("f")),
        ],
        true,
    );

    // Per-file update: nothing python is staged and no full download is needed.
    let paths = LauncherPaths::from_exe(&old.join("OpenBF"), None);
    let cancel = AtomicBool::new(false);
    let promoting = AtomicBool::new(false);
    let fetch = fake_fetch(vec![("/l", b"v3-launcher"), ("/e", b"v3-engine")]);
    let outcome = apply_delta_with_fetcher(
        &paths,
        "v99.0.0",
        &files,
        None,
        &std::env::temp_dir(),
        false,
        &cancel,
        &promoting,
        &|_| {},
        &fetch,
    )
    .unwrap();
    assert_eq!(outcome, Some(UpdateOutcome::Updated("v99.0.0".into())));
    let new = dir.join("versions").join("v99.0.0");
    assert_eq!(std::fs::read(new.join("OpenBF")).unwrap(), b"v3-launcher");
    assert_eq!(
        std::fs::read(new.join("bin/ffmpeg")).unwrap(),
        b"same-ffmpeg"
    );
    assert!(
        !new.join("bin/python").exists(),
        "no python is carried over"
    );
    // The rollback target keeps its own python.
    let ptr = VersionPointer::load(&dir).unwrap();
    assert_eq!(
        (ptr.current.as_str(), ptr.previous.as_deref()),
        ("v99.0.0", Some("v0.2.0"))
    );
    assert_eq!(
        std::fs::read(old.join("bin/python/bin/python3")).unwrap(),
        b"py3"
    );

    // A failed first boot goes back to v0.2.0 with python intact.
    let mut ptr = ptr;
    ptr.boot_attempts = 1;
    ptr.save_atomic(&dir).unwrap();
    rollback_if_boot_failed(&paths, &dir);
    assert_eq!(VersionPointer::load(&dir).unwrap().current, "v0.2.0");
    assert!(!new.exists());
    assert_eq!(
        std::fs::read(old.join("bin/python/bin/python3")).unwrap(),
        b"py3"
    );

    // The full archive path: the payload has no python, so neither does the version.
    let payload = dir.join("payload");
    write_tree(
        &payload,
        &[
            ("OpenBF", b"v3-launcher", true),
            ("bin/ffmpeg", b"same-ffmpeg", true),
        ],
    );
    install_version_from_payload(&paths, "v99.0.0", &payload).unwrap();
    assert!(new.join("bin/ffmpeg").is_file());
    assert!(!new.join("bin/python").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// A fresh v0.2.0 download: the archive unpacked as is, bin/python beside
// the launcher, no versions/ and no current.json. The update lands in
// versions/ without python, and the old tree is left alone and unused.
#[cfg(not(windows))]
#[test]
fn update_from_a_plain_v020_unpack_ignores_its_python() {
    let dir = std::env::temp_dir().join(format!("openbf_root_nopy_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir, &linux_tree_v1());
    assert!(read_active_version(&dir).is_none());
    let url = |f: &str| {
        Some(
            format!("https://github.com/sprucey149/openbf/releases/download/v99.0.0/{f}").leak()
                as &str,
        )
    };
    let files = manifest_files(
        &[
            ("OpenBF", b"v3-launcher", url("l")),
            ("bin/openbf-engine", b"v3-engine", url("e")),
            ("bin/openbf-bake", b"same-bake", url("b")),
            ("bin/ffmpeg", b"same-ffmpeg", url("f")),
        ],
        true,
    );
    let paths = LauncherPaths::from_exe(&dir.join("OpenBF"), None);
    assert_eq!(paths.install_root(), dir);
    let cancel = AtomicBool::new(false);
    let promoting = AtomicBool::new(false);
    let fetch = fake_fetch(vec![("/l", b"v3-launcher"), ("/e", b"v3-engine")]);
    let outcome = apply_delta_with_fetcher(
        &paths,
        "v99.0.0",
        &files,
        None,
        &std::env::temp_dir(),
        false,
        &cancel,
        &promoting,
        &|_| {},
        &fetch,
    )
    .unwrap();
    assert_eq!(outcome, Some(UpdateOutcome::Updated("v99.0.0".into())));
    let new = dir.join("versions").join("v99.0.0");
    // Unchanged files came from the plain unpack; python did not.
    assert_eq!(
        std::fs::read(new.join("bin/openbf-bake")).unwrap(),
        b"same-bake"
    );
    assert!(!new.join("bin/python").exists());
    assert_eq!(read_active_version(&dir).as_deref(), Some("v99.0.0"));
    // The new launcher finds its own runtime, never the old python.
    let new_paths = LauncherPaths::from_exe(&new.join("OpenBF"), None);
    assert_eq!(new_paths.install_root(), dir);
    assert!(!new_paths.exe_dir.join("bin/python").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

// A v0.2.0 that is itself a versions/ entry is deleted, python and all,
// once it is neither the current nor the previous version.
#[cfg(not(windows))]
#[test]
fn stale_v020_version_with_python_is_swept() {
    let dir = std::env::temp_dir().join(format!("openbf_sweep_nopy_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir.join("versions/v0.2.0"), &linux_tree_v1());
    for v in ["v99.0.0", "v0.4.0"] {
        write_tree(
            &dir.join("versions").join(v),
            &[("OpenBF", b"launcher", true), ("bin/ffmpeg", b"ff", true)],
        );
    }
    VersionPointer {
        current: "v0.4.0".to_owned(),
        previous: Some("v99.0.0".to_owned()),
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    sweep_unreferenced_versions(&dir, None);
    assert!(
        !dir.join("versions/v0.2.0").exists(),
        "the python tree is gone"
    );
    assert!(dir.join("versions/v99.0.0/OpenBF").is_file());
    assert!(dir.join("versions/v0.4.0/OpenBF").is_file());
    let _ = std::fs::remove_dir_all(&dir);
}
