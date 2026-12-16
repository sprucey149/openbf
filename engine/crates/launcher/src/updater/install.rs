//! Versioned install layout (`versions/<v>/` + atomic `current.json` pointer),
//! cross-process locking, delta staging, archive extraction, handoff, and
//! automatic health-gated rollback.

use super::net::{
    allow_custom_update_host, http_download, validate_release_url, MAX_DOWNLOAD_BYTES,
    MAX_METADATA_BYTES,
};
use super::verify::{
    parse_and_verify_manifest, parse_sha256sums, sha256_file, verify_minisign_for_tag,
};
use super::{
    platform_manifest_key, DeltaPlan, ManifestFile, ReleaseInfo, SemVer, UpdateOutcome,
    CURRENT_VERSION,
};
use crate::paths::{LauncherPaths, EXE_SUFFIX};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const CURRENT_POINTER_FILE: &str = "current.json";
const VERSION_HEALTHY_MARKER: &str = ".healthy";
const VERSIONS_DIR_NAME: &str = "versions";
const UPDATE_LOCK_FILE: &str = ".update.lock";
const ROLLED_BACK_VERSION_FILE: &str = ".rolled_back_version";
/// Sentinel stored in `VersionPointer::previous` when upgrading from an
/// unversioned root install (no prior `current.json`), so a failed first
/// update rolls back cleanly by removing `current.json` and the failed folder.
const ROOT_PREVIOUS_SENTINEL: &str = "__root__";

/// Atomic pointer stored at `<install_root>/current.json` tracking the active
/// version folder (`versions/<current>/`) and rollback target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionPointer {
    pub current: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(default)]
    pub pending_health: bool,
    #[serde(default)]
    pub boot_attempts: u32,
}

impl VersionPointer {
    pub fn load(install_root: &Path) -> Option<Self> {
        let raw = std::fs::read_to_string(install_root.join(CURRENT_POINTER_FILE)).ok()?;
        let ptr: Self = serde_json::from_str(&raw).ok()?;
        safe_version_dir_name(&ptr.current).ok()?;
        if let Some(ref prev) = ptr.previous {
            safe_version_dir_name(prev).ok()?;
        }
        Some(ptr)
    }

    pub fn save_atomic(&self, install_root: &Path) -> Result<()> {
        safe_version_dir_name(&self.current)?;
        if let Some(ref prev) = self.previous {
            safe_version_dir_name(prev)?;
        }
        let path = install_root.join(CURRENT_POINTER_FILE);
        let tmp = install_root.join(format!("{CURRENT_POINTER_FILE}.tmp"));
        let text = serde_json::to_string_pretty(self).context("serializing current.json")?;
        {
            let mut f =
                File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
            f.write_all(text.as_bytes())
                .with_context(|| format!("writing {}", tmp.display()))?;
            f.sync_all()
                .with_context(|| format!("syncing {}", tmp.display()))?;
        }
        std::fs::rename(&tmp, &path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }
}

/// Read the active version folder name from `<install_root>/current.json`, if present.
pub fn read_active_version(install_root: &Path) -> Option<String> {
    VersionPointer::load(install_root).map(|p| p.current)
}

/// Read the last rolled-back version tag stored in `openbf_data/.rolled_back_version`
/// so a broken release is not re-offered until a newer tag ships.
pub fn read_rolled_back_version(data_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(data_dir.join(ROLLED_BACK_VERSION_FILE)).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn record_rolled_back_version(data_dir: &Path, failed_tag: &str) {
    if !data_dir.is_dir() {
        let _ = std::fs::create_dir_all(data_dir);
    }
    let _ = std::fs::write(
        data_dir.join(ROLLED_BACK_VERSION_FILE),
        format!("{failed_tag}\n"),
    );
}

fn clear_rolled_back_version(data_dir: &Path) {
    let _ = std::fs::remove_file(data_dir.join(ROLLED_BACK_VERSION_FILE));
}

/// `v` then a digit, as the launcher paths expect for `versions/<v>`
/// (paths.rs and extensions profile.rs use the same rule).
fn is_version_name(name: &str) -> bool {
    name.strip_prefix('v')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

fn safe_version_dir_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        bail!("invalid version directory name '{raw}'");
    }
    Ok(trimmed.to_owned())
}

/// Cross-process update lock: an exclusive OS lock on
/// `<install_root>/versions/.update.lock`, held while the guard lives. The OS
/// drops it when the process ends, even on a crash, so it never goes stale.
/// The file itself is left in place; only the lock on it matters.
struct UpdateLock {
    _file: File,
}

impl UpdateLock {
    fn try_acquire_with_options(
        install_root: &Path,
        create_versions_dir: bool,
    ) -> Result<Option<Self>> {
        let versions_dir = install_root.join(VERSIONS_DIR_NAME);
        if !versions_dir.is_dir() {
            if !create_versions_dir {
                return Ok(None);
            }
            std::fs::create_dir_all(&versions_dir)
                .with_context(|| format!("creating {}", versions_dir.display()))?;
        }
        let path = versions_dir.join(UPDATE_LOCK_FILE);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .with_context(|| format!("opening {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _file: file })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => {
                Err(e).with_context(|| format!("locking {}", path.display()))
            }
        }
    }

