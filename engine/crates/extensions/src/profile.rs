//! Persistent extension profile (`openbf_data/extensions.ron`), CLI overrides,
//! startup error reporting (`openbf_data/last_startup_error.ron`), and shared
//! data-directory discovery.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// File name of the persistent extension activation profile inside `openbf_data/`.
pub const PROFILE_FILE: &str = "extensions.ron";
/// File name of the launcher's persistent configuration inside `openbf_data/`.
pub const LAUNCHER_CONFIG_FILE: &str = "launcher.ron";
/// File name of the last extension startup failure report inside `openbf_data/`.
pub const STARTUP_ERROR_FILE: &str = "last_startup_error.ron";
/// Subdirectory under `openbf_data/` containing user-copied legacy BF2 mod folders.
pub const MODS_DIR: &str = "mods";
/// Subdirectory under `openbf_data/` holding generated versioned native mod caches.
pub const MOD_CACHE_DIR: &str = "mod_cache";
/// Environment variable overriding `openbf_data/` location for both launcher and game.
pub const DATA_DIR_ENV: &str = "OPENBF_DATA_DIR";
/// Environment variable set by the launcher when spawning `openbf`.
pub const LAUNCHED_BY_LAUNCHER_ENV: &str = "OPENBF_LAUNCHED_BY_LAUNCHER";
/// Set by the launcher when Instant Action lists its maps in per-source folders.
pub const GROUP_MAPS_ENV: &str = "OPENBF_GROUP_MAPS";

mod game_dir;
pub use game_dir::{
    log_migration, migrate_nested_data, nested_game_data_dir, resolve_game_data_dir,
    MigrationReport, CONFLICT_TAG, MIGRATION_LOG,
};

const CURRENT_SCHEMA_VERSION: u32 = 2;

fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

/// Subset of `openbf_data/launcher.ron` that affects direct `openbf` launches.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct LauncherRuntimeConfig {
    #[serde(default)]
    pub graphics_api: LauncherGraphicsApi,
    #[serde(default)]
    pub group_maps_by_source: bool,
}

/// Graphics API override written by `openbf-launcher` into `launcher.ron`.
/// A value this build does not know reads as [`Self::Auto`], so the other
/// options in the file still apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LauncherGraphicsApi {
    #[default]
    Auto,
    Vulkan,
    Dx12,
    Metal,
}

impl LauncherGraphicsApi {
    fn from_name(name: &str) -> Self {
        match name {
            "Vulkan" => Self::Vulkan,
            "Dx12" => Self::Dx12,
            "Metal" => Self::Metal,
            _ => Self::Auto,
        }
    }

    /// The `WGPU_BACKEND` to set, or `None` to let wgpu pick: also for a
    /// backend the host OS cannot use (DirectX 12 off Windows, Metal off
    /// macOS), as when a config is copied between machines.
    pub fn wgpu_backend(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Vulkan => Some("vulkan"),
            Self::Dx12 => cfg!(target_os = "windows").then_some("dx12"),
            Self::Metal => cfg!(target_os = "macos").then_some("metal"),
        }
    }
}

impl<'de> Deserialize<'de> for LauncherGraphicsApi {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{EnumAccess, IgnoredAny, VariantAccess, Visitor};
        struct Lenient;
        impl<'de> Visitor<'de> for Lenient {
            type Value = LauncherGraphicsApi;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a graphics API name")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                // The variant's name ([`Name`]).
                Ok(LauncherGraphicsApi::from_name(v))
            }
            fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
                let (Name(api), rest) = data.variant()?;
                // A variant with a payload is not one of ours: skip it.
                match rest.newtype_variant::<IgnoredAny>() {
                    Ok(_) => Ok(LauncherGraphicsApi::Auto),
                    Err(_) => Ok(api),
                }
            }
        }
        /// A variant's name, whatever it is.
        struct Name(LauncherGraphicsApi);
        impl<'de> Deserialize<'de> for Name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                d.deserialize_identifier(Lenient).map(Name)
            }
        }
        d.deserialize_enum(
            "LauncherGraphicsApi",
            &["Auto", "Vulkan", "Dx12", "Metal"],
            Lenient,
        )
    }
}

