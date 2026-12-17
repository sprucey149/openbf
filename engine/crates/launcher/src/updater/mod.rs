//! GitHub Releases update checker and verified versioned self-updater.
//!
//! Split across focused submodules:
//! - [`net`]: in-process `ureq` + `rustls` HTTPS client, pinned-host redirect
//!   validation, per-read idle stall timeout, cancellation, and size caps.
//! - [`verify`]: minisign Ed25519 verification (`Ed` + prehashed `ED` with
//!   BLAKE2b-512), exact signed-tag binding, and streaming SHA-256.
//! - [`install`]: immutable `versions/<v>/` staging, `current.json` atomic
//!   pointer, cross-process locking, archive extraction, handoff, and rollback.

pub mod install;
pub mod net;
pub mod verify;

use crate::paths::LauncherPaths;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub use install::{
    decide_handoff, mark_current_version_healthy, maybe_handoff_to_current_version,
    plan_delta_update, read_active_version, read_rolled_back_version, startup_cleanup_and_rollback,
    VersionPointer,
};
pub use net::{resolve_redirect_url, validate_release_url};
pub use verify::{
    parse_and_verify_manifest, parse_sha256sums, sha256_file, verify_minisign,
    verify_minisign_for_tag, verify_minisign_with_keys, verify_minisign_with_keys_for_tag,
    EMBEDDED_SIGNING_PUBKEYS,
};

/// Public GitHub Releases API endpoint (never points at a private repository).
pub const DEFAULT_RELEASE_API_URL: &str =
    "https://api.github.com/repos/sprucey149/openbf/releases/latest";

/// Current launcher/engine package version.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Parsed `major.minor.patch` semantic version (ignoring leading `v`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().trim_start_matches(['v', 'V']);
        let core = trimmed.split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

/// One file entry in `release-manifest.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    pub rel_path: String,
    pub sha256: String,
    pub size: u64,
    /// Download URL. Empty for files that are only in the full archive; those
    /// must already exist locally with this hash, or the full archive is used.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub executable: bool,
    /// The file zstd compressed, its size and the sha256 of those bytes
    /// (v0.3.0 on). Preferred over url; sha256 and size stay those of the
    /// installed file.
    #[serde(default)]
    pub zurl: String,
    #[serde(default)]
    pub zsize: u64,
    #[serde(default)]
    pub zsha256: String,
}

impl ManifestFile {
    /// Bytes fetched to get this file: the compressed asset when there is one.
    pub fn fetch_bytes(&self) -> u64 {
        if self.zurl.is_empty() {
            self.size
        } else {
            self.zsize
        }
    }

    /// True when the file can be downloaded on its own.
    pub fn has_download(&self) -> bool {
        !self.zurl.is_empty() || !self.url.is_empty()
    }
}

/// Per-file SHA-256 release manifest (`release-manifest.json`) enabling delta updates.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    /// True when each platform list names every file of the install tree.
    /// Only such manifests are used for delta updates; older partial lists
    /// fall back to the full archive.
    #[serde(default)]
    pub full_tree: bool,
    /// Per-platform file entries keyed by platform ID (e.g. `"linux-x64"`).
    #[serde(default)]
    pub platforms: BTreeMap<String, Vec<ManifestFile>>,
    /// Size of each platform archive (v0.3.0 on). The manifest is checked
    /// against the signed SHA256SUMS.txt, so this is signed too.
    #[serde(default)]
    pub archive_sizes: BTreeMap<String, u64>,
}

impl ReleaseManifest {
    /// Return the file list for `platform_key` when present and non-empty.
    pub fn files_for_platform(&self, platform_key: &str) -> Option<&[ManifestFile]> {
        self.platforms
            .get(platform_key)
            .filter(|files| !files.is_empty())
            .map(Vec::as_slice)
    }
}

/// Partition of a platform file list compared against an existing installation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeltaPlan {
    pub reused: Vec<ManifestFile>,
    pub to_download: Vec<ManifestFile>,
    pub download_bytes: u64,
    pub saved_bytes: u64,
}

