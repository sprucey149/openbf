use super::*;
use crate::updater::verify::hex_encode;
use sha2::{Digest, Sha256};

pub(super) fn install_version_from_payload(
    paths: &LauncherPaths,
    tag: &str,
    payload_root: &Path,
) -> Result<()> {
    let _lock = UpdateLock::acquire(&paths.install_root())?;
    install_version_from_payload_locked(paths, tag, payload_root)
}

#[test]
fn safe_rel_path_rejects_traversal_and_absolute_paths() {
    assert_eq!(
        safe_rel_path("bin/openbf-engine").unwrap(),
        PathBuf::from("bin/openbf-engine")
    );
    assert!(safe_rel_path("../escape").is_err());
    assert!(safe_rel_path("bin/../../escape").is_err());
    assert!(safe_rel_path("/etc/passwd").is_err());
    assert!(safe_rel_path("").is_err());
}

#[test]
fn plan_delta_update_reuses_unchanged_and_queues_changed_files() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_plan_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("bin").join("python").join("bin")).unwrap();

    let launcher_path = dir.join("OpenBF");
    let engine_path = dir.join("bin").join("openbf-engine");
    let ffmpeg_path = dir.join("bin").join("ffmpeg");
    let python_path = dir.join("bin").join("python").join("bin").join("python3");

    std::fs::write(&launcher_path, b"old-launcher").unwrap();
    std::fs::write(&engine_path, b"old-engine").unwrap();
    std::fs::write(&ffmpeg_path, b"unchanged-ffmpeg-binary").unwrap();
    std::fs::write(&python_path, b"unchanged-python-binary").unwrap();

    let ffmpeg_sha = sha256_file(&ffmpeg_path).unwrap();
    let python_sha = sha256_file(&python_path).unwrap();

    let files = vec![
        ManifestFile {
            rel_path: "OpenBF".to_owned(),
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
            size: 4_000_000,
            url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/OpenBF".into(),
            executable: true,
            ..Default::default()
        },
        ManifestFile {
            rel_path: "bin/openbf-engine".to_owned(),
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
            size: 8_000_000,
            url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/engine".into(),
            executable: true,
            ..Default::default()
        },
        ManifestFile {
            rel_path: "bin/openbf-bake".to_owned(),
            sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_owned(),
            size: 2_000_000,
            url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/bake".into(),
            executable: true,
            ..Default::default()
        },
        ManifestFile {
            rel_path: "bin/ffmpeg".to_owned(),
            sha256: ffmpeg_sha,
            size: 40_000_000,
            url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/ffmpeg".into(),
            executable: true,
            ..Default::default()
        },
        ManifestFile {
            rel_path: "bin/python/bin/python3".to_owned(),
            sha256: python_sha,
            size: 15_000_000,
            url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/python3".into(),
            executable: true,
            ..Default::default()
        },
    ];

    let plan = plan_delta_update(&dir, &files);
    let reused_paths: Vec<&str> = plan.reused.iter().map(|f| f.rel_path.as_str()).collect();
    let dl_paths: Vec<&str> = plan
        .to_download
        .iter()
        .map(|f| f.rel_path.as_str())
        .collect();
    assert_eq!(reused_paths, ["bin/ffmpeg", "bin/python/bin/python3"]);
    assert_eq!(dl_paths, ["OpenBF", "bin/openbf-engine", "bin/openbf-bake"]);
    assert_eq!(plan.download_bytes, 14_000_000);
    assert_eq!(plan.saved_bytes, 55_000_000);
    assert!(plan.summary().contains("reusing 2 unchanged"));

    let _ = std::fs::remove_dir_all(&dir);
}

// (rel path, bytes, executable on disk)
pub(super) type TreeFile<'a> = (&'a str, &'a [u8], bool);

pub(super) fn write_tree(root: &Path, files: &[TreeFile]) {
    for (rel, data, exec) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        set_file_mode(&path, *exec);
    }
}

/// Manifest JSON shaped like the release generator output. With
/// with_exec false the "executable" key is left out entirely.
pub(super) fn manifest_files(
    entries: &[(&str, &[u8], Option<&str>)],
    with_exec: bool,
) -> Vec<ManifestFile> {
    let list: Vec<serde_json::Value> = entries
        .iter()
        .map(|(rel, data, url)| {
            let mut v = serde_json::json!({
                "rel_path": rel,
                "sha256": hex_encode(&Sha256::digest(data)),
                "size": data.len(),
            });
            if let Some(u) = url {
                v["url"] = serde_json::Value::from(*u);
            }
            if with_exec {
                // As the generator writes it: from the staged file mode.
                v["executable"] =
                    serde_json::Value::from(!rel.ends_with(".py") && !rel.ends_with(".plist"));
            }
            v
        })
        .collect();
    serde_json::from_value(serde_json::Value::Array(list)).unwrap()
}

pub(super) fn fake_fetch(
    table: Vec<(&'static str, &'static [u8])>,
) -> impl Fn(&str, &Path, bool, u64, &AtomicBool) -> Result<String> {
    move |url, dst, _, _, _| {
        let data = table
            .iter()
            .find(|(suffix, _)| url.ends_with(suffix))
            .map(|(_, d)| *d)
            .ok_or_else(|| anyhow!("unexpected download {url}"))?;
        std::fs::write(dst, data)?;
        Ok(hex_encode(&Sha256::digest(data)))
    }
}