impl LauncherRuntimeConfig {
    /// Load runtime options from `<data_dir>/launcher.ron`, returning defaults
    /// when missing or unreadable.
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(LAUNCHER_CONFIG_FILE);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        ron::from_str(&text).unwrap_or_default()
    }
}

/// Persistent user configuration storing enabled extensions and optional order.
///
/// Missing entries default to disabled (`false`) so bundled extensions like
/// `openbf.vr` start disabled for new installations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionProfile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub enabled: BTreeMap<String, bool>,
    /// Reserved load-order list for future order-sensitive mods/extensions.
    #[serde(default)]
    pub order: Vec<String>,
}

impl Default for ExtensionProfile {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            enabled: BTreeMap::new(),
            order: Vec::new(),
        }
    }
}

impl ExtensionProfile {
    /// Load profile from `path`, returning defaults when missing or unreadable.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        ron::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default()
    }

    /// Save profile atomically to `path`.
    pub fn save(&self, path: &Path) -> Result<()> {
        write_ron_atomic(path, self, "extension profile")
    }

    /// Whether `id` is enabled in this profile (disabled by default when absent).
    pub fn is_enabled(&self, id: &str) -> bool {
        self.enabled.get(id).copied().unwrap_or(false)
    }

    /// Update the enabled flag for `id`.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        self.enabled.insert(id.to_string(), enabled);
    }

    /// Reconcile persistent `order` with the currently discovered content mod IDs.
    ///
    /// Preserves the relative order of all previously recorded IDs — including
    /// temporarily disabled or removed folders so re-adding restores priority —
    /// deduplicates entries, and appends newly discovered IDs in alphabetical
    /// order at the end.
    pub fn reconcile_order(&mut self, discovered_ids: &[String]) {
        self.schema_version = CURRENT_SCHEMA_VERSION;
        let mut seen = std::collections::BTreeSet::new();
        self.order.retain(|id| seen.insert(id.clone()));

        let mut new_ids: Vec<String> = discovered_ids
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .cloned()
            .collect();
        new_ids.sort();
        self.order.extend(new_ids);
    }

    /// Return currently discovered IDs ordered by `self.order` (index 0 =
    /// highest override priority), placing any unrecorded IDs alphabetically at
    /// the end.
    pub fn ordered_visible<'a>(&self, discovered_ids: &'a [String]) -> Vec<&'a str> {
        let mut rank: BTreeMap<&str, usize> = BTreeMap::new();
        for (idx, id) in self.order.iter().enumerate() {
            rank.entry(id.as_str()).or_insert(idx);
        }
        let mut out: Vec<&'a str> = discovered_ids.iter().map(String::as_str).collect();
        out.sort_by(|a, b| match (rank.get(a), rank.get(b)) {
            (Some(ra), Some(rb)) => ra.cmp(rb),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.cmp(b),
        });
        out
    }

    /// Move `id` up one position among currently visible mods (giving it higher
    /// override priority), persisting across hidden/removed IDs without dead clicks.
    pub fn move_up(&mut self, id: &str, visible_ids: &[String]) -> bool {
        self.reconcile_order(visible_ids);
        let ordered: Vec<String> = self
            .ordered_visible(visible_ids)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let Some(pos) = ordered.iter().position(|x| x == id) else {
            return false;
        };
        if pos == 0 {
            return false;
        }
        let neighbor = &ordered[pos - 1];
        let Some(i_cur) = self.order.iter().position(|x| x == id) else {
            return false;
        };
        let Some(i_prev) = self.order.iter().position(|x| x == neighbor) else {
            return false;
        };
        self.order.swap(i_cur, i_prev);
        true
    }

    /// Move `id` down one position among currently visible mods.
    pub fn move_down(&mut self, id: &str, visible_ids: &[String]) -> bool {
        self.reconcile_order(visible_ids);
        let ordered: Vec<String> = self
            .ordered_visible(visible_ids)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let Some(pos) = ordered.iter().position(|x| x == id) else {
            return false;
        };
        if pos + 1 >= ordered.len() {
            return false;
        }
        let neighbor = &ordered[pos + 1];
        let Some(i_cur) = self.order.iter().position(|x| x == id) else {
            return false;
        };
        let Some(i_next) = self.order.iter().position(|x| x == neighbor) else {
            return false;
        };
        self.order.swap(i_cur, i_next);
        true
    }

    /// 1-based visual priority rank (`#1` = highest override priority).
    pub fn priority_rank(&self, id: &str, visible_ids: &[String]) -> Option<usize> {
        self.ordered_visible(visible_ids)
            .into_iter()
            .position(|x| x == id)
            .map(|i| i + 1)
    }
}