    fn try_acquire_if_versions_exist(install_root: &Path) -> Result<Option<Self>> {
        Self::try_acquire_with_options(install_root, false)
    }

    /// Wait up to a minute: the startup sweep may hold the lock briefly.
    fn acquire(install_root: &Path) -> Result<Self> {
        Self::acquire_with_wait(install_root, std::time::Duration::from_secs(60))
    }

    fn acquire_with_wait(install_root: &Path, wait: std::time::Duration) -> Result<Self> {
        let deadline = std::time::Instant::now() + wait;
        loop {
            if let Some(lock) = Self::try_acquire_with_options(install_root, true)? {
                return Ok(lock);
            }
            if std::time::Instant::now() >= deadline {
                bail!("another update is already in progress");
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

fn find_launcher_in_version(ver_dir: &Path) -> Option<PathBuf> {
    for rel in [
        PathBuf::from(format!("OpenBF{EXE_SUFFIX}")),
        PathBuf::from(format!("openbf-launcher{EXE_SUFFIX}")),
        PathBuf::from("OpenBF.app")
            .join("Contents")
            .join("MacOS")
            .join("OpenBF"),
    ] {
        let p = ver_dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Decide whether the running launcher (`current_exe` at `current_version`)
/// should hand off to the version referenced by `<install_root>/current.json`.
///
/// Only hands off when `pointer.current >= current_version` (S2) and the
/// target binary exists and differs from `current_exe`.
pub fn decide_handoff(
    install_root: &Path,
    current_exe: Option<&Path>,
    current_version: &str,
) -> Option<(VersionPointer, PathBuf)> {
    let ptr = VersionPointer::load(install_root)?;
    let ptr_ver = SemVer::parse(&ptr.current)?;
    let cur_ver = SemVer::parse(current_version)?;
    if ptr_ver < cur_ver {
        return None;
    }
    let target_dir = install_root.join(VERSIONS_DIR_NAME).join(&ptr.current);
    let target_exe = find_launcher_in_version(&target_dir)?;
    if let (Some(cur), Ok(tgt_canon)) = (
        current_exe.and_then(|p| p.canonicalize().ok()),
        target_exe.canonicalize(),
    ) {
        if cur == tgt_canon {
            return None;
        }
    }
    Some((ptr, target_exe))
}

fn rollback_failed_version(
    install_root: &Path,
    data_dir: &Path,
    failed: &str,
    prev: &str,
) -> Option<VersionPointer> {
    record_rolled_back_version(data_dir, failed);
    if prev == ROOT_PREVIOUS_SENTINEL {
        let _ = std::fs::remove_file(install_root.join(CURRENT_POINTER_FILE));
        let _ = std::fs::remove_dir_all(install_root.join(VERSIONS_DIR_NAME).join(failed));
        return None;
    }
    let rolled = VersionPointer {
        current: prev.to_owned(),
        previous: None,
        pending_health: false,
        boot_attempts: 0,
    };
    if rolled.save_atomic(install_root).is_ok() && failed != prev {
        let _ = std::fs::remove_dir_all(install_root.join(VERSIONS_DIR_NAME).join(failed));
    }
    Some(rolled)
}

/// If `<install_root>/current.json` points to a different versioned launcher
/// binary (`>= CURRENT_VERSION`), hand off execution to it. If a newly installed
/// version already failed to write `.healthy` on a previous boot attempt (or
/// fails to spawn), automatically roll `current.json` back to `previous` first.
///
/// Returns `true` if a child launcher was spawned and the caller should exit.
pub fn maybe_handoff_to_current_version(paths: &LauncherPaths) -> bool {
    if std::env::var_os("OPENBF_NO_HANDOFF").is_some() {
        return false;
    }
    let current_exe = std::env::current_exe().ok();
    maybe_handoff_impl(paths, current_exe.as_deref(), CURRENT_VERSION)
}

fn maybe_handoff_impl(
    paths: &LauncherPaths,
    current_exe: Option<&Path>,
    current_version: &str,
) -> bool {
    let install_root = paths.install_root();

    if let Some(ptr) = VersionPointer::load(&install_root) {
        if ptr.pending_health && ptr.boot_attempts >= 1 {
            let healthy = install_root
                .join(VERSIONS_DIR_NAME)
                .join(&ptr.current)
                .join(VERSION_HEALTHY_MARKER)
                .is_file();
            if !healthy {
                if let Some(prev) = ptr.previous.clone() {
                    let failed = ptr.current.clone();
                    if rollback_failed_version(&install_root, &paths.data_dir, &failed, &prev)
                        .is_none()
                    {
                        return false;
                    }
                }
            }
        }
    }

    let Some((mut ptr, target_exe)) = decide_handoff(&install_root, current_exe, current_version)
    else {
        return false;
    };

    if ptr.pending_health {
        ptr.boot_attempts = ptr.boot_attempts.saturating_add(1);
        let _ = ptr.save_atomic(&install_root);
    }

    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let spawn_res = std::process::Command::new(&target_exe)
        .args(&args)
        .env("OPENBF_NO_HANDOFF", "1")
        .spawn();
    if spawn_res.is_ok() {
        return true;
    }

    // Spawning the pending version failed immediately: roll back to `previous`.
    if ptr.pending_health {
        if let Some(prev) = ptr.previous.clone() {
            let failed = ptr.current.clone();
            let Some(rolled) =
                rollback_failed_version(&install_root, &paths.data_dir, &failed, &prev)
            else {
                return false;
            };
            if let Some(prev_exe) = find_launcher_in_version(
                &install_root.join(VERSIONS_DIR_NAME).join(&rolled.current),
            ) {
                let same_as_self = current_exe
                    .and_then(|p| p.canonicalize().ok())
                    .zip(prev_exe.canonicalize().ok())
                    .is_some_and(|(a, b)| a == b);
                if !same_as_self
                    && std::process::Command::new(&prev_exe)
                        .args(&args)
                        .env("OPENBF_NO_HANDOFF", "1")
                        .spawn()
                        .is_ok()
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Startup housekeeping for versioned installs (called before window/GPU init):
/// 1. Acquires the update lock (without creating `versions/` if absent) before
///    sweeping stale `openbf_data/.update_tmp_*` and `versions/*.staging*`.
/// 2. If `current.json` has `pending_health == true` with `boot_attempts >= 1`
///    and no `.healthy` marker, rolls `current.json` back to `previous` (or
///    removes it for first-update rollback), removes the broken version folder,
///    and records the failed tag so it is not re-offered.
///
/// Does NOT write `.healthy` or delete `versions/<previous>/`; that happens in
/// [`mark_current_version_healthy`] after the first rendered frame (S1).
pub fn startup_cleanup_and_rollback(paths: &LauncherPaths) {
    let install_root = paths.install_root();
    let lock = if install_root.join(VERSIONS_DIR_NAME).is_dir() {
        UpdateLock::try_acquire_if_versions_exist(&install_root)
            .ok()
            .flatten()
    } else {
        None
    };
    cleanup_and_rollback_with_lock(paths, lock);
}

/// The body of [`startup_cleanup_and_rollback`] with the update lock already
/// tried. The sweeps run only when `lock` is held.
fn cleanup_and_rollback_with_lock(paths: &LauncherPaths, lock: Option<UpdateLock>) {
    let install_root = paths.install_root();
    let versions_dir = install_root.join(VERSIONS_DIR_NAME);
    if !versions_dir.is_dir() {
        sweep_update_tmp_dirs(&paths.data_dir);
    }
    if lock.is_some() {
        sweep_update_tmp_dirs(&paths.data_dir);
        sweep_staging_version_dirs(&versions_dir);
    }

    rollback_if_boot_failed(paths, &install_root);

    // Folders no longer referenced (a pending version replaced by a newer
    // one, leftovers of an interrupted update) go on a background thread
    // that keeps the update lock until it is done.
    if let Some(lock) = lock {
        let running = std::env::current_exe()
            .ok()
            .and_then(|p| p.canonicalize().ok());
        #[cfg(not(test))]
        std::thread::spawn(move || {
            sweep_unreferenced_versions(&install_root, running.as_deref());
            drop(lock);
        });
        #[cfg(test)]
        {
            sweep_unreferenced_versions(&install_root, running.as_deref());
            drop(lock);
        }
    }
}

fn rollback_if_boot_failed(paths: &LauncherPaths, install_root: &Path) {
    let Some(ptr) = VersionPointer::load(install_root) else {
        return;
    };
    if !ptr.pending_health {
        return;
    }

    let current_ver = SemVer::parse(CURRENT_VERSION);
    let target_ver = SemVer::parse(&ptr.current);
    let cur_dir = install_root.join(VERSIONS_DIR_NAME).join(&ptr.current);
    let healthy_path = cur_dir.join(VERSION_HEALTHY_MARKER);

    if (current_ver.is_none() || current_ver != target_ver)
        && ptr.boot_attempts >= 1
        && !healthy_path.is_file()
    {
        if let Some(prev) = ptr.previous.clone() {
            let failed = ptr.current.clone();
            let _ = rollback_failed_version(install_root, &paths.data_dir, &failed, &prev);
        }
    }
}

/// Remove version folders that are neither `current` nor `previous`. Only
/// folders that look like installed versions (a version name and a launcher
/// inside) are touched, and never the one the running exe lives in.
fn sweep_unreferenced_versions(install_root: &Path, running_exe: Option<&Path>) {
    let versions_dir = install_root.join(VERSIONS_DIR_NAME);
    let ptr = VersionPointer::load(install_root);
    if ptr.is_none() && install_root.join(CURRENT_POINTER_FILE).exists() {
        // Unreadable pointer (e.g. truncated by power loss): keep everything.
        return;
    }
    let keep: Vec<String> = ptr
        .map(|p| {
            [Some(p.current), p.previous]
                .into_iter()
                .flatten()
                .collect()
        })
        .unwrap_or_default();
    let Ok(rd) = std::fs::read_dir(&versions_dir) else {
        return;
    };
    for entry in rd.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let looks_like_version =
            is_version_name(&name) && safe_version_dir_name(&name).is_ok_and(|n| n == name);
        if !looks_like_version || keep.contains(&name) {
            continue;
        }
        let path = entry.path();
        if find_launcher_in_version(&path).is_none() {
            continue;
        }
        let canon = path.canonicalize().unwrap_or_else(|_| path.clone());
        if running_exe.is_some_and(|exe| exe.starts_with(&canon)) {
            continue;
        }
        let _ = std::fs::remove_dir_all(&path);
    }
}

/// Mark the running version healthy AFTER the first UI frame has been presented
/// (S1), clearing `pending_health` and deleting `versions/<previous>/` on a
/// background thread so the UI never stalls on directory removal.
pub fn mark_current_version_healthy(paths: &LauncherPaths) {
    let install_root = paths.install_root();
    let Some(mut ptr) = VersionPointer::load(&install_root) else {
        return;
    };
    if !ptr.pending_health {
        return;
    }
    let current_ver = SemVer::parse(CURRENT_VERSION);
    let target_ver = SemVer::parse(&ptr.current);
    if current_ver.is_none() || current_ver != target_ver {
        return;
    }

    let cur_dir = install_root.join(VERSIONS_DIR_NAME).join(&ptr.current);
    let healthy_path = cur_dir.join(VERSION_HEALTHY_MARKER);
    if cur_dir.is_dir() {
        if let Ok(mut f) = File::create(&healthy_path) {
            let _ = f.write_all(format!("{CURRENT_VERSION}\n").as_bytes());
            let _ = f.sync_all();
        }
    }
    let old_prev = ptr.previous.take();
    ptr.pending_health = false;
    ptr.boot_attempts = 0;
    if ptr.save_atomic(&install_root).is_ok() {
        clear_rolled_back_version(&paths.data_dir);
        if let Some(prev) = old_prev {
            if prev != ptr.current && prev != ROOT_PREVIOUS_SENTINEL {
                let prev_dir = install_root.join(VERSIONS_DIR_NAME).join(&prev);
                #[cfg(not(test))]
                std::thread::spawn(move || {
                    let _ = std::fs::remove_dir_all(prev_dir);
                });
                #[cfg(test)]
                {
                    let _ = std::fs::remove_dir_all(prev_dir);
                }
            }
        }
    }
}

fn sweep_update_tmp_dirs(data_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(data_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(".update_tmp_") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn sweep_staging_version_dirs(versions_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(versions_dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let s = name.to_string_lossy();
        if s.ends_with(".staging") || s.contains(".staging.") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Compare `files` against files already installed under `install_root` and
/// partition them into `reused` (matching SHA-256 locally) and `to_download`.
pub fn plan_delta_update(install_root: &Path, files: &[ManifestFile]) -> DeltaPlan {
    let mut plan = DeltaPlan::default();
    for entry in files {
        let matched = safe_rel_path(&entry.rel_path)
            .ok()
            .map(|rel| install_root.join(rel))
            .filter(|p| p.is_file())
            .and_then(|p| sha256_file(&p).ok())
            .is_some_and(|local_sha| local_sha.eq_ignore_ascii_case(&entry.sha256));
        if matched {
            plan.saved_bytes = plan.saved_bytes.saturating_add(entry.size);
            plan.reused.push(entry.clone());
        } else {
            plan.download_bytes = plan.download_bytes.saturating_add(entry.size);
            plan.to_download.push(entry.clone());
        }
    }
    plan
}

pub(crate) fn download_and_apply(
    paths: &LauncherPaths,
    release: &ReleaseInfo,
    cancel: &AtomicBool,
    promoting: &AtomicBool,
    on_status: &dyn Fn(String),
) -> Result<UpdateOutcome> {
    let allow_custom = allow_custom_update_host();
    let install_root = paths.install_root();
    let _lock = UpdateLock::acquire(&install_root)?;
    let tmp_dir = paths
        .data_dir
        .join(format!(".update_tmp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).with_context(|| format!("creating {}", tmp_dir.display()))?;

    let result = (|| -> Result<UpdateOutcome> {
        on_status(format!("Verifying signature for {}...", release.tag));
        let sums_path = tmp_dir.join("SHA256SUMS.txt");
        let sig_path = tmp_dir.join("SHA256SUMS.txt.minisig");
        http_download(
            &release.checksums_url,
            &sums_path,
            allow_custom,
            MAX_METADATA_BYTES,
            cancel,
        )?;
        http_download(
            &release.checksums_sig_url,
            &sig_path,
            allow_custom,
            MAX_METADATA_BYTES,
            cancel,
        )?;

        let sums_bytes = std::fs::read(&sums_path).context("reading SHA256SUMS.txt")?;
        let sig_text =
            std::fs::read_to_string(&sig_path).context("reading SHA256SUMS.txt.minisig")?;
        verify_minisign_for_tag(&sums_bytes, &sig_text, &release.tag)
            .context("verifying SHA256SUMS.txt.minisig signature")?;
        let sums_text = String::from_utf8(sums_bytes).context("SHA256SUMS.txt is not UTF-8")?;

        on_status(format!("Checking release manifest for {}...", release.tag));
        let expected_manifest_sha = parse_sha256sums(&sums_text, "release-manifest.json")
            .ok_or_else(|| anyhow!("SHA256SUMS.txt does not list release-manifest.json"))?;
        let manifest_path = tmp_dir.join("release-manifest.json");
        let actual_manifest_sha = http_download(
            &release.manifest_url,
            &manifest_path,
            allow_custom,
            MAX_METADATA_BYTES,
            cancel,
        )?;
        if actual_manifest_sha != expected_manifest_sha {
            bail!(
                "checksum mismatch for release-manifest.json (expected {expected_manifest_sha}, got {actual_manifest_sha})"
            );
        }
        let manifest_raw =
            std::fs::read_to_string(&manifest_path).context("reading release-manifest.json")?;
        let manifest = parse_and_verify_manifest(&manifest_raw, &release.tag)?;

        if manifest.full_tree {
            if let Some(plat_key) = platform_manifest_key() {
                if let Some(files) = manifest.files_for_platform(plat_key) {
                    let delta = apply_delta_with_fetcher(
                        paths,
                        &release.tag,
                        files,
                        allow_custom,
                        cancel,
                        promoting,
                        on_status,
                        &|url, dst, allow, cancel_flag| {
                            http_download(url, dst, allow, MAX_DOWNLOAD_BYTES, cancel_flag)
                        },
                    )?;
                    if let Some(outcome) = delta {
                        return Ok(outcome);
                    }
                }
            }
        }

        // Fallback to full platform archive verified against signed SHA256SUMS.txt.
        on_status(format!("Downloading {}...", release.tag));
        let archive_path = tmp_dir.join(&release.asset_name);
        let expected_sha = parse_sha256sums(&sums_text, &release.asset_name)
            .ok_or_else(|| anyhow!("SHA256SUMS.txt does not list {}", release.asset_name))?;

        let actual_sha = http_download(
            &release.asset_url,
            &archive_path,
            allow_custom,
            MAX_DOWNLOAD_BYTES,
            cancel,
        )?;
        if actual_sha != expected_sha {
            bail!(
                "checksum mismatch for {} (expected {expected_sha}, got {actual_sha})",
                release.asset_name
            );
        }

        on_status(format!("Extracting {}...", release.tag));
        let unpack_dir = tmp_dir.join("unpacked");
        std::fs::create_dir_all(&unpack_dir)?;
        extract_archive(&archive_path, &unpack_dir)?;

        let payload_root = find_payload_root(&unpack_dir)?;
        on_status(format!("Activating {}...", release.tag));
        promoting.store(true, Ordering::SeqCst);
        let res = install_version_from_payload_locked(paths, &release.tag, &payload_root);
        promoting.store(false, Ordering::SeqCst);
        res?;
        Ok(UpdateOutcome::Updated(release.tag.clone()))
    })();

    let _ = std::fs::remove_dir_all(&tmp_dir);
    result
}

fn active_version_source_root(paths: &LauncherPaths) -> (PathBuf, bool) {
    let install_root = paths.install_root();
    if let Some(cur) = read_active_version(&install_root) {
        let ver_dir = install_root.join(VERSIONS_DIR_NAME).join(cur);
        if ver_dir.is_dir() {
            return (ver_dir, true);
        }
    }
    if paths.exe_dir.file_name().is_some_and(|n| n == "MacOS") {
        if let Some(contents) = paths
            .exe_dir
            .parent()
            .filter(|c| c.file_name().is_some_and(|n| n == "Contents"))
        {
            if let Some(app_root) = contents
                .parent()
                .filter(|a| a.extension().is_some_and(|e| e == "app"))
            {
                if let Some(parent) = app_root.parent() {
                    return (parent.to_path_buf(), false);
                }
            }
        }
    }
    (paths.exe_dir.clone(), false)
}

fn normalize_manifest_rel_path(raw: &str, active_has_macos_app: bool) -> Result<PathBuf> {
    let rel = safe_rel_path(raw)?;
    if active_has_macos_app
        && rel
            .components()
            .next()
            .is_some_and(|c| c.as_os_str() == "Contents")
    {
        return Ok(PathBuf::from("OpenBF.app").join(rel));
    }
    Ok(rel)
}

#[allow(clippy::too_many_arguments)]
fn apply_delta_with_fetcher(
    paths: &LauncherPaths,
    tag: &str,
    files: &[ManifestFile],
    allow_custom: bool,
    cancel: &AtomicBool,
    promoting: &AtomicBool,
    on_status: &dyn Fn(String),
    fetch_file: &dyn Fn(&str, &Path, bool, &AtomicBool) -> Result<String>,
) -> Result<Option<UpdateOutcome>> {
    let install_root = paths.install_root();
    let (active_root, _is_versioned_dir) = active_version_source_root(paths);
    let active_has_macos_app = active_root.join("OpenBF.app").is_dir();

    let mut normalized_files: Vec<ManifestFile> = Vec::with_capacity(files.len());
    let mut seen = std::collections::HashSet::new();
    for entry in files {
        let rel = normalize_manifest_rel_path(&entry.rel_path, active_has_macos_app)?;
        let first = rel.components().next().map(|c| c.as_os_str().to_owned());
        if first.as_deref().is_some_and(|n| {
            n == "openbf_data" || n == VERSIONS_DIR_NAME || n == CURRENT_POINTER_FILE
        }) {
            bail!(
                "release manifest entry {} is in a reserved folder",
                entry.rel_path
            );
        }
        let norm_path = rel.to_string_lossy().replace('\\', "/");
        // Windows and macOS file systems ignore case by default.
        let key = if cfg!(any(windows, target_os = "macos")) {
            norm_path.to_lowercase()
        } else {
            norm_path.clone()
        };
        if !seen.insert(key) {
            bail!("release manifest lists {} twice", entry.rel_path);
        }
        let mut norm = entry.clone();
        norm.rel_path = norm_path;
        normalized_files.push(norm);
    }

    let plan = plan_delta_update(&active_root, &normalized_files);
    if plan.to_download.is_empty() {
        return Ok(Some(UpdateOutcome::AlreadyCurrent(tag.to_owned())));
    }
    // A changed file with no own download (e.g. part of bin/python) is only
    // in the full archive: let the caller use that instead.
    if plan.to_download.iter().any(|e| e.url.is_empty()) {
        on_status("Some files are only in the full download; using it.".to_owned());
        return Ok(None);
    }
    on_status(plan.summary());

    let ver_name = safe_version_dir_name(tag)?;
    let versions_dir = install_root.join(VERSIONS_DIR_NAME);
    std::fs::create_dir_all(&versions_dir)
        .with_context(|| format!("creating {}", versions_dir.display()))?;
    let staging_dir = versions_dir.join(format!("{ver_name}.staging.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging_dir);
    std::fs::create_dir_all(&staging_dir)
        .with_context(|| format!("creating {}", staging_dir.display()))?;

    // The manifest lists the whole tree, so the new version is exactly those
    // files: nothing else is carried over from the active version.
    let stage_res = (|| -> Result<()> {
        for entry in &plan.reused {
            if cancel.load(Ordering::SeqCst) {
                bail!("update cancelled");
            }
            let rel = safe_rel_path(&entry.rel_path)?;
            let src = active_root.join(&rel);
            let dst = staging_dir.join(&rel);
            let executable = entry.executable || active_file_is_executable(&active_root, &rel);
            copy_or_link_file(&src, &dst, executable)?;
            let staged_sha = sha256_file(&dst)?;
            if !staged_sha.eq_ignore_ascii_case(&entry.sha256) {
                bail!("reused file {} changed during staging", entry.rel_path);
            }
        }

        for entry in &plan.to_download {
            validate_release_url(&entry.url, allow_custom)?;
            let rel = safe_rel_path(&entry.rel_path)?;
            let dst = staging_dir.join(&rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            // Never write through an existing file: it may be a hard link
            // into the active version.
            let _ = std::fs::remove_file(&dst);
            let actual_sha = fetch_file(&entry.url, &dst, allow_custom, cancel)?;
            let expected_sha = entry.sha256.to_ascii_lowercase();
            if actual_sha != expected_sha {
                bail!(
                    "checksum mismatch for {} (expected {expected_sha}, got {actual_sha})",
                    entry.rel_path
                );
            }
            let executable = entry.executable || active_file_is_executable(&active_root, &rel);
            set_file_mode(&dst, executable);
        }
        if find_launcher_in_version(&staging_dir).is_none() {
            bail!("release manifest for {tag} has no launcher");
        }
        Ok(())
    })();

    if let Err(err) = stage_res {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    on_status(format!("Activating {tag}..."));
    promoting.store(true, Ordering::SeqCst);
    let res = promote_staged_version(&install_root, &ver_name, &staging_dir);
    promoting.store(false, Ordering::SeqCst);
    res?;
    Ok(Some(UpdateOutcome::Updated(tag.to_owned())))
}

/// Keep the executable bit of the file this entry replaces, so a manifest
/// that omits the flag never strips it.
fn active_file_is_executable(active_root: &Path, rel: &Path) -> bool {
    let path = active_root.join(rel);
    std::fs::metadata(&path).is_ok_and(|m| is_file_executable(&path, &m))
}

fn install_version_from_payload_locked(
    paths: &LauncherPaths,
    tag: &str,
    payload_root: &Path,
) -> Result<()> {
    let install_root = paths.install_root();
    let ver_name = safe_version_dir_name(tag)?;
    let versions_dir = install_root.join(VERSIONS_DIR_NAME);
    std::fs::create_dir_all(&versions_dir)
        .with_context(|| format!("creating {}", versions_dir.display()))?;
    let staging_dir = versions_dir.join(format!("{ver_name}.staging.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging_dir);
    std::fs::create_dir_all(&staging_dir)
        .with_context(|| format!("creating {}", staging_dir.display()))?;

    let copy_res = copy_payload_tree(payload_root, payload_root, &staging_dir);
    if let Err(err) = copy_res {
        let _ = std::fs::remove_dir_all(&staging_dir);
        return Err(err);
    }
    promote_staged_version(&install_root, &ver_name, &staging_dir)
}

fn promote_staged_version(install_root: &Path, ver_name: &str, staging_dir: &Path) -> Result<()> {
    let versions_dir = install_root.join(VERSIONS_DIR_NAME);
    let final_dir = versions_dir.join(ver_name);
    if !is_version_name(ver_name) {
        let _ = std::fs::remove_dir_all(staging_dir);
        bail!("release tag '{ver_name}' must look like v1.2.3");
    }
    let prev_ptr = VersionPointer::load(install_root);
    if prev_ptr.as_ref().is_some_and(|p| p.current == ver_name) {
        let _ = std::fs::remove_dir_all(staging_dir);
        bail!("refusing to overwrite currently active version '{ver_name}'");
    }
    // If installing over a still-pending (unverified) version, keep the older
    // known-good `previous` rollback target instead of replacing it with the
    // unverified pending version.
    let previous = match prev_ptr {
        Some(p) if p.pending_health => p
            .previous
            .or_else(|| Some(ROOT_PREVIOUS_SENTINEL.to_owned())),
        Some(p) => Some(p.current),
        None => Some(ROOT_PREVIOUS_SENTINEL.to_owned()),
    };

    if final_dir.exists() {
        std::fs::remove_dir_all(&final_dir)
            .with_context(|| format!("clearing previous {}", final_dir.display()))?;
    }
    if let Err(err) = std::fs::rename(staging_dir, &final_dir) {
        let _ = std::fs::remove_dir_all(staging_dir);
        return Err(err).with_context(|| format!("promoting {}", final_dir.display()));
    }

    let next_ptr = VersionPointer {
        current: ver_name.to_owned(),
        previous,
        pending_health: true,
        boot_attempts: 0,
    };
    next_ptr.save_atomic(install_root)
}

fn copy_payload_tree(root: &Path, dir: &Path, dst_root: &Path) -> Result<usize> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());
    let mut count = 0usize;
    for entry in entries {
        let src = entry.path();
        let rel = src
            .strip_prefix(root)
            .context("computing staged relative path")?;
        if rel
            .components()
            .next()
            .is_some_and(|c| c.as_os_str() == "openbf_data")
        {
            continue;
        }
        let meta = std::fs::symlink_metadata(&src)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            count += copy_payload_tree(root, &src, dst_root)?;
        } else if meta.is_file() {
            let executable = is_file_executable(&src, &meta);
            copy_or_link_file(&src, &dst_root.join(rel), executable)?;
            count += 1;
        }
    }
    if root == dir && count == 0 {
        bail!("downloaded archive contained no files to install");
    }
    Ok(count)
}

fn copy_or_link_file(src: &Path, dst: &Path, executable: bool) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    // A file already at dst may be a hard link to an active file: replace it,
    // never truncate it.
    let _ = std::fs::remove_file(dst);
    let mode_matches = std::fs::metadata(src)
        .ok()
        .is_some_and(|m| is_file_executable(src, &m) == executable);
    if mode_matches && std::fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    let mut reader = File::open(src).with_context(|| format!("opening {}", src.display()))?;
    let mut writer = File::create(dst).with_context(|| format!("creating {}", dst.display()))?;
    std::io::copy(&mut reader, &mut writer)
        .with_context(|| format!("copying {}", dst.display()))?;
    writer
        .sync_all()
        .with_context(|| format!("syncing {}", dst.display()))?;
    set_file_mode(dst, executable);
    Ok(())
}

fn set_file_mode(path: &Path, executable: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let _ = (path, executable);
    }
}

pub(crate) fn safe_rel_path(raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if raw.is_empty() || p.is_absolute() {
        bail!("invalid manifest path '{raw}'");
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("unsafe manifest path '{raw}'");
            }
        }
    }
    if clean.as_os_str().is_empty() {
        bail!("empty manifest path '{raw}'");
    }
    Ok(clean)
}

fn find_payload_root(unpack_dir: &Path) -> Result<PathBuf> {
    if unpack_dir.join("bin").is_dir()
        || unpack_dir
            .join("OpenBF.app")
            .join("Contents")
            .join("Resources")
            .join("bin")
            .is_dir()
    {
        return Ok(unpack_dir.to_path_buf());
    }
    for entry in std::fs::read_dir(unpack_dir)?.flatten() {
        let p = entry.path();
        if p.is_dir()
            && (p.join("bin").is_dir()
                || p.join("OpenBF.app")
                    .join("Contents")
                    .join("Resources")
                    .join("bin")
                    .is_dir())
        {
            return Ok(p);
        }
    }
    bail!("downloaded archive does not contain an OpenBF release layout (missing bin/)")
}

fn is_file_executable(path: &Path, meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = path;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        !EXE_SUFFIX.is_empty()
            && path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(EXE_SUFFIX))
    }
}

/// Extract a `.tar.gz` or `.zip` update archive in pure Rust, rejecting path
/// traversal, absolute paths, symlinks, and hardlinks (N6).
pub(crate) fn extract_archive(archive: &Path, dest: &Path) -> Result<()> {
    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".zip") {
        extract_zip(archive, dest)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_tar_gz(archive, dest)
    } else {
        bail!("unsupported archive format: {}", archive.display());
    }
}

fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<()> {
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    let gz = flate2::read::GzDecoder::new(std::io::BufReader::new(file));
    let mut tar = tar::Archive::new(gz);
    for entry in tar
        .entries()
        .with_context(|| format!("reading tar entries in {}", archive.display()))?
    {
        let mut entry = entry.context("reading tar entry")?;
        let etype = entry.header().entry_type();
        let raw_path = entry.path().context("reading tar entry path")?;
        let raw_str = raw_path.to_string_lossy();
        if etype.is_symlink() || etype.is_hard_link() {
            bail!("refusing link entry in tar archive: '{raw_str}'");
        }
        let rel = safe_rel_path(&raw_str)?;
        let out_path = dest.join(&rel);
        if etype.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else if etype.is_file() {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)
                .with_context(|| format!("creating {}", out_path.display()))?;
            std::io::copy(&mut entry, &mut out)
                .with_context(|| format!("extracting {}", out_path.display()))?;
            #[cfg(unix)]
            if let Ok(mode) = entry.header().mode() {
                use std::os::unix::fs::PermissionsExt;
                let perms = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
                let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(perms));
            }
        }
    }
    Ok(())
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<()> {
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .with_context(|| format!("opening zip {}", archive.display()))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).context("reading zip entry")?;
        let Some(rel_raw) = entry.enclosed_name().map(Path::to_path_buf) else {
            bail!("unsafe path in zip archive: {}", entry.name());
        };
        let rel = safe_rel_path(&rel_raw.to_string_lossy())?;
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)
                .with_context(|| format!("creating {}", out_path.display()))?;
            std::io::copy(&mut entry, &mut out)
                .with_context(|| format!("extracting {}", out_path.display()))?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let perms = if mode & 0o111 != 0 { 0o755 } else { 0o644 };
                let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(perms));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "install_python_tests.rs"]
mod python_tests;

#[cfg(test)]
mod tests {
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
        let dir =
            std::env::temp_dir().join(format!("openbf_delta_plan_test_{}", std::process::id()));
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
                sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                    .to_owned(),
                size: 4_000_000,
                url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/OpenBF".into(),
                executable: true,
            },
            ManifestFile {
                rel_path: "bin/openbf-engine".to_owned(),
                sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    .to_owned(),
                size: 8_000_000,
                url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/engine".into(),
                executable: true,
            },
            ManifestFile {
                rel_path: "bin/openbf-bake".to_owned(),
                sha256: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
                    .to_owned(),
                size: 2_000_000,
                url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/bake".into(),
                executable: true,
            },
            ManifestFile {
                rel_path: "bin/ffmpeg".to_owned(),
                sha256: ffmpeg_sha,
                size: 40_000_000,
                url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/ffmpeg".into(),
                executable: true,
            },
            ManifestFile {
                rel_path: "bin/python/bin/python3".to_owned(),
                sha256: python_sha,
                size: 15_000_000,
                url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/python3".into(),
                executable: true,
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
    ) -> impl Fn(&str, &Path, bool, &AtomicBool) -> Result<String> {
        move |url, dst, _, _| {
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
        let dir =
            std::env::temp_dir().join(format!("openbf_ver_install_test_{}", std::process::id()));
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
        let lock = root.join(VERSIONS_DIR_NAME).is_dir().then(|| {
            UpdateLock::acquire_with_wait(&root, std::time::Duration::from_secs(10)).unwrap()
        });
        cleanup_and_rollback_with_lock(paths, lock);
    }

    #[test]
    fn promoting_over_pending_version_preserves_original_rollback_target() {
        let dir =
            std::env::temp_dir().join(format!("openbf_pending_over_pend_{}", std::process::id()));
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
        let dir =
            std::env::temp_dir().join(format!("openbf_ver_rollback_test_{}", std::process::id()));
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

        let dir =
            std::env::temp_dir().join(format!("openbf_live_handoff_n6_{}", std::process::id()));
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

        let dir =
            std::env::temp_dir().join(format!("openbf_update_rebuild_{}", std::process::id()));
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
}