#[cfg(unix)]
fn is_exec(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o111 != 0
}

pub(super) fn linux_tree_v1() -> Vec<TreeFile<'static>> {
    vec![
        ("OpenBF", b"v1-launcher", true),
        ("bin/openbf-engine", b"v1-engine", true),
        ("bin/openbf-bake", b"same-bake", true),
        ("bin/ffmpeg", b"same-ffmpeg", true),
        ("bin/python/bin/python3", b"py3", true),
        ("bin/python/lib/os.py", b"os", false),
        ("bin/stale-old-file.txt", b"gone in v2", false),
    ]
}

fn linux_manifest_v2(with_exec: bool) -> Vec<ManifestFile> {
    manifest_files(
        &[
            (
                "OpenBF",
                b"v2-launcher",
                Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/l"),
            ),
            (
                "bin/openbf-engine",
                b"v2-engine",
                Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/e"),
            ),
            (
                "bin/openbf-bake",
                b"same-bake",
                Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/b"),
            ),
            (
                "bin/ffmpeg",
                b"same-ffmpeg",
                Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/f"),
            ),
            ("bin/python/bin/python3", b"py3", None),
            ("bin/python/lib/os.py", b"os", None),
        ],
        with_exec,
    )
}

fn assert_linux_v2_tree(v2: &Path) {
    assert_eq!(std::fs::read(v2.join("OpenBF")).unwrap(), b"v2-launcher");
    assert_eq!(
        std::fs::read(v2.join("bin/openbf-engine")).unwrap(),
        b"v2-engine"
    );
    assert_eq!(
        std::fs::read(v2.join("bin/openbf-bake")).unwrap(),
        b"same-bake"
    );
    assert_eq!(
        std::fs::read(v2.join("bin/ffmpeg")).unwrap(),
        b"same-ffmpeg"
    );
    assert_eq!(
        std::fs::read(v2.join("bin/python/bin/python3")).unwrap(),
        b"py3"
    );
    assert_eq!(
        std::fs::read(v2.join("bin/python/lib/os.py")).unwrap(),
        b"os"
    );
    assert!(
        !v2.join("bin/stale-old-file.txt").exists(),
        "unlisted files are not carried over"
    );
    assert!(!v2.join("openbf_data").exists());
    assert!(!v2.join(VERSION_HEALTHY_MARKER).exists());
    #[cfg(unix)]
    {
        for rel in [
            "OpenBF",
            "bin/openbf-engine",
            "bin/openbf-bake",
            "bin/ffmpeg",
            "bin/python/bin/python3",
        ] {
            assert!(is_exec(&v2.join(rel)), "{rel} must stay executable");
        }
        assert!(!is_exec(&v2.join("bin/python/lib/os.py")));
    }
}

fn run_delta(paths: &LauncherPaths, files: &[ManifestFile]) -> Result<Option<UpdateOutcome>> {
    let cancel = AtomicBool::new(false);
    let promoting = AtomicBool::new(false);
    let fetch = fake_fetch(vec![("/l", b"v2-launcher"), ("/e", b"v2-engine")]);
    apply_delta_with_fetcher(
        paths,
        "v0.2.0",
        files,
        None,
        &std::env::temp_dir(),
        false,
        &cancel,
        &promoting,
        &|_| {},
        &fetch,
    )
}

#[cfg(not(windows))]
#[test]
fn delta_update_from_versioned_install_stages_exactly_the_manifest_tree() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_ver_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v1 = dir.join("versions").join("v0.1.0");
    write_tree(&v1, &linux_tree_v1());
    VersionPointer {
        current: "v0.1.0".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();

    // Generator-shaped JSON without "executable": bits come from the active files.
    let paths = LauncherPaths::from_exe(&v1.join("OpenBF"), None);
    let outcome = run_delta(&paths, &linux_manifest_v2(false)).unwrap();
    assert_eq!(outcome, Some(UpdateOutcome::Updated("v0.2.0".into())));
    assert_linux_v2_tree(&dir.join("versions").join("v0.2.0"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(windows))]
#[test]
fn first_delta_update_from_unversioned_root_copies_whole_tree() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_root_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir, &linux_tree_v1());
    write_tree(&dir, &[("openbf_data/launcher.ron", b"()", false)]);
    assert!(!dir.join(CURRENT_POINTER_FILE).exists());

    let paths = LauncherPaths::from_exe(&dir.join("OpenBF"), None);
    let outcome = run_delta(&paths, &linux_manifest_v2(true)).unwrap();
    assert_eq!(outcome, Some(UpdateOutcome::Updated("v0.2.0".into())));
    assert_linux_v2_tree(&dir.join("versions").join("v0.2.0"));
    let ptr = VersionPointer::load(&dir).expect("pointer written");
    assert_eq!(ptr.current, "v0.2.0");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(windows))]