/// Process-local CLI overrides applied on top of [`ExtensionProfile`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartupOverrides {
    /// Force desktop backend (`--desktop` / `--no-vr`), disabling any
    /// `ExclusiveCapability::DisplayBackend` provider for this launch.
    pub force_desktop: bool,
    /// Extension IDs explicitly requested on the command line (e.g. `--vr` -> `openbf.vr`).
    pub enable: Vec<String>,
    /// Extension IDs explicitly suppressed on the command line.
    pub disable: Vec<String>,
}

/// Persistent record of an extension failure before or during display initialization.
///
/// Written by `game` before exiting on startup failure so `openbf-launcher` can
/// display a diagnostic banner and offer one-click desktop recovery or disabling.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupErrorReport {
    pub extension_id: String,
    pub extension_name: String,
    pub summary: String,
    pub details: String,
    #[serde(default)]
    pub timestamp_secs: u64,
    #[serde(default = "default_true")]
    pub can_retry_desktop: bool,
}

fn default_true() -> bool {
    true
}

impl StartupErrorReport {
    pub fn new(
        extension_id: impl Into<String>,
        extension_name: impl Into<String>,
        summary: impl Into<String>,
        details: impl Into<String>,
        can_retry_desktop: bool,
    ) -> Self {
        let timestamp_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        Self {
            extension_id: extension_id.into(),
            extension_name: extension_name.into(),
            summary: summary.into(),
            details: details.into(),
            timestamp_secs,
            can_retry_desktop,
        }
    }

    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        ron::from_str(&text).ok()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write_ron_atomic(path, self, "startup error report")
    }

    pub fn clear(path: &Path) {
        let _ = std::fs::remove_file(path);
    }
}

/// Resolve the portable `openbf_data/` directory consistently across `openbf` and `openbf-launcher`.
///
/// Priority:
/// 1. Explicit `env_override` (`OPENBF_DATA_DIR`).
/// 2. When running out of a Cargo `target/` directory inside a repository checkout
///    (containing `engine/Cargo.toml`), `<checkout_root>/dist/openbf_data`.
/// 3. `<exe_dir>/openbf_data`.
pub fn resolve_data_dir(
    exe_path: &Path,
    cwd: Option<&Path>,
    env_override: Option<&OsStr>,
) -> PathBuf {
    resolve_data_dir_for_os(exe_path, cwd, env_override, cfg!(target_os = "macos"))
}

