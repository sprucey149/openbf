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
    platform_manifest_key, DeltaPlan, ManifestFile, ReleaseInfo, ReleaseManifest, SemVer,
    UpdateOutcome, CURRENT_VERSION,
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
            plan.download_bytes = plan.download_bytes.saturating_add(entry.fetch_bytes());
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

        install_release(
            paths,
            release,
            &manifest,
            &sums_text,
            &tmp_dir,
            allow_custom,
            cancel,
            promoting,
            on_status,
            &|url, dst, allow, max, cancel_flag| http_download(url, dst, allow, max, cancel_flag),
        )
    })();

    let _ = std::fs::remove_dir_all(&tmp_dir);
    result
}

/// Fetch url to dst, at most max bytes; returns the sha256 of the bytes.
pub(crate) type Fetch<'a> = &'a dyn Fn(&str, &Path, bool, u64, &AtomicBool) -> Result<String>;

/// Install a release whose manifest and SHA256SUMS.txt are verified: the
/// changed files on their own when that works and is smaller, else the
/// archive, checked against SHA256SUMS.txt.
#[allow(clippy::too_many_arguments)]
pub(crate) fn install_release(
    paths: &LauncherPaths,
    release: &ReleaseInfo,
    manifest: &ReleaseManifest,
    sums_text: &str,
    tmp_dir: &Path,
    allow_custom: bool,
    cancel: &AtomicBool,
    promoting: &AtomicBool,
    on_status: &dyn Fn(String),
    fetch: Fetch,
) -> Result<UpdateOutcome> {
    if manifest.full_tree {
        if let Some(plat_key) = platform_manifest_key() {
            if let Some(files) = manifest.files_for_platform(plat_key) {
                let delta = apply_delta_with_fetcher(
                    paths,
                    &release.tag,
                    files,
                    manifest.archive_sizes.get(plat_key).copied(),
                    tmp_dir,
                    allow_custom,
                    cancel,
                    promoting,
                    on_status,
                    fetch,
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
    let expected_sha = parse_sha256sums(sums_text, &release.asset_name)
        .ok_or_else(|| anyhow!("SHA256SUMS.txt does not list {}", release.asset_name))?;

    let actual_sha = fetch(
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
    archive_size: Option<u64>,
    scratch: &Path,
    allow_custom: bool,
    cancel: &AtomicBool,
    promoting: &AtomicBool,
    on_status: &dyn Fn(String),
    fetch_file: Fetch,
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
    if plan.to_download.iter().any(|e| !e.has_download()) {
        on_status("Some files are only in the full download; using it.".to_owned());
        return Ok(None);
    }
    // When most files changed, the compressed archive is the smaller download.
    if archive_size.is_some_and(|archive| plan.download_bytes >= archive) {
        on_status("Most files changed; downloading the full release.".to_owned());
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

        // Outside the staging tree, so no release file can meet it.
        let packed = scratch.join(format!("download.{}.zst", std::process::id()));
        for entry in &plan.to_download {
            let rel = safe_rel_path(&entry.rel_path)?;
            let dst = staging_dir.join(&rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            // Never write through an existing file: it may be a hard link
            // into the active version.
            let _ = std::fs::remove_file(&dst);
            let actual_sha = if entry.zurl.is_empty() {
                validate_release_url(&entry.url, allow_custom)?;
                fetch_file(&entry.url, &dst, allow_custom, MAX_DOWNLOAD_BYTES, cancel)?
            } else {
                validate_release_url(&entry.zurl, allow_custom)?;
                let _ = std::fs::remove_file(&packed);
                std::fs::create_dir_all(scratch)
                    .with_context(|| format!("creating {}", scratch.display()))?;
                let packed_sha =
                    fetch_file(&entry.zurl, &packed, allow_custom, entry.zsize, cancel);
                let packed_sha = packed_sha.inspect_err(|_| {
                    let _ = std::fs::remove_file(&packed);
                })?;
                if !packed_sha.eq_ignore_ascii_case(&entry.zsha256) {
                    let _ = std::fs::remove_file(&packed);
                    bail!(
                        "checksum mismatch for the download of {} (expected {}, got {packed_sha})",
                        entry.rel_path,
                        entry.zsha256
                    );
                }
                let unpacked = unpack_zst(&packed, &dst, entry.size)
                    .with_context(|| format!("unpacking {}", entry.rel_path));
                let _ = std::fs::remove_file(&packed);
                unpacked?;
                sha256_file(&dst)?
            };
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
        Ok(())
    })();

    if let Err(err) = stage_res {
        let _ = std::fs::remove_dir_all(&staging_dir);
        if cancel.load(Ordering::SeqCst) {
            return Err(err);
        }
        // A missing or bad per-file download: the signed archive may still
        // be fine, so use it.
        on_status(format!(
            "Per-file download failed ({err:#}); downloading the full release."
        ));
        return Ok(None);
    }
    if find_launcher_in_version(&staging_dir).is_none() {
        let _ = std::fs::remove_dir_all(&staging_dir);
        bail!("release manifest for {tag} has no launcher");
    }

    on_status(format!("Activating {tag}..."));
    promoting.store(true, Ordering::SeqCst);
    let res = promote_staged_version(&install_root, &ver_name, &staging_dir);
    promoting.store(false, Ordering::SeqCst);
    res?;
    Ok(Some(UpdateOutcome::Updated(tag.to_owned())))
}

/// Unpack a zstd download to dst, refusing more than size bytes.
fn unpack_zst(packed: &Path, dst: &Path, size: u64) -> Result<()> {
    let input = File::open(packed).with_context(|| format!("opening {}", packed.display()))?;
    use std::io::Read;
    let decoder = zstd::stream::read::Decoder::new(input)?;
    let mut out = File::create(dst).with_context(|| format!("creating {}", dst.display()))?;
    let written = std::io::copy(&mut decoder.take(size.saturating_add(1)), &mut out)?;
    if written > size {
        bail!("unpacking stopped at {written} bytes, past the {size} expected");
    }
    if written < size {
        bail!("unpacked {written} bytes, expected {size}");
    }
    Ok(())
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
#[path = "install_delta_tests.rs"]
mod delta_tests;

#[cfg(test)]
mod tests;