#[test]
fn delta_update_falls_back_to_full_archive_when_a_url_less_file_changed() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_fb_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir, &linux_tree_v1());
    let mut files = linux_manifest_v2(true);
    let os_py = files
        .iter_mut()
        .find(|f| f.rel_path == "bin/python/lib/os.py")
        .unwrap();
    os_py.sha256 = hex_encode(&Sha256::digest(b"os v2"));

    let paths = LauncherPaths::from_exe(&dir.join("OpenBF"), None);
    let outcome = run_delta(&paths, &files).unwrap();
    assert_eq!(outcome, None, "must fall back to the full archive");
    assert!(!dir.join("versions").join("v0.2.0").exists());
    assert!(!dir.join(CURRENT_POINTER_FILE).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delta_update_refuses_a_manifest_without_a_launcher() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_nol_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir, &[(format!("OpenBF{EXE_SUFFIX}").leak(), b"v1", true)]);
    let files = manifest_files(
        &[(
            "bin/openbf-engine",
            b"v2-engine",
            Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/e"),
        )],
        true,
    );
    let paths = LauncherPaths::from_exe(&dir.join(format!("OpenBF{EXE_SUFFIX}")), None);
    assert!(run_delta(&paths, &files).is_err());
    assert!(!dir.join("versions").join("v0.2.0").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(not(windows))]