impl DeltaPlan {
    pub fn summary(&self) -> String {
        if self.to_download.is_empty() {
            return format!("All {} file(s) already up to date", self.reused.len());
        }
        if self.reused.is_empty() {
            return format!(
                "Downloading {} file(s) ({})",
                self.to_download.len(),
                format_bytes(self.download_bytes)
            );
        }
        format!(
            "Downloading {} file(s) ({}), reusing {} unchanged ({} saved)",
            self.to_download.len(),
            format_bytes(self.download_bytes),
            self.reused.len(),
            format_bytes(self.saved_bytes)
        )
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Maximum number of bullet items kept per section in [`WhatsNew`].
pub const WHATS_NEW_MAX_ITEMS: usize = 4;

/// Parsed release-note highlights for the launcher's "What's New" panel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatsNew {
    pub version: String,
    #[serde(default)]
    pub added: Vec<String>,
    #[serde(default)]
    pub fixed: Vec<String>,
}

impl WhatsNew {
    pub fn parse(version: &str, body: &str) -> Self {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Section {
            Added,
            Fixed,
            Ignore,
        }

        let mut notes = Self {
            version: version.trim().to_owned(),
            added: Vec::new(),
            fixed: Vec::new(),
        };
        let mut section = Section::Added;

        for raw_line in body.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('>') {
                continue;
            }
            if trimmed.starts_with('#') {
                let heading = trimmed.trim_start_matches('#').trim().to_ascii_lowercase();
                section = if heading.contains("fix") || heading.contains("bug") {
                    Section::Fixed
                } else if heading.contains("new")
                    || heading.contains("add")
                    || heading.contains("feature")
                    || heading.contains("change")
                    || heading.contains("highlight")
                    || heading.contains("what's")
                {
                    Section::Added
                } else {
                    Section::Ignore
                };
                continue;
            }

            let (had_bullet, content) = strip_bullet_prefix(trimmed);
            if let Some(rest) = strip_ci_prefix(content, &["new:", "added:", "feat:", "feature:"]) {
                push_capped(&mut notes.added, rest);
            } else if let Some(rest) = strip_ci_prefix(content, &["fixed:", "fix:", "bugfix:"]) {
                push_capped(&mut notes.fixed, rest);
            } else if had_bullet {
                match section {
                    Section::Added => push_capped(&mut notes.added, content),
                    Section::Fixed => push_capped(&mut notes.fixed, content),
                    Section::Ignore => {}
                }
            }
        }

        notes
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.fixed.is_empty()
    }

    pub fn headline_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        for item in self.added.iter().take(2) {
            parts.push(item.as_str());
        }
        if parts.len() < 2 {
            for item in self.fixed.iter().take(2 - parts.len()) {
                parts.push(item.as_str());
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let text = serde_json::to_string_pretty(self).context("serializing whats_new.json")?;
        std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
    }

    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }
}

fn strip_bullet_prefix(line: &str) -> (bool, &str) {
    for prefix in ["- ", "* ", "• "] {
        if let Some(rest) = line.strip_prefix(prefix) {
            return (true, rest.trim());
        }
    }
    (false, line)
}

fn strip_ci_prefix<'a>(text: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let trimmed = text.trim_start_matches("**").trim_start();
    let lower = trimmed.to_ascii_lowercase();
    for p in prefixes {
        if lower.starts_with(p) {
            let rest = trimmed[p.len()..].trim_start_matches("**").trim();
            return Some(rest);
        }
    }
    None
}

fn push_capped(dst: &mut Vec<String>, item: &str) {
    let cleaned = item.trim();
    if !cleaned.is_empty() && dst.len() < WHATS_NEW_MAX_ITEMS {
        dst.push(cleaned.to_owned());
    }
}

/// Summary of an available GitHub Release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: SemVer,
    pub html_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub checksums_url: String,
    pub checksums_sig_url: String,
    pub manifest_url: String,
    pub whats_new: WhatsNew,
}

/// Outcome of applying an update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    Updated(String),
    AlreadyCurrent(String),
}

/// Live state of the background update worker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Box<ReleaseInfo>),
    Installing(String),
    InstalledRestartRequired(String),
    Failed(String),
}