fn resolve_data_dir_for_os(
    exe_path: &Path,
    cwd: Option<&Path>,
    env_override: Option<&OsStr>,
    is_macos: bool,
) -> PathBuf {
    if let Some(override_dir) = env_override.filter(|s| !s.is_empty()) {
        return PathBuf::from(override_dir);
    }
    let exe_dir = exe_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let checkout_root = find_checkout_root(&exe_dir).or_else(|| cwd.and_then(find_checkout_root));
    if let Some(root) = checkout_root.filter(|_| in_cargo_target(&exe_dir)) {
        return root.join("dist").join("openbf_data");
    }
    // Versioned release layout (exact known shapes only: `versions/<v>`,
    // `versions/<v>/bin`, or on macOS `versions/<v>/OpenBF.app/Contents/{MacOS,Resources/bin}`).
    if let Some(root) = versioned_install_root(&exe_dir, is_macos) {
        return root.join("openbf_data");
    }
    // macOS `.app` bundle: keep `openbf_data/` outside the bundle (beside `.app`)
    // so dragging a new `.app` never deletes saves/mods/cache and signing stays valid.
    if is_macos {
        if let Some(app_parent) = macos_app_bundle_parent(&exe_dir) {
            return app_parent.join("openbf_data");
        }
    }
    // Built game inside `<root>/openbf_data/game/openbf(.exe)`: resolve `<root>/openbf_data`.
    if exe_dir.file_name().is_some_and(|n| n == "game") {
        if let Some(data_parent) = exe_dir.parent() {
            if data_parent.file_name().is_some_and(|n| n == "openbf_data") {
                return data_parent.to_path_buf();
            }
        }
    }
    // Hidden runtime directory layout (`<root>/bin/openbf-engine`): resolve `<root>/openbf_data`
    // only when `<exe_dir>/openbf_data` is absent and `<root>` looks like an OpenBF root
    // (carries the launcher or `openbf_data/`), so unrelated `bin/` dirs like `~/.cargo/bin`
    // are never hijacked.
    if exe_dir.file_name().is_some_and(|n| n == "bin") && !exe_dir.join("openbf_data").is_dir() {
        if let Some(root) = exe_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            let exe_sfx = std::env::consts::EXE_SUFFIX;
            let has_launcher = root.join(format!("OpenBF{exe_sfx}")).is_file()
                || root.join(format!("openbf-launcher{exe_sfx}")).is_file()
                || root.join("openbf_data").is_dir();
            if has_launcher {
                return root.join("openbf_data");
            }
        }
    }
    exe_dir.join("openbf_data")
}

/// A release version folder name such as `v0.2.0`.
fn is_version_dir_name(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix('v'))
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Match ONLY the known versioned release directory layouts (N4):
/// - `<root>/versions/<ver>`
/// - `<root>/versions/<ver>/bin`
/// - `<root>/versions/<ver>/<Name>.app/Contents/MacOS` (macOS)
/// - `<root>/versions/<ver>/<Name>.app/Contents/Resources/bin` (macOS)
fn versioned_install_root(dir: &Path, is_macos: bool) -> Option<PathBuf> {
    let ver_dir = if dir.file_name().is_some_and(|n| n == "bin") {
        let p = dir.parent()?;
        if is_macos && p.file_name().is_some_and(|n| n == "Resources") {
            let contents = p
                .parent()
                .filter(|c| c.file_name().is_some_and(|n| n == "Contents"))?;
            let app = contents
                .parent()
                .filter(|a| a.extension().is_some_and(|e| e == "app"))?;
            app.parent()?
        } else {
            p
        }
    } else if is_macos && dir.file_name().is_some_and(|n| n == "MacOS") {
        let contents = dir
            .parent()
            .filter(|c| c.file_name().is_some_and(|n| n == "Contents"))?;
        let app = contents
            .parent()
            .filter(|a| a.extension().is_some_and(|e| e == "app"))?;
        app.parent()?
    } else {
        dir
    };
    if !is_version_dir_name(ver_dir) {
        return None;
    }
    let versions_dir = ver_dir.parent()?;
    if versions_dir.file_name().is_some_and(|n| n == "versions") {
        return versions_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);
    }
    None
}

/// If `dir` lies inside `<parent>/<Name>.app/Contents/...`, return `<parent>`.
/// Requires a `Contents` directory inside `<Name>.app` so unrelated folders
/// ending in `.app` on other platforms are not matched.
fn macos_app_bundle_parent(dir: &Path) -> Option<PathBuf> {
    for anc in dir.ancestors() {
        if anc.file_name().is_some_and(|n| n == "Contents") {
            if let Some(app) = anc.parent() {
                if app.extension().is_some_and(|e| e == "app") {
                    return app
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(Path::to_path_buf);
                }
            }
        }
    }
    None
}