#[test]
fn delta_update_rejects_duplicate_and_reserved_paths_without_touching_active_files() {
    let dir = std::env::temp_dir().join(format!("openbf_delta_dup_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write_tree(&dir, &linux_tree_v1());
    let paths = LauncherPaths::from_exe(&dir.join("OpenBF"), None);

    let mut dup = linux_manifest_v2(true);
    let bake = dup
        .iter()
        .find(|f| f.rel_path == "bin/openbf-bake")
        .unwrap()
        .clone();
    dup.push(bake);
    assert!(run_delta(&paths, &dup).is_err());
    assert_eq!(
        std::fs::read(dir.join("bin/openbf-bake")).unwrap(),
        b"same-bake"
    );

    let mut reserved = linux_manifest_v2(true);
    reserved.extend(manifest_files(
        &[("openbf_data/launcher.ron", b"x", None)],
        true,
    ));
    assert!(run_delta(&paths, &reserved).is_err());
    assert!(!dir.join("versions").join("v0.2.0").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copy_over_a_hard_linked_file_never_changes_the_link_target() {
    let dir = std::env::temp_dir().join(format!("openbf_copy_link_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let active = dir.join("active");
    let other = dir.join("other");
    let staged = dir.join("staged");
    std::fs::write(&active, b"active bytes").unwrap();
    std::fs::write(&other, b"new").unwrap();
    set_file_mode(&other, true);
    std::fs::hard_link(&active, &staged).unwrap();
    copy_or_link_file(&other, &staged, false).unwrap();
    assert_eq!(std::fs::read(&active).unwrap(), b"active bytes");
    assert_eq!(std::fs::read(&staged).unwrap(), b"new");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sweep_keeps_versions_when_pointer_is_unreadable_and_promote_needs_v_names() {
    let dir = std::env::temp_dir().join(format!("openbf_sweep_bad_ptr_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let launcher = format!("OpenBF{EXE_SUFFIX}");
    for v in ["v0.1.0", "v0.2.0"] {
        std::fs::create_dir_all(dir.join("versions").join(v)).unwrap();
        std::fs::write(dir.join("versions").join(v).join(&launcher), b"l").unwrap();
    }
    std::fs::write(dir.join(CURRENT_POINTER_FILE), b"").unwrap();
    sweep_unreferenced_versions(&dir, None);
    assert!(dir.join("versions").join("v0.1.0").is_dir());
    assert!(dir.join("versions").join("v0.2.0").is_dir());

    let stage = dir.join("versions").join("0.3.0.staging.1");
    std::fs::create_dir_all(&stage).unwrap();
    assert!(promote_staged_version(&dir, "0.3.0", &stage).is_err());
    assert!(!dir.join("versions").join("0.3.0").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn delta_update_of_macos_app_keeps_bundle_layout() {
    let mac_dir = std::env::temp_dir().join(format!("openbf_delta_mac_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&mac_dir);
    write_tree(
        &mac_dir,
        &[
            ("OpenBF.app/Contents/Info.plist", b"<plist/>", false),
            ("OpenBF.app/Contents/MacOS/OpenBF", b"mac-v1", true),
            (
                "OpenBF.app/Contents/Resources/bin/openbf-engine",
                b"mac-eng-v1",
                true,
            ),
            (
                "OpenBF.app/Contents/Resources/bin/python/bin/python3",
                b"mac-py3",
                true,
            ),
        ],
    );
    // New-style paths with the bundle prefix, plus one legacy Contents/ path.
    let files = manifest_files(
        &[
            ("OpenBF.app/Contents/Info.plist", b"<plist/>", None),
            (
                "OpenBF.app/Contents/MacOS/OpenBF",
                b"v2-launcher",
                Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/l"),
            ),
            (
                "Contents/Resources/bin/openbf-engine",
                b"v2-engine",
                Some("https://github.com/sprucey149/openbf/releases/download/v0.2.0/e"),
            ),
            (
                "OpenBF.app/Contents/Resources/bin/python/bin/python3",
                b"mac-py3",
                None,
            ),
        ],
        false,
    );
    let mac_paths =
        LauncherPaths::from_exe(&mac_dir.join("OpenBF.app/Contents/MacOS/OpenBF"), None);
    let outcome = run_delta(&mac_paths, &files).unwrap();
    assert_eq!(outcome, Some(UpdateOutcome::Updated("v0.2.0".into())));

    let root = mac_dir.join("versions").join("v0.2.0");
    let contents = root.join("OpenBF.app").join("Contents");
    assert!(contents.join("Info.plist").is_file());
    assert_eq!(
        std::fs::read(contents.join("MacOS/OpenBF")).unwrap(),
        b"v2-launcher"
    );
    assert_eq!(
        std::fs::read(contents.join("Resources/bin/openbf-engine")).unwrap(),
        b"v2-engine"
    );
    assert_eq!(
        std::fs::read(contents.join("Resources/bin/python/bin/python3")).unwrap(),
        b"mac-py3"
    );
    #[cfg(unix)]
    assert!(is_exec(&contents.join("MacOS/OpenBF")));
    assert!(find_launcher_in_version(&root).is_some());
    // Windows looks for `openbf-engine.exe`, which a macOS bundle never has.
    #[cfg(not(windows))]
    assert_eq!(
        mac_paths.runtime_bin_dir().as_deref(),
        Some(contents.join("Resources").join("bin").as_path())
    );
    let _ = std::fs::remove_dir_all(&mac_dir);
}

#[test]
fn versioned_install_stages_promotes_marks_healthy_and_cleans_previous() {
    let dir = std::env::temp_dir().join(format!("openbf_ver_install_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v1_bin = dir.join("versions").join("v0.0.9").join("bin");
    let payload = dir.join("payload");
    std::fs::create_dir_all(&v1_bin).unwrap();
    std::fs::create_dir_all(dir.join("openbf_data").join(".update_tmp_42")).unwrap();
    std::fs::create_dir_all(dir.join("versions").join("stale.staging")).unwrap();
    std::fs::create_dir_all(payload.join("bin")).unwrap();

    std::fs::write(v1_bin.join(format!("openbf-engine{EXE_SUFFIX}")), b"v1").unwrap();
    std::fs::write(
        payload
            .join("bin")
            .join(format!("openbf-engine{EXE_SUFFIX}")),
        b"v2",
    )
    .unwrap();
    std::fs::write(payload.join(format!("OpenBF{EXE_SUFFIX}")), b"v2-launcher").unwrap();

    VersionPointer {
        current: "v0.0.9".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();

    let paths = LauncherPaths::from_exe(
        &dir.join("versions")
            .join("v0.0.9")
            .join(format!("OpenBF{EXE_SUFFIX}")),
        None,
    );
    let cur_tag = format!("v{CURRENT_VERSION}");
    install_version_from_payload(&paths, &cur_tag, &payload).unwrap();

    startup_cleanup_when_unlocked(&paths);
    assert!(!dir
        .join("versions")
        .join(&cur_tag)
        .join(VERSION_HEALTHY_MARKER)
        .exists());
    assert!(dir.join("versions").join("v0.0.9").is_dir());
    assert!(!dir.join("openbf_data").join(".update_tmp_42").exists());
    assert!(!dir.join("versions").join("stale.staging").exists());

    mark_current_version_healthy(&paths);
    let ptr_after = VersionPointer::load(&dir).unwrap();
    assert_eq!(ptr_after.current, cur_tag);
    assert_eq!(ptr_after.previous, None);
    assert!(!ptr_after.pending_health);
    assert!(dir
        .join("versions")
        .join(&cur_tag)
        .join(VERSION_HEALTHY_MARKER)
        .is_file());
    assert!(!dir.join("versions").join("v0.0.9").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

/// The startup cleanup once the update lock is free. A test that just
/// released the lock can see it busy for a moment: another test thread
/// that spawns a process at that time gives the child a copy of the lock's
/// file handle until the child starts its program. Waiting for the lock
/// here, and passing it in, keeps that from skipping the sweep.
fn startup_cleanup_when_unlocked(paths: &LauncherPaths) {
    let root = paths.install_root();
    let lock = root
        .join(VERSIONS_DIR_NAME)
        .is_dir()
        .then(|| UpdateLock::acquire_with_wait(&root, std::time::Duration::from_secs(10)).unwrap());
    cleanup_and_rollback_with_lock(paths, lock);
}

#[test]
fn promoting_over_pending_version_preserves_original_rollback_target() {
    let dir = std::env::temp_dir().join(format!("openbf_pending_over_pend_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let payload = dir.join("payload");
    std::fs::create_dir_all(payload.join("bin")).unwrap();
    std::fs::write(
        payload
            .join("bin")
            .join(format!("openbf-engine{EXE_SUFFIX}")),
        b"v3",
    )
    .unwrap();

    // v0.2.0 is still pending_health over known-good v0.1.0.
    VersionPointer {
        current: "v0.2.0".to_owned(),
        previous: Some("v0.1.0".to_owned()),
        pending_health: true,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();

    let paths = LauncherPaths::from_exe(&dir.join(format!("OpenBF{EXE_SUFFIX}")), None);
    install_version_from_payload(&paths, "v0.3.0", &payload).unwrap();

    let ptr = VersionPointer::load(&dir).unwrap();
    assert_eq!(ptr.current, "v0.3.0");
    assert_eq!(
        ptr.previous.as_deref(),
        Some("v0.1.0"),
        "must preserve known-good v0.1.0 instead of unverified pending v0.2.0"
    );

    // The replaced pending v0.2.0 is swept at the next start; the rollback
    // target, the new version and folders that are not versions stay.
    let launcher = format!("OpenBF{EXE_SUFFIX}");
    for v in ["v0.1.0", "v0.2.0"] {
        std::fs::create_dir_all(dir.join("versions").join(v)).unwrap();
        std::fs::write(dir.join("versions").join(v).join(&launcher), b"l").unwrap();
    }
    std::fs::create_dir_all(dir.join("versions").join("notes")).unwrap();
    std::fs::write(dir.join("versions").join("notes").join(&launcher), b"l").unwrap();
    std::fs::create_dir_all(dir.join("versions").join("v9.9.9")).unwrap();
    startup_cleanup_when_unlocked(&paths);
    assert!(!dir.join("versions").join("v0.2.0").exists());
    assert!(dir.join("versions").join("v0.1.0").is_dir());
    assert!(dir.join("versions").join("v0.3.0").is_dir());
    assert!(dir.join("versions").join("notes").is_dir());
    assert!(
        dir.join("versions").join("v9.9.9").is_dir(),
        "no launcher: not touched"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_lock_is_exclusive_and_not_created_on_unversioned_root() {
    let dir = std::env::temp_dir().join(format!("openbf_lock_n5_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("openbf_data")).unwrap();

    // On an unversioned root (no `versions/` dir), startup_cleanup_and_rollback must NOT create `versions/`.
    let paths = LauncherPaths::from_exe(&dir.join(format!("OpenBF{EXE_SUFFIX}")), None);
    startup_cleanup_and_rollback(&paths);
    assert!(!dir.join(VERSIONS_DIR_NAME).exists());

    // The lock is exclusive while held and free again after drop.
    let lock = UpdateLock::acquire(&dir).unwrap();
    assert!(UpdateLock::try_acquire_if_versions_exist(&dir)
        .unwrap()
        .is_none());
    assert!(UpdateLock::acquire_with_wait(&dir, std::time::Duration::ZERO).is_err());
    drop(lock);
    let again = UpdateLock::acquire(&dir).expect("free after drop");
    drop(again);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_lock_blocks_concurrent_sweep_and_promote_refuses_active_version() {
    let dir = std::env::temp_dir().join(format!("openbf_lock_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let live_staging = dir.join("versions").join("v0.2.0.staging.12345");
    let live_tmp = dir.join("openbf_data").join(".update_tmp_12345");
    std::fs::create_dir_all(&live_staging).unwrap();
    std::fs::create_dir_all(&live_tmp).unwrap();
    std::fs::create_dir_all(dir.join("versions").join("v0.1.0")).unwrap();

    let paths = LauncherPaths::from_exe(&dir.join(format!("OpenBF{EXE_SUFFIX}")), None);

    let lock = UpdateLock::acquire(&dir).expect("acquire lock");
    startup_cleanup_and_rollback(&paths);
    assert!(live_staging.is_dir());
    assert!(live_tmp.is_dir());
    drop(lock);

    startup_cleanup_when_unlocked(&paths);
    assert!(!live_staging.exists());
    assert!(!live_tmp.exists());

    VersionPointer {
        current: "v0.1.0".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    let active_marker = dir.join("versions").join("v0.1.0").join("keep");
    std::fs::write(&active_marker, b"alive").unwrap();
    let bad_stage = dir.join("versions").join("v0.1.0.staging.99");
    std::fs::create_dir_all(&bad_stage).unwrap();
    assert!(promote_staged_version(&dir, "v0.1.0", &bad_stage).is_err());
    assert!(active_marker.is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn versioned_install_auto_rolls_back_and_records_skipped_version() {
    let dir = std::env::temp_dir().join(format!("openbf_ver_rollback_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prev_dir = dir.join("versions").join("v0.1.0");
    let bad_dir = dir.join("versions").join("v99.0.0");
    std::fs::create_dir_all(prev_dir.join("bin")).unwrap();
    std::fs::create_dir_all(bad_dir.join("bin")).unwrap();

    VersionPointer {
        current: "v99.0.0".to_owned(),
        previous: Some("v0.1.0".to_owned()),
        pending_health: true,
        boot_attempts: 1,
    }
    .save_atomic(&dir)
    .unwrap();

    let paths = LauncherPaths::from_exe(&dir.join(format!("OpenBF{EXE_SUFFIX}")), None);
    startup_cleanup_and_rollback(&paths);

    let ptr = VersionPointer::load(&dir).unwrap();
    assert_eq!(ptr.current, "v0.1.0");
    assert_eq!(ptr.previous, None);
    assert!(!ptr.pending_health);
    assert!(prev_dir.is_dir());
    assert!(!bad_dir.exists());
    assert_eq!(
        read_rolled_back_version(&paths.data_dir).as_deref(),
        Some("v99.0.0")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn first_versioned_update_rolls_back_to_root_on_failed_boot() {
    let dir =
        std::env::temp_dir().join(format!("openbf_first_ver_rollback_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let payload = dir.join("payload");
    std::fs::create_dir_all(payload.join("bin")).unwrap();
    std::fs::write(
        payload
            .join("bin")
            .join(format!("openbf-engine{EXE_SUFFIX}")),
        b"bad-v99",
    )
    .unwrap();

    let paths = LauncherPaths::from_exe(&dir.join(format!("OpenBF{EXE_SUFFIX}")), None);
    install_version_from_payload(&paths, "v99.0.0", &payload).unwrap();

    let mut ptr = VersionPointer::load(&dir).expect("pointer written");
    ptr.boot_attempts = 1;
    ptr.save_atomic(&dir).unwrap();

    startup_cleanup_when_unlocked(&paths);
    assert!(VersionPointer::load(&dir).is_none());
    assert!(!dir.join("versions").join("v99.0.0").exists());
    assert_eq!(
        read_rolled_back_version(&paths.data_dir).as_deref(),
        Some("v99.0.0")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn handoff_skips_older_pointer_version_and_supports_macos_app_bundle() {
    let dir = std::env::temp_dir().join(format!("openbf_handoff_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let root_exe = dir.join(format!("OpenBF{EXE_SUFFIX}"));
    let v010_dir = dir.join("versions").join("v0.1.0");
    let v030_app_macos = dir
        .join("versions")
        .join("v0.3.0")
        .join("OpenBF.app")
        .join("Contents")
        .join("MacOS");
    let v030_app_bin = dir
        .join("versions")
        .join("v0.3.0")
        .join("OpenBF.app")
        .join("Contents")
        .join("Resources")
        .join("bin");
    std::fs::create_dir_all(&v010_dir).unwrap();
    std::fs::create_dir_all(&v030_app_macos).unwrap();
    std::fs::create_dir_all(&v030_app_bin).unwrap();
    std::fs::write(&root_exe, b"root").unwrap();
    std::fs::write(v010_dir.join(format!("OpenBF{EXE_SUFFIX}")), b"old").unwrap();
    let mac_launcher = v030_app_macos.join("OpenBF");
    std::fs::write(&mac_launcher, b"mac-v030").unwrap();
    std::fs::write(
        v030_app_bin.join(format!("openbf-engine{EXE_SUFFIX}")),
        b"mac-engine",
    )
    .unwrap();

    VersionPointer {
        current: "v0.1.0".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    assert!(decide_handoff(&dir, Some(&root_exe), "0.2.0").is_none());

    VersionPointer {
        current: "v0.3.0".to_owned(),
        previous: Some("v0.1.0".to_owned()),
        pending_health: true,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    let (_, target) = decide_handoff(&dir, Some(&root_exe), "0.2.0").unwrap();
    assert_eq!(target, mac_launcher);

    let paths = LauncherPaths::from_exe(&root_exe, None);
    assert_eq!(
        paths.runtime_bin_dir().as_deref(),
        Some(v030_app_bin.as_path())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn maybe_handoff_spawns_versioned_launcher_and_rolls_back_unspawnable() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("openbf_live_handoff_n6_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let root_exe = dir.join("OpenBF");
    let v_good = dir.join("versions").join("v99.0.0");
    std::fs::create_dir_all(&v_good).unwrap();
    std::fs::write(&root_exe, b"root").unwrap();
    let good_bin = v_good.join("OpenBF");
    let ran_marker = dir.join("handed_off");
    std::fs::write(
        &good_bin,
        format!("#!/bin/sh\necho ok > '{}'\n", ran_marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&good_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    VersionPointer {
        current: "v99.0.0".to_owned(),
        previous: Some(ROOT_PREVIOUS_SENTINEL.to_owned()),
        pending_health: true,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();

    let paths = LauncherPaths::from_exe(&root_exe, None);
    assert!(
        maybe_handoff_impl(&paths, Some(&root_exe), CURRENT_VERSION),
        "must spawn versioned launcher and return true"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !ran_marker.is_file() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        ran_marker.is_file(),
        "spawned versioned launcher must actually run"
    );
    let ptr_after = VersionPointer::load(&dir).unwrap();
    assert_eq!(ptr_after.boot_attempts, 1);

    // Now test immediate spawn failure (non-executable binary -> EACCES): must roll back to root!
    let v_bad = dir.join("versions").join("v99.1.0");
    std::fs::create_dir_all(&v_bad).unwrap();
    let bad_bin = v_bad.join("OpenBF");
    std::fs::write(&bad_bin, b"not executable").unwrap();
    std::fs::set_permissions(&bad_bin, std::fs::Permissions::from_mode(0o644)).unwrap();

    VersionPointer {
        current: "v99.1.0".to_owned(),
        previous: Some(ROOT_PREVIOUS_SENTINEL.to_owned()),
        pending_health: true,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();

    assert!(!maybe_handoff_impl(
        &paths,
        Some(&root_exe),
        CURRENT_VERSION
    ));
    assert!(
        VersionPointer::load(&dir).is_none(),
        "unspawnable first versioned update must roll back and delete current.json"
    );
    assert!(!v_bad.exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn extract_tar_gz_and_zip_unpack_cleanly_and_reject_traversal_and_links() {
    let dir = std::env::temp_dir().join(format!("openbf_extract_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let tgz_path = dir.join("test.tar.gz");
    {
        let f = File::create(&tgz_path).unwrap();
        let enc = flate2::write::GzEncoder::new(f, flate2::Compression::default());
        let mut builder = tar::Builder::new(enc);
        let data = b"hello tar";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "bin/openbf-engine", &data[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    let tgz_out = dir.join("tgz_out");
    std::fs::create_dir_all(&tgz_out).unwrap();
    extract_archive(&tgz_path, &tgz_out).unwrap();
    assert_eq!(
        std::fs::read(tgz_out.join("bin").join("openbf-engine")).unwrap(),
        b"hello tar"
    );

    let zip_path = dir.join("test.zip");
    {
        let f = File::create(&zip_path).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::FileOptions::default();
        zw.start_file("bin/openbf-engine", opts).unwrap();
        zw.write_all(b"hello zip").unwrap();
        zw.finish().unwrap();
    }
    let zip_out = dir.join("zip_out");
    std::fs::create_dir_all(&zip_out).unwrap();
    extract_archive(&zip_path, &zip_out).unwrap();
    assert_eq!(
        std::fs::read(zip_out.join("bin").join("openbf-engine")).unwrap(),
        b"hello zip"
    );

    fn write_raw_tgz(path: &Path, entry_name: &str, typeflag: u8, linkname: &str, body: &[u8]) {
        let mut hdr = [0u8; 512];
        hdr[..entry_name.len()].copy_from_slice(entry_name.as_bytes());
        hdr[100..108].copy_from_slice(b"0000644\0");
        hdr[108..116].copy_from_slice(b"0000000\0");
        hdr[116..124].copy_from_slice(b"0000000\0");
        let size_oct = format!("{:011o}\0", body.len());
        hdr[124..136].copy_from_slice(size_oct.as_bytes());
        hdr[136..148].copy_from_slice(b"00000000000\0");
        hdr[148..156].copy_from_slice(b"        ");
        hdr[156] = typeflag;
        hdr[157..157 + linkname.len()].copy_from_slice(linkname.as_bytes());
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        let cksum: u32 = hdr.iter().map(|&b| u32::from(b)).sum();
        let cksum_oct = format!("{cksum:06o}\0 ");
        hdr[148..156].copy_from_slice(cksum_oct.as_bytes());

        let f = File::create(path).unwrap();
        let mut gz = flate2::write::GzEncoder::new(f, flate2::Compression::default());
        gz.write_all(&hdr).unwrap();
        if !body.is_empty() {
            gz.write_all(body).unwrap();
            let pad = (512 - (body.len() % 512)) % 512;
            if pad > 0 {
                gz.write_all(&vec![0u8; pad]).unwrap();
            }
        }
        gz.write_all(&[0u8; 1024]).unwrap();
        gz.finish().unwrap();
    }

    let bad_out = dir.join("bad_out");
    std::fs::create_dir_all(&bad_out).unwrap();

    // Tar traversal (`../escape.txt`) must fail and not write outside dest.
    let bad_trav_tgz = dir.join("trav.tar.gz");
    write_raw_tgz(&bad_trav_tgz, "../escape.txt", b'0', "", b"evil");
    assert!(extract_archive(&bad_trav_tgz, &bad_out).is_err());
    assert!(!dir.join("escape.txt").exists());

    // N6: Tar absolute path targeting a WRITABLE temp path (would succeed if safe_rel_path were removed!).
    let abs_target = dir.join("abs_escape.txt");
    let abs_str = abs_target.to_string_lossy().into_owned();
    if abs_str.len() < 100 {
        let bad_abs_tgz = dir.join("abs.tar.gz");
        write_raw_tgz(&bad_abs_tgz, &abs_str, b'0', "", b"evil");
        assert!(extract_archive(&bad_abs_tgz, &bad_out).is_err());
        assert!(!abs_target.exists());
    }

    // N6: Tar symlink and hardlink entries MUST return Err (non-hollow).
    let sym_tgz = dir.join("sym.tar.gz");
    write_raw_tgz(&sym_tgz, "bin/evil_sym", b'2', "/etc/passwd", b"");
    assert!(
        extract_archive(&sym_tgz, &bad_out).is_err(),
        "tar symlink entry must be rejected with Err"
    );

    let hard_tgz = dir.join("hard.tar.gz");
    write_raw_tgz(&hard_tgz, "bin/evil_hard", b'1', "/etc/passwd", b"");
    assert!(
        extract_archive(&hard_tgz, &bad_out).is_err(),
        "tar hardlink entry must be rejected with Err"
    );

    // Zip traversal (`../escape.txt`) must fail.
    let bad_zip = dir.join("trav.zip");
    {
        let f = File::create(&bad_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::FileOptions::default();
        zw.start_file("../escape.txt", opts).unwrap();
        zw.write_all(b"evil").unwrap();
        zw.finish().unwrap();
    }
    assert!(extract_archive(&bad_zip, &bad_out).is_err());
    assert!(!dir.join("escape.txt").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

/// End to end, headless: build stamp -> update -> relink -> data change ->
/// interrupted rebuild -> rollback, on a versioned install with a stand-in
/// engine and bake tool.
#[cfg(unix)]
#[test]
fn update_relinks_or_asks_for_a_rebuild_of_the_built_game() {
    use crate::build_stamp::{self, Freshness, RebuildReason};
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("openbf_update_rebuild_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let engine = format!("openbf-engine{EXE_SUFFIX}");
    let write_bake = |bin: &Path, maps: u32| {
        let bake = bin.join(format!("openbf-bake{EXE_SUFFIX}"));
        std::fs::write(
            &bake,
            format!("#!/bin/sh\necho '{{\"groups\":{{\"maps\":{maps}}},\"schema\":1}}'\n"),
        )
        .unwrap();
        std::fs::set_permissions(&bake, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let make_version = |root: &Path, engine_bytes: &[u8], maps: u32| {
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join(&engine), engine_bytes).unwrap();
        write_bake(&bin, maps);
        std::fs::write(root.join(format!("OpenBF{EXE_SUFFIX}")), b"launcher").unwrap();
    };

    // v0.0.9 installed and its game built (exe = engine copy, data in openbf.pak).
    let v1 = dir.join("versions").join("v0.0.9");
    make_version(&v1, b"engine-v1", 10);
    VersionPointer {
        current: "v0.0.9".to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    }
    .save_atomic(&dir)
    .unwrap();
    let paths = LauncherPaths::from_exe(&v1.join(format!("OpenBF{EXE_SUFFIX}")), None);
    assert!(paths.is_bundled_release());
    assert_eq!(build_stamp::check(&paths), Freshness::NotBuilt);

    let asset = dir.join("asset.ron");
    std::fs::write(&asset, b"baked").unwrap();
    let game_dir = paths.game_out.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&game_dir).unwrap();
    pak::write_pack_at(
        &v1.join("bin").join(&engine),
        &paths.game_out,
        &game_dir.join(pak::PAK_NAME),
        &[("assets_baked/asset.ron".to_owned(), asset.clone())],
        0,
    )
    .unwrap();
    let bake = paths.bake_bin().unwrap();
    let base = paths.base_game_bin().unwrap();
    // Built by an older launcher: no stamp yet.
    assert_eq!(
        build_stamp::check(&paths),
        Freshness::Rebuild(RebuildReason::NoStamp)
    );
    build_stamp::write(&paths.game_out, &base, &bake).unwrap();
    assert_eq!(build_stamp::check(&paths), Freshness::Current);
    let pak_before = std::fs::read(game_dir.join(pak::PAK_NAME)).unwrap();

    // An engine-only update: relink, keep the pak.
    let cur_tag = format!("v{CURRENT_VERSION}");
    let payload = dir.join("payload");
    make_version(&payload, b"engine-v2", 10);
    install_version_from_payload(&paths, &cur_tag, &payload).unwrap();
    let paths = LauncherPaths::from_exe(
        &dir.join("versions")
            .join(&cur_tag)
            .join(format!("OpenBF{EXE_SUFFIX}")),
        None,
    );
    assert_eq!(build_stamp::check(&paths), Freshness::Relink);
    build_stamp::relink(&paths).unwrap();
    assert_eq!(build_stamp::check(&paths), Freshness::Current);
    // LAN: the game is now byte for byte the installed engine (same build id).
    assert_eq!(std::fs::read(&paths.game_out).unwrap(), b"engine-v2");
    assert_eq!(
        std::fs::read(game_dir.join(pak::PAK_NAME)).unwrap(),
        pak_before
    );
    assert!(paths.is_game_ready());

    // A bake format change in the installed tools: rebuild, never relink.
    write_bake(&dir.join("versions").join(&cur_tag).join("bin"), 11);
    assert_eq!(
        build_stamp::check(&paths),
        Freshness::Rebuild(RebuildReason::DataChanged)
    );
    write_bake(&dir.join("versions").join(&cur_tag).join("bin"), 10);
    assert_eq!(build_stamp::check(&paths), Freshness::Current);

    // A rebuild that stopped after removing the stamp: still needs one.
    build_stamp::clear(&paths.game_out).unwrap();
    assert_eq!(
        build_stamp::check(&paths),
        Freshness::Rebuild(RebuildReason::NoStamp)
    );
    build_stamp::write(&paths.game_out, &paths.base_game_bin().unwrap(), &bake).unwrap();

    // Rollback to v0.0.9: the older engine is copied back in.
    let mut ptr = VersionPointer::load(&dir).unwrap();
    ptr.current = "v0.0.9".to_owned();
    ptr.previous = None;
    ptr.pending_health = false;
    ptr.save_atomic(&dir).unwrap();
    let paths = LauncherPaths::from_exe(&v1.join(format!("OpenBF{EXE_SUFFIX}")), None);
    assert_eq!(build_stamp::check(&paths), Freshness::Relink);
    build_stamp::relink(&paths).unwrap();
    assert_eq!(std::fs::read(&paths.game_out).unwrap(), b"engine-v1");
    assert_eq!(build_stamp::check(&paths), Freshness::Current);

    let _ = std::fs::remove_dir_all(&dir);
}