/// Background worker handle owned by [`crate::ui::LauncherApp`].
pub struct UpdateWorker {
    state: Arc<Mutex<UpdateState>>,
    promoting: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl UpdateWorker {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            state: Arc::new(Mutex::new(UpdateState::Idle)),
            promoting: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            wake,
        }
    }

    pub fn snapshot(&self) -> UpdateState {
        self.state.lock().unwrap().clone()
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            *self.state.lock().unwrap(),
            UpdateState::Checking | UpdateState::Installing(_)
        )
    }

    pub fn is_installing(&self) -> bool {
        matches!(*self.state.lock().unwrap(), UpdateState::Installing(_))
    }

    pub fn is_promoting(&self) -> bool {
        self.promoting.load(Ordering::SeqCst)
    }

    pub fn cancel_download(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// True when signing keys are embedded (or `OPENBF_UPDATE_URL` is set for testing).
    pub fn updates_configured() -> bool {
        !EMBEDDED_SIGNING_PUBKEYS.is_empty() || net::allow_custom_update_host()
    }

    pub fn check_for_updates(&self, silent: bool, data_dir: std::path::PathBuf) {
        {
            let mut guard = self.state.lock().unwrap();
            if matches!(
                *guard,
                UpdateState::Checking
                    | UpdateState::Installing(_)
                    | UpdateState::InstalledRestartRequired(_)
            ) {
                return;
            }
            *guard = UpdateState::Checking;
        }
        (self.wake)();

        let state = Arc::clone(&self.state);
        let wake = Arc::clone(&self.wake);
        std::thread::spawn(move || {
            let skipped = read_rolled_back_version(&data_dir);
            let next = match check_latest_release(skipped.as_deref()) {
                Ok(Some(info)) => UpdateState::Available(Box::new(info)),
                Ok(None) => UpdateState::UpToDate,
                Err(_) if silent => UpdateState::Idle,
                Err(err) => UpdateState::Failed(format!("{err:#}")),
            };
            *state.lock().unwrap() = next;
            wake();
        });
    }

    pub fn install_update(&self, paths: LauncherPaths, release: ReleaseInfo) {
        {
            let mut guard = self.state.lock().unwrap();
            if matches!(
                *guard,
                UpdateState::Checking
                    | UpdateState::Installing(_)
                    | UpdateState::InstalledRestartRequired(_)
            ) {
                return;
            }
            *guard = UpdateState::Installing(format!("Downloading {}...", release.tag));
        }
        self.cancel.store(false, Ordering::SeqCst);
        (self.wake)();

        let state = Arc::clone(&self.state);
        let promoting = Arc::clone(&self.promoting);
        let cancel = Arc::clone(&self.cancel);
        let wake = Arc::clone(&self.wake);
        std::thread::spawn(move || {
            let progress_state = Arc::clone(&state);
            let progress_wake = Arc::clone(&wake);
            let on_status = move |msg: String| {
                *progress_state.lock().unwrap() = UpdateState::Installing(msg);
                progress_wake();
            };
            let next = match install::download_and_apply(
                &paths, &release, &cancel, &promoting, &on_status,
            ) {
                Ok(UpdateOutcome::Updated(tag)) => {
                    if !release.whats_new.is_empty() {
                        let _ = release
                            .whats_new
                            .save(&paths.data_dir.join("whats_new.json"));
                    }
                    UpdateState::InstalledRestartRequired(tag)
                }
                Ok(UpdateOutcome::AlreadyCurrent(_)) => UpdateState::UpToDate,
                Err(err) => UpdateState::Failed(format!("{err:#}")),
            };
            promoting.store(false, Ordering::SeqCst);
            *state.lock().unwrap() = next;
            wake();
        });
    }
}

/// Platform key in `release-manifest.json` for the current OS and CPU architecture.
pub fn platform_manifest_key() -> Option<&'static str> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("windows-x64")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("linux-x64")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("macos-arm64")
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        None
    }
}