/// Discover `openbf_data/` for the running process using `current_exe`, `current_dir`, and `OPENBF_DATA_DIR`.
pub fn discover_data_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("openbf"));
    let cwd = std::env::current_dir().ok();
    let env = std::env::var_os(DATA_DIR_ENV);
    resolve_data_dir(&exe, cwd.as_deref(), env.as_deref())
}

pub fn profile_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PROFILE_FILE)
}

pub fn startup_error_path(data_dir: &Path) -> PathBuf {
    data_dir.join(STARTUP_ERROR_FILE)
}

pub fn mods_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(MODS_DIR)
}

pub fn mod_cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(MOD_CACHE_DIR)
}

fn in_cargo_target(dir: &Path) -> bool {
    dir.ancestors()
        .any(|a| a.file_name().is_some_and(|n| n == "target"))
}

fn find_checkout_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| dir.join("engine").join("Cargo.toml").is_file())
        .map(Path::to_path_buf)
}

pub fn write_ron_atomic<T: Serialize>(path: &Path, value: &T, label: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let pretty = ron::ser::PrettyConfig::new()
        .depth_limit(4)
        .new_line("\n".to_string());
    let text = ron::ser::to_string_pretty(value, pretty)
        .with_context(|| format!("serializing {label}"))?;
    let tmp = path.with_extension(format!("ron.tmp.{}", std::process::id()));
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    if let Err(err) = replace_file(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err).with_context(|| format!("replacing {}", path.display()));
    }
    Ok(())
}