/// Expected release archive filename for the current OS and CPU architecture.
pub fn platform_asset_name() -> Option<&'static str> {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("openbf-windows-x64.zip")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Some("openbf-linux-x64.tar.gz")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("openbf-macos-arm64.tar.gz")
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
    )))]
    {
        None
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

fn check_latest_release(skipped_tag: Option<&str>) -> Result<Option<ReleaseInfo>> {
    let custom_url = std::env::var("OPENBF_UPDATE_URL")
        .ok()
        .filter(|s| !s.is_empty());
    let allow_custom = custom_url.is_some();
    let url = custom_url.unwrap_or_else(|| DEFAULT_RELEASE_API_URL.to_owned());
    validate_release_url(&url, allow_custom)?;

    let Some(wanted_asset) = platform_asset_name() else {
        return Ok(None);
    };
    let current = SemVer::parse(CURRENT_VERSION)
        .ok_or_else(|| anyhow!("invalid local version {CURRENT_VERSION}"))?;
    let json = net::http_get_string(&url, allow_custom)?;
    parse_release_json(&json, current, wanted_asset, allow_custom, skipped_tag)
}

/// Parse GitHub Release JSON and return `Some(ReleaseInfo)` when strictly newer
/// than `current` (and not equal to a previously rolled-back `skipped_tag`).
pub fn parse_release_json(
    json: &str,
    current: SemVer,
    wanted_asset: &str,
    allow_custom_host: bool,
    skipped_tag: Option<&str>,
) -> Result<Option<ReleaseInfo>> {
    let rel: GhRelease = serde_json::from_str(json).context("parsing GitHub release JSON")?;
    let Some(version) = SemVer::parse(&rel.tag_name) else {
        bail!("unrecognized release tag '{}'", rel.tag_name);
    };
    if version <= current {
        return Ok(None);
    }
    if skipped_tag.is_some_and(|s| s == rel.tag_name) {
        return Ok(None);
    }
    let Some(asset) = rel.assets.iter().find(|a| a.name == wanted_asset) else {
        return Ok(None);
    };
    let checksums = rel
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.txt")
        .ok_or_else(|| anyhow!("release {} is missing SHA256SUMS.txt", rel.tag_name))?;
    let checksums_sig = rel
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.txt.minisig")
        .ok_or_else(|| anyhow!("release {} is missing SHA256SUMS.txt.minisig", rel.tag_name))?;
    let manifest = rel
        .assets
        .iter()
        .find(|a| a.name == "release-manifest.json")
        .ok_or_else(|| anyhow!("release {} is missing release-manifest.json", rel.tag_name))?;

    validate_release_url(&asset.browser_download_url, allow_custom_host)?;
    validate_release_url(&checksums.browser_download_url, allow_custom_host)?;
    validate_release_url(&checksums_sig.browser_download_url, allow_custom_host)?;
    validate_release_url(&manifest.browser_download_url, allow_custom_host)?;

    let whats_new = WhatsNew::parse(&rel.tag_name, rel.body.as_deref().unwrap_or(""));

    Ok(Some(ReleaseInfo {
        tag: rel.tag_name,
        version,
        html_url: rel.html_url,
        asset_name: asset.name.clone(),
        asset_url: asset.browser_download_url.clone(),
        checksums_url: checksums.browser_download_url.clone(),
        checksums_sig_url: checksums_sig.browser_download_url.clone(),
        manifest_url: manifest.browser_download_url.clone(),
        whats_new,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_ordering() {
        let v010 = SemVer::parse("0.1.0").unwrap();
        let v020 = SemVer::parse("v0.2.0").unwrap();
        let v100 = SemVer::parse("v1.0.0-rc.1").unwrap();
        assert!(v010 < v020);
        assert!(v020 < v100);
        assert_eq!(
            SemVer::parse("v1.2"),
            Some(SemVer {
                major: 1,
                minor: 2,
                patch: 0
            })
        );
        assert_eq!(SemVer::parse("not-a-version"), None);
    }

    #[test]
    fn parses_release_json_skips_rolled_back_and_requires_manifest() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/sprucey149/openbf/releases/tag/v0.2.0",
            "assets": [
                {
                    "name": "openbf-linux-x64.tar.gz",
                    "browser_download_url": "https://github.com/sprucey149/openbf/releases/download/v0.2.0/openbf-linux-x64.tar.gz"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/sprucey149/openbf/releases/download/v0.2.0/SHA256SUMS.txt"
                },
                {
                    "name": "SHA256SUMS.txt.minisig",
                    "browser_download_url": "https://github.com/sprucey149/openbf/releases/download/v0.2.0/SHA256SUMS.txt.minisig"
                },
                {
                    "name": "release-manifest.json",
                    "browser_download_url": "https://github.com/sprucey149/openbf/releases/download/v0.2.0/release-manifest.json"
                }
            ]
        }"#;

        let cur = SemVer {
            major: 0,
            minor: 1,
            patch: 0,
        };
        let newer = parse_release_json(json, cur, "openbf-linux-x64.tar.gz", false, None)
            .unwrap()
            .expect("should detect newer release");
        assert_eq!(newer.tag, "v0.2.0");
        assert!(newer.manifest_url.ends_with("release-manifest.json"));

        // Previously rolled-back tag is NOT offered again.
        assert!(
            parse_release_json(json, cur, "openbf-linux-x64.tar.gz", false, Some("v0.2.0"))
                .unwrap()
                .is_none()
        );

        // Missing platform asset returns Ok(None).
        assert!(
            parse_release_json(json, cur, "openbf-windows-x64.zip", false, None)
                .unwrap()
                .is_none()
        );

        // Missing release-manifest.json must fail (anti-replay B2).
        let json_no_manifest = json.replace("release-manifest.json", "other.json");
        assert!(parse_release_json(
            &json_no_manifest,
            cur,
            "openbf-linux-x64.tar.gz",
            false,
            None
        )
        .is_err());
    }

    #[test]
    fn release_manifest_multi_platform_json_round_trip() {
        let mut platforms = BTreeMap::new();
        platforms.insert(
            "linux-x64".to_owned(),
            vec![ManifestFile {
                rel_path: "OpenBF".to_owned(),
                sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                    .to_owned(),
                size: 1024,
                url: "https://github.com/sprucey149/openbf/releases/download/v0.2.0/OpenBF".into(),
                executable: true,
                ..Default::default()
            }],
        );
        let manifest = ReleaseManifest {
            version: "v0.2.0".to_owned(),
            full_tree: true,
            platforms,
            ..Default::default()
        };
        let raw = serde_json::to_string(&manifest).unwrap();
        let parsed: ReleaseManifest = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed, manifest);
        assert_eq!(parsed.files_for_platform("linux-x64").unwrap().len(), 1);
        assert!(parsed.files_for_platform("windows-x64").is_none());

        // Older manifests listed only a few binaries: they must not be used
        // for delta updates, and entries without url or executable parse.
        let old: ReleaseManifest = serde_json::from_str(
            r#"{"version":"v0.1.0","platforms":{"linux-x64":[{"rel_path":"OpenBF","sha256":"00","size":1}]}}"#,
        )
        .unwrap();
        assert!(!old.full_tree);
        let f = &old.files_for_platform("linux-x64").unwrap()[0];
        assert!(f.url.is_empty() && !f.executable);
    }

    #[test]
    fn whats_new_parses_prefixes_markdown_sections_and_caps_at_four() {
        let body = "\
## Install & Play
1. Download the archive.
- Ignored bullet under install section

## What's New
- Delta updates skip unchanged ffmpeg and Python
- Native Rust Lua script extraction
* Automatic Steam/GOG install detection
- Fourth highlight item
- Fifth highlight item should be capped

## Bug Fixes
- Fixed macOS bundle runtime bin discovery
- Fixed versioned install rollback
New: Inline new prefix overrides section
Fixed: Inline fixed prefix works anywhere
Fixed: Third fix
Fixed: Fourth fix
Fixed: Fifth fix should be capped
";
        let notes = WhatsNew::parse("v0.2.0", body);
        assert_eq!(notes.version, "v0.2.0");
        assert_eq!(notes.added.len(), 4);
        assert_eq!(notes.fixed.len(), 4);
        assert!(!notes.is_empty());
        assert!(notes.headline_summary().is_some());
    }

    #[test]
    fn whats_new_parses_plain_prefixes_and_round_trips_json() {
        let body = "New: Per-file delta manifests\nFixed: Status dots refresh after rebuild\n";
        let notes = WhatsNew::parse("v0.3.0", body);
        assert_eq!(notes.added, ["Per-file delta manifests"]);
        assert_eq!(notes.fixed, ["Status dots refresh after rebuild"]);

        let path =
            std::env::temp_dir().join(format!("openbf_whats_new_{}.json", std::process::id()));
        notes.save(&path).unwrap();
        assert_eq!(WhatsNew::load(&path), Some(notes));
        let _ = std::fs::remove_file(&path);
    }
}