fn replace_file(src: &Path, dst: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    if dst.exists() {
        let backup = dst.with_extension(format!("ron.bak.{}", std::process::id()));
        let _ = std::fs::remove_file(&backup);
        std::fs::rename(dst, &backup)?;
        if let Err(err) = std::fs::rename(src, dst) {
            let _ = std::fs::rename(&backup, dst);
            return Err(err.into());
        }
        let _ = std::fs::remove_file(&backup);
        return Ok(());
    }
    std::fs::rename(src, dst)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openbf_ext_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_profile_disables_all_extensions_including_vr() {
        let profile = ExtensionProfile::default();
        assert!(!profile.is_enabled(crate::OPENBF_VR_ID));
        assert!(!profile.is_enabled("some.other.ext"));
    }

    #[test]
    fn profile_round_trips_atomically_and_recovers_from_corrupt_files() {
        let dir = scratch("profile_rt");
        let path = profile_path(&dir);

        assert_eq!(ExtensionProfile::load(&path), ExtensionProfile::default());

        let mut profile = ExtensionProfile::default();
        profile.set_enabled(crate::OPENBF_VR_ID, true);
        profile.save(&path).expect("save profile");
        let loaded = ExtensionProfile::load(&path);
        assert_eq!(loaded, profile);
        assert!(loaded.is_enabled(crate::OPENBF_VR_ID));

        profile.set_enabled(crate::OPENBF_VR_ID, false);
        profile.save(&path).expect("overwrite profile");
        assert!(!ExtensionProfile::load(&path).is_enabled(crate::OPENBF_VR_ID));

        std::fs::write(&path, "not valid ron {{{").unwrap();
        assert_eq!(ExtensionProfile::load(&path), ExtensionProfile::default());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_error_report_round_trips_and_clears() {
        let dir = scratch("error_rt");
        let path = startup_error_path(&dir);
        assert_eq!(StartupErrorReport::load(&path), None);

        let report = StartupErrorReport::new(
            crate::OPENBF_VR_ID,
            "OpenBF VR",
            "No active OpenXR runtime found",
            "Install or start SteamVR, Oculus, or Windows Mixed Reality.",
            true,
        );
        report.save(&path).expect("save report");
        assert_eq!(StartupErrorReport::load(&path), Some(report));

        StartupErrorReport::clear(&path);
        assert_eq!(StartupErrorReport::load(&path), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn data_dir_resolution_matches_release_checkout_and_env_override() {
        let dir = scratch("data_dir");
        std::fs::create_dir_all(dir.join("engine")).unwrap();
        std::fs::write(dir.join("engine").join("Cargo.toml"), "# stub\n").unwrap();

        let target_exe = dir
            .join("engine")
            .join("target")
            .join("debug")
            .join("game.exe");
        assert_eq!(
            resolve_data_dir(&target_exe, Some(&dir), None),
            dir.join("dist").join("openbf_data")
        );

        let release_exe = dir.join("bundle").join("openbf.exe");
        assert_eq!(
            resolve_data_dir(&release_exe, None, None),
            dir.join("bundle").join("openbf_data")
        );

        let custom = dir.join("custom_data");
        assert_eq!(
            resolve_data_dir(&release_exe, None, Some(custom.as_os_str())),
            custom
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_v1_profile_and_preserves_order_across_disable_remove_and_new_mods() {
        let dir = scratch("order_reconcile");
        let path = profile_path(&dir);
        let v1 = "(schema_version: 1, enabled: {\"openbf.vr\": true, \"content.a\": true}, order: [\"content.b\", \"content.a\"])";
        std::fs::write(&path, v1).unwrap();

        let mut profile = ExtensionProfile::load(&path);
        assert!(profile.is_enabled(crate::OPENBF_VR_ID));
        assert!(profile.is_enabled("content.a"));

        // Removing content.b temporarily while keeping visible [content.a, content.c]
        let visible_without_b = vec!["content.a".to_string(), "content.c".to_string()];
        profile.reconcile_order(&visible_without_b);
        assert_eq!(
            profile.ordered_visible(&visible_without_b),
            ["content.a", "content.c"]
        );
        assert_eq!(profile.order, ["content.b", "content.a", "content.c"]);

        // Re-adding content.b restores its saved higher priority above content.a!
        let visible_restored = vec![
            "content.c".to_string(),
            "content.b".to_string(),
            "content.a".to_string(),
        ];
        assert_eq!(
            profile.ordered_visible(&visible_restored),
            ["content.b", "content.a", "content.c"]
        );

        // Removing content.a temporarily while moving content.c above content.b still works without dead clicks.
        let visible_bc = vec!["content.b".to_string(), "content.c".to_string()];
        assert!(profile.move_up("content.c", &visible_bc));
        assert_eq!(
            profile.ordered_visible(&visible_bc),
            ["content.c", "content.b"]
        );
        assert_eq!(profile.priority_rank("content.c", &visible_bc), Some(1));
        assert_eq!(profile.priority_rank("content.b", &visible_bc), Some(2));
        assert!(!profile.move_up("content.c", &visible_bc));
        assert!(!profile.move_down("content.b", &visible_bc));

        // Disabling a mod keeps its exact order slot.
        profile.set_enabled("content.c", false);
        assert_eq!(profile.priority_rank("content.c", &visible_bc), Some(1));

        profile.save(&path).unwrap();
        let reloaded = ExtensionProfile::load(&path);
        assert_eq!(reloaded.schema_version, 2);
        assert_eq!(
            reloaded.ordered_visible(&visible_bc),
            ["content.c", "content.b"]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_runtime_config_reads_launcher_ron_fields_and_ignores_others() {
        let dir = std::env::temp_dir().join(format!("openbf-launcher-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LAUNCHER_CONFIG_FILE);
        assert_eq!(
            LauncherRuntimeConfig::load(&dir),
            LauncherRuntimeConfig::default()
        );
        std::fs::write(
            &path,
            "(bf1: (platform: Pc, paths: {}), graphics_api: Vulkan, group_maps_by_source: true)",
        )
        .unwrap();
        let cfg = LauncherRuntimeConfig::load(&dir);
        assert_eq!(cfg.graphics_api, LauncherGraphicsApi::Vulkan);
        assert_eq!(cfg.graphics_api.wgpu_backend(), Some("vulkan"));
        assert!(cfg.group_maps_by_source);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_runtime_config_keeps_options_past_an_unknown_graphics_api() {
        for api in ["OpenGl", "Future(3)", "Vulkan"] {
            let text = format!("(graphics_api: {api}, group_maps_by_source: true)");
            let cfg: LauncherRuntimeConfig = ron::from_str(&text).unwrap();
            assert!(cfg.group_maps_by_source, "{api}");
            let want = if api == "Vulkan" {
                LauncherGraphicsApi::Vulkan
            } else {
                LauncherGraphicsApi::Auto
            };
            assert_eq!(cfg.graphics_api, want, "{api}");
        }
        for (api, want) in [
            (
                LauncherGraphicsApi::Dx12,
                "dx12",
                cfg!(target_os = "windows"),
            ),
            (
                LauncherGraphicsApi::Metal,
                "metal",
                cfg!(target_os = "macos"),
            ),
        ]
        .map(|(a, b, on)| (a, on.then_some(b)))
        {
            assert_eq!(api.wgpu_backend(), want);
        }
    }

    #[test]
    fn hidden_bin_and_macos_app_resolve_external_openbf_data() {
        let dir = scratch("bin_layout");
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join(format!("openbf-engine{}", std::env::consts::EXE_SUFFIX));

        // Without a launcher or openbf_data in parent, `bin/` is NOT hijacked (R7).
        assert_eq!(resolve_data_dir(&exe, None, None), bin.join("openbf_data"));

        // With `OpenBF` launcher in parent, `bin/openbf-engine` resolves `<parent>/openbf_data`.
        std::fs::write(
            dir.join(format!("OpenBF{}", std::env::consts::EXE_SUFFIX)),
            b"stub",
        )
        .unwrap();
        assert_eq!(resolve_data_dir(&exe, None, None), dir.join("openbf_data"));

        // Built game in `openbf_data/game/openbf` resolves `openbf_data/`.
        let built = dir
            .join("openbf_data")
            .join("game")
            .join(format!("openbf{}", std::env::consts::EXE_SUFFIX));
        assert_eq!(
            resolve_data_dir(&built, None, None),
            dir.join("openbf_data")
        );

        // macOS `.app` bundle resolves `openbf_data/` outside the bundle (B7).
        let mac_exe = PathBuf::from("/Applications/OpenBF/OpenBF.app/Contents/MacOS/OpenBF");
        assert_eq!(
            resolve_data_dir_for_os(&mac_exe, None, None, true),
            PathBuf::from("/Applications/OpenBF/openbf_data")
        );
        // On non-macOS hosts, `.app` is NOT treated as a macOS bundle.
        assert_eq!(
            resolve_data_dir_for_os(&mac_exe, None, None, false),
            PathBuf::from("/Applications/OpenBF/OpenBF.app/Contents/MacOS/openbf_data")
        );

        // Versioned macOS `.app` bundle inside `versions/<v>/OpenBF.app/` must resolve
        // `<root>/openbf_data`, never `versions/<v>/openbf_data` (S3).
        let mac_ver_exe =
            PathBuf::from("/Applications/OpenBF/versions/v0.2.0/OpenBF.app/Contents/MacOS/OpenBF");
        assert_eq!(
            resolve_data_dir_for_os(&mac_ver_exe, None, None, true),
            PathBuf::from("/Applications/OpenBF/openbf_data")
        );

        // N4: an unrelated folder named `versions` at arbitrary depth MUST NOT be hijacked.
        let stray_versions = PathBuf::from("/opt/versions/OpenBF/x/openbf-launcher");
        assert_eq!(
            resolve_data_dir(&stray_versions, None, None),
            PathBuf::from("/opt/versions/OpenBF/x/openbf_data")
        );
        assert_eq!(
            resolve_data_dir(
                Path::new("/opt/versions/OpenBF/openbf-launcher"),
                None,
                None
            ),
            PathBuf::from("/opt/versions/OpenBF/openbf_data")
        );
        assert_eq!(
            resolve_data_dir(
                Path::new("/opt/versions/v1.2.0/openbf-launcher"),
                None,
                None
            ),
            PathBuf::from("/opt/openbf_data")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
