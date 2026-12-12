//! Path discovery for both release folders and repository checkouts.
//!
//! In a release bundle, `openbf-launcher`, `openbf`, and `openbf_data/` live
//! side by side in the same folder. In a development checkout
//! (`engine/target/{debug,release}/openbf-launcher`), the packed game lives in
//! `dist/openbf(.exe)` at the repository root and `openbf_data/` sits beside it.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

include!(concat!(env!("OUT_DIR"), "/embedded_ffmpeg.rs"));

/// The archive entry only a build with Battlefront I carries.
const BF1_MARKER: &str = "assets_baked/common_bf1/common.ron";

/// Readiness of the built game binary/archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuiltStatus {
    pub ready: bool,
    pub has_bf1: bool,
}

/// Executable filename suffix for the target OS.
pub const EXE_SUFFIX: &str = std::env::consts::EXE_SUFFIX;

/// Discovered layout around the running launcher binary.
#[derive(Clone, Debug)]
pub struct LauncherPaths {
    /// Directory containing `openbf-launcher`.
    pub exe_dir: PathBuf,
    /// Repository checkout root (the folder holding `scripts/pack.py`), when
    /// the launcher runs from one.
    pub checkout_root: Option<PathBuf>,
    /// Target path of the playable game executable (`openbf(.exe)`).
    pub game_out: PathBuf,
    /// Portable data folder (`openbf_data/`) beside the game executable.
    pub data_dir: PathBuf,
    /// Path to `openbf_data/launcher.ron`.
    pub config_path: PathBuf,
    /// Path to `openbf_data/logs/`.
    pub logs_dir: PathBuf,
}

impl LauncherPaths {
    /// Discover paths from the current executable, working directory, and `OPENBF_DATA_DIR`.
    pub fn discover() -> Self {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("openbf-launcher"));
        let cwd = std::env::current_dir().ok();
        let env = std::env::var_os(extensions::profile::DATA_DIR_ENV);
        Self::from_exe_with_env(&exe, cwd.as_deref(), env.as_deref())
    }

    /// Pure constructor for deterministic testing (without `OPENBF_DATA_DIR`).
    pub fn from_exe(exe_path: &Path, cwd: Option<&Path>) -> Self {
        Self::from_exe_with_env(exe_path, cwd, None)
    }

    /// Pure constructor honoring an explicit `OPENBF_DATA_DIR` override while
    /// keeping executable and packaged asset discovery tied to `exe_path`.
    pub fn from_exe_with_env(
        exe_path: &Path,
        cwd: Option<&Path>,
        data_dir_env: Option<&std::ffi::OsStr>,
    ) -> Self {
        let exe_dir = exe_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let checkout_root =
            find_checkout_root(&exe_dir).or_else(|| cwd.and_then(find_checkout_root));

        let data_dir = extensions::profile::resolve_data_dir(exe_path, cwd, data_dir_env);

        // A checkout build packs into the repository's `dist/`.
        // A bundled release with a hidden `bin/` runtime directory keeps the pristine
        // `openbf-engine` inside `bin/` and writes the built game + `openbf.pak` to
        // `openbf_data/game/openbf(.exe)` (keeping the bundle/bin pristine and macOS
        // `.app` completely read-only).
        // A flat release folder keeps `openbf` right beside the launcher.
        let openbf_name = format!("openbf{EXE_SUFFIX}");
        let bin_dir = discover_runtime_bin_dir(&exe_dir);
        let game_out = match &checkout_root {
            Some(root) if in_cargo_target(&exe_dir) => root.join("dist").join(&openbf_name),
            _ => match &bin_dir {
                Some(_) => data_dir.join("game").join(&openbf_name),
                None => exe_dir.join(&openbf_name),
            },
        };

        Self {
            config_path: data_dir.join("launcher.ron"),
            logs_dir: data_dir.join("logs"),
            data_dir,
            exe_dir,
            checkout_root,
            game_out,
        }
    }

    /// Hidden runtime directory (`versions/<cur>/bin`, `<exe_dir>/bin`, or
    /// macOS `Contents/Resources/bin`) when running from a packaged release bundle.
    pub fn runtime_bin_dir(&self) -> Option<PathBuf> {
        discover_runtime_bin_dir(&self.exe_dir)
    }

    /// Top-level install directory owning `versions/`, `current.json`, and
    /// `openbf_data/`.
    pub fn install_root(&self) -> PathBuf {
        install_root_from_exe_dir(&self.exe_dir)
    }

    /// True when running from a packaged release layout (never a dev checkout
    /// or `target/` directory), where self-updates are allowed.
    pub fn is_bundled_release(&self) -> bool {
        self.runtime_bin_dir().is_some()
            && self.checkout_root.is_none()
            && !in_cargo_target(&self.exe_dir)
    }

    /// True when running from a macOS `.app` bundle that is App-Translocated
    /// or whose parent folder is read-only (cannot write `openbf_data/`).
    pub fn macos_translocated_or_unwritable(&self) -> bool {
        is_macos_bundle_unwritable(&self.exe_dir, &self.data_dir)
    }

    /// Locate the compiled `bake` executable (`bin/openbf-bake`, `bin/bake`,
    /// beside the launcher, `openbf_data/tools/bake`, or in a checkout's
    /// `engine/target/{release,debug}`), preferring one that writes this
    /// build's mod converter version (`extensions::mods::pick_bake_bin`).
    pub fn bake_bin(&self) -> Option<PathBuf> {
        let name = format!("bake{EXE_SUFFIX}");
        let prefixed = format!("openbf-bake{EXE_SUFFIX}");
        let bin_candidates = self
            .runtime_bin_dir()
            .into_iter()
            .flat_map(|bin| [bin.join(&prefixed), bin.join(&name)]);
        extensions::mods::pick_bake_bin(
            bin_candidates
                .chain([
                    self.exe_dir.join(&prefixed),
                    self.exe_dir.join(&name),
                    self.data_dir.join("tools").join(&name),
                ])
                .chain(self.checkout_targets(&name)),
        )
    }

    /// If this launcher was built with `OPENBF_EMBED_FFMPEG`, materialize the
    /// embedded `ffmpeg` binary into `openbf_data/tools/ffmpeg(.exe)` when absent
    /// (or different size) so the user never has to install `ffmpeg`.
    pub fn ensure_embedded_ffmpeg(&self) -> Result<Option<PathBuf>> {
        let Some(bytes) = EMBEDDED_FFMPEG else {
            return Ok(None);
        };
        let tools_dir = self.data_dir.join("tools");
        let target = tools_dir.join(format!("ffmpeg{EXE_SUFFIX}"));
        let up_to_date = std::fs::metadata(&target)
            .ok()
            .is_some_and(|m| m.is_file() && m.len() == bytes.len() as u64);
        if !up_to_date {
            std::fs::create_dir_all(&tools_dir)
                .with_context(|| format!("creating {}", tools_dir.display()))?;
            let tmp = tools_dir.join(format!("ffmpeg.tmp.{}{EXE_SUFFIX}", std::process::id()));
            std::fs::write(&tmp, bytes)
                .with_context(|| format!("extracting embedded ffmpeg to {}", tmp.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
            }
            if target.exists() {
                let _ = std::fs::remove_file(&target);
            }
            std::fs::rename(&tmp, &target)
                .with_context(|| format!("installing embedded ffmpeg at {}", target.display()))?;
        }
        Ok(Some(target))
    }

    /// Locate a bundled or explicitly configured `ffmpeg` executable:
    /// `OPENBF_FFMPEG`, `bin/ffmpeg(.exe)`, `openbf_data/tools/ffmpeg(.exe)`,
    /// beside the launcher, `<exe_dir>/tools/ffmpeg(.exe)`, or
    /// `<exe_dir>/openbf_data/tools/ffmpeg(.exe)`.
    /// Returns `None` when none of those exist (callers may then fall back to `PATH`).
    pub fn ffmpeg_bin(&self) -> Option<PathBuf> {
        if let Some(ov) = std::env::var_os("OPENBF_FFMPEG").filter(|s| !s.is_empty()) {
            return Some(PathBuf::from(ov));
        }
        let name = format!("ffmpeg{EXE_SUFFIX}");
        self.runtime_bin_dir()
            .into_iter()
            .map(|bin| bin.join(&name))
            .chain([
                self.data_dir.join("tools").join(&name),
                self.exe_dir.join(&name),
                self.exe_dir.join("tools").join(&name),
                self.exe_dir.join("openbf_data").join("tools").join(&name),
            ])
            .find(|p| p.is_file())
    }

    /// Locate a bundled relocatable Python 3.10+ interpreter (or `OPENBF_PYTHON` override).
    /// Returns `None` when none is bundled (callers may then fall back to `PATH`).
    pub fn python_bin(&self) -> Option<PathBuf> {
        if let Some(ov) = std::env::var_os("OPENBF_PYTHON").filter(|s| !s.is_empty()) {
            return Some(PathBuf::from(ov));
        }
        let mut candidates = Vec::new();
        for root in self
            .runtime_bin_dir()
            .into_iter()
            .chain([self.data_dir.join("tools")])
        {
            let py_dir = root.join("python");
            #[cfg(target_os = "windows")]
            {
                candidates.push(py_dir.join("python.exe"));
                candidates.push(py_dir.join("bin").join("python.exe"));
            }
            #[cfg(not(target_os = "windows"))]
            {
                candidates.push(py_dir.join("bin").join("python3"));
                candidates.push(py_dir.join("bin").join("python"));
                candidates.push(py_dir.join("python3"));
            }
        }
        candidates.into_iter().find(|p| p.is_file())
    }

    /// The stock bake a mod scan resolves replacements against and a
    /// conversion builds on: the built game, whose archive is the one the
    /// game reads at play time, else a checkout's `engine/assets_baked`.
    pub fn stock_assets(&self) -> Option<PathBuf> {
        if self.game_out.is_file() && pak::find_archive(&self.game_out).is_some() {
            return Some(self.game_out.clone());
        }
        self.checkout_root
            .as_ref()
            .map(|root| root.join("engine").join("assets_baked"))
            .filter(|p| p.is_dir())
    }

    /// Locate the base game executable used by `--write-pack`: `bin/openbf-engine`,
    /// `bin/game`, `game` beside the launcher, a release folder's existing `openbf`,
    /// or a checkout's `engine/target/{release,debug}/game`.
    pub fn base_game_bin(&self) -> Option<PathBuf> {
        let name = format!("game{EXE_SUFFIX}");
        let engine_name = format!("openbf-engine{EXE_SUFFIX}");
        let release_openbf = (!in_cargo_target(&self.exe_dir)).then(|| self.game_out.clone());
        self.runtime_bin_dir()
            .into_iter()
            .flat_map(|bin| [bin.join(&engine_name), bin.join(&name)])
            .chain(std::iter::once(self.exe_dir.join(&name)))
            .chain(release_openbf)
            .chain(self.checkout_targets(&name))
            .find(|p| p.is_file())
    }

    /// `engine/target/release/<name>` then `engine/target/debug/<name>` in the checkout.
    fn checkout_targets(&self, name: &str) -> impl Iterator<Item = PathBuf> + '_ {
        let name = name.to_owned();
        self.checkout_root.iter().flat_map(move |root| {
            let target = root.join("engine").join("target");
            ["release", "debug"].map(|profile| target.join(profile).join(&name))
        })
    }

    /// True when the native setup tools (`bake` + base game binary) are present.
    pub fn can_build(&self) -> bool {
        self.bake_bin().is_some() && self.base_game_bin().is_some()
    }

    /// True when the game binary exists and carries baked assets (either
    /// appended to `openbf` or in `openbf.pak` beside it).
    pub fn is_game_ready(&self) -> bool {
        self.built_status().ready
    }

    /// Open the built game's archive ([`pak::find_archive`]: inside `openbf`,
    /// else `openbf.pak` beside it) and report whether it carries BF1.
    pub fn built_status(&self) -> BuiltStatus {
        if !self.game_out.is_file() {
            return BuiltStatus::default();
        }
        match pak::find_archive(&self.game_out) {
            Some(archive) => BuiltStatus {
                ready: true,
                has_bf1: archive.names().any(|n| n == BF1_MARKER),
            },
            None => BuiltStatus::default(),
        }
    }

    /// Location of `extensions.ron` inside `openbf_data`.
    pub fn extensions_profile_path(&self) -> PathBuf {
        extensions::profile::profile_path(&self.data_dir)
    }

    /// Location of `openbf_data/mods/` (filesystem source of truth for legacy mods).
    pub fn mods_dir(&self) -> PathBuf {
        extensions::profile::mods_dir(&self.data_dir)
    }

    /// Portable mod-cache summary and cleanup handle (`openbf_data/mod_cache/`).
    pub fn mod_cache(&self) -> crate::cache::ModCache {
        crate::cache::ModCache::new(&self.data_dir)
    }

    /// Location of `openbf_data/mod_cache/` (versioned converted asset cache).
    pub fn mod_cache_dir(&self) -> PathBuf {
        extensions::profile::mod_cache_dir(&self.data_dir)
    }

    /// Location of `last_startup_error.ron` inside `openbf_data`.
    pub fn startup_error_path(&self) -> PathBuf {
        extensions::profile::startup_error_path(&self.data_dir)
    }

    /// Discover bundled engine extensions by querying the built/base game binary
    /// (`--list-extensions`), falling back to the compile-time catalog.
    pub fn probe_bundled_extensions(&self) -> Vec<extensions::ExtensionManifest> {
        let mut candidates = Vec::new();
        if self.game_out.is_file() {
            candidates.push(self.game_out.clone());
        }
        if let Some(base) = self.base_game_bin() {
            if !candidates.contains(&base) {
                candidates.push(base);
            }
        }
        for bin in candidates {
            if let Some(list) = query_extensions_from_bin(&bin) {
                if !list.is_empty() {
                    return list;
                }
            }
        }
        extensions::bundled_extensions_catalog(cfg!(any(windows, target_os = "linux")))
    }
}

fn query_extensions_from_bin(bin: &Path) -> Option<Vec<extensions::ExtensionManifest>> {
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("--list-extensions");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    ron::from_str(&text).ok()
}

/// A release version folder name such as `v0.2.0`.
fn is_version_dir_name(dir: &Path) -> bool {
    dir.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix('v'))
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Match ONLY the exact known versioned or `.app` layouts (N4):
/// - `<root>/versions/<v>` -> `<root>`
/// - `<root>/versions/<v>/bin` -> `<root>`
/// - `<root>/versions/<v>/<Name>.app/Contents/MacOS` -> `<root>`
/// - `<parent>/<Name>.app/Contents/MacOS` -> `<parent>`
fn install_root_from_exe_dir(exe_dir: &Path) -> PathBuf {
    // Check macOS `.app` bundle (`.../Contents/MacOS`) first, handling both
    // `<root>/versions/<v>/OpenBF.app/Contents/MacOS` and `<parent>/OpenBF.app/Contents/MacOS`.
    if exe_dir.file_name().is_some_and(|n| n == "MacOS") {
        if let Some(contents) = exe_dir.parent().filter(|c| c.file_name().is_some_and(|n| n == "Contents")) {
            if let Some(app_root) = contents.parent().filter(|a| a.extension().is_some_and(|e| e == "app")) {
                if let Some(app_parent) = app_root.parent().filter(|p| !p.as_os_str().is_empty()) {
                    if let Some(versions_dir) = app_parent
                        .parent()
                        .filter(|v| v.file_name().is_some_and(|n| n == "versions"))
                        .filter(|_| is_version_dir_name(app_parent))
                    {
                        if let Some(root) = versions_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
                            return root.to_path_buf();
                        }
                    }
                    return app_parent.to_path_buf();
                }
                return app_root.to_path_buf();
            }
        }
    }
    // `<root>/versions/<v>` or `<root>/versions/<v>/bin` -> `<root>`.
    let ver_dir = if exe_dir.file_name().is_some_and(|n| n == "bin") {
        exe_dir.parent()
    } else {
        Some(exe_dir)
    };
    if let Some(vd) = ver_dir.filter(|vd| is_version_dir_name(vd)) {
        if let Some(versions_dir) = vd.parent().filter(|v| v.file_name().is_some_and(|n| n == "versions")) {
            if let Some(root) = versions_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
                return root.to_path_buf();
            }
        }
    }
    exe_dir.to_path_buf()
}

fn discover_runtime_bin_dir(exe_dir: &Path) -> Option<PathBuf> {
    let engine_name = format!("openbf-engine{EXE_SUFFIX}");
    // Prefer the active versioned directory referenced by `<install_root>/current.json`.
    let install_root = install_root_from_exe_dir(exe_dir);
    if let Some(active_ver) = crate::updater::read_active_version(&install_root) {
        let ver_dir = install_root.join("versions").join(&active_ver);
        for candidate in [
            ver_dir.join("bin"),
            ver_dir
                .join("OpenBF.app")
                .join("Contents")
                .join("Resources")
                .join("bin"),
        ] {
            if candidate.join(&engine_name).is_file() {
                return Some(candidate);
            }
        }
    }
    let direct = exe_dir.join("bin");
    if direct.join(&engine_name).is_file() {
        return Some(direct);
    }
    // macOS `.app` bundle: `OpenBF.app/Contents/MacOS/OpenBF` -> `Contents/Resources/bin`.
    if exe_dir.file_name().is_some_and(|n| n == "MacOS") {
        if let Some(contents) = exe_dir.parent() {
            let res_bin = contents.join("Resources").join("bin");
            if res_bin.join(&engine_name).is_file() {
                return Some(res_bin);
            }
        }
    }
    None
}

fn is_macos_bundle_unwritable(exe_dir: &Path, data_dir: &Path) -> bool {
    let in_app_bundle = exe_dir.file_name().is_some_and(|n| n == "MacOS")
        && exe_dir
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "Contents");
    if !in_app_bundle {
        return false;
    }
    if exe_dir
        .to_string_lossy()
        .contains("/AppTranslocation/")
    {
        return true;
    }
    // Probe whether `data_dir` (or its parent) is writable.
    let probe_dir = if data_dir.is_dir() {
        data_dir
    } else if let Some(parent) = data_dir.parent() {
        parent
    } else {
        return true;
    };
    let probe = probe_dir.join(format!(".openbf_write_probe_{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            false
        }
        Err(_) => true,
    }
}

fn in_cargo_target(dir: &Path) -> bool {
    dir.ancestors()
        .any(|a| a.file_name().is_some_and(|n| n == "target"))
}

fn find_checkout_root(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|dir| dir.join("scripts").join("pack.py").is_file())
        .map(Path::to_path_buf)
}

/// Open a folder in the OS file manager, creating it first if needed.
pub fn open_folder(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
    #[cfg(target_os = "windows")]
    let opener = "explorer";
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let opener = "xdg-open";
    std::process::Command::new(opener)
        .arg(path)
        .spawn()
        .with_context(|| format!("opening {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openbf_launcher_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("scripts").join("pack.py"), "# stub\n").unwrap();
        dir
    }

    #[test]
    fn hidden_bin_release_layout_tucks_engine_and_tools_inside_bin() {
        let dir = std::env::temp_dir().join(format!("openbf_launcher_bin_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = dir.join(format!("OpenBF{EXE_SUFFIX}"));
        let engine = bin.join(format!("openbf-engine{EXE_SUFFIX}"));
        let ffmpeg = bin.join(format!("ffmpeg{EXE_SUFFIX}"));
        std::fs::write(&engine, b"stub").unwrap();
        std::fs::write(&ffmpeg, b"stub").unwrap();

        let paths = LauncherPaths::from_exe(&exe, None);
        assert_eq!(paths.runtime_bin_dir().as_deref(), Some(bin.as_path()));
        assert_eq!(
            paths.game_out,
            dir.join("openbf_data")
                .join("game")
                .join(format!("openbf{EXE_SUFFIX}"))
        );
        assert_eq!(paths.base_game_bin().as_deref(), Some(engine.as_path()));
        assert_eq!(paths.data_dir, dir.join("openbf_data"));

        // A stray empty `bin/` without `openbf-engine` must NOT hijack flat layouts (R6).
        std::fs::remove_file(&engine).unwrap();
        let flat_paths = LauncherPaths::from_exe(&exe, None);
        assert_eq!(flat_paths.runtime_bin_dir(), None);
        assert_eq!(flat_paths.game_out, dir.join(format!("openbf{EXE_SUFFIX}")));

        // N4: an unrelated folder named `versions` at arbitrary depth MUST NOT hijack install_root.
        let stray_exe = PathBuf::from(format!("/opt/versions/OpenBF/x/openbf-launcher{EXE_SUFFIX}"));
        let stray_paths = LauncherPaths::from_exe(&stray_exe, None);
        assert_eq!(
            stray_paths.install_root(),
            PathBuf::from("/opt/versions/OpenBF/x")
        );
        // One level down is not a version folder either; real ones are.
        assert_eq!(
            install_root_from_exe_dir(Path::new("/opt/versions/OpenBF")),
            PathBuf::from("/opt/versions/OpenBF")
        );
        assert_eq!(install_root_from_exe_dir(Path::new("/opt/versions/v1.2.0")), PathBuf::from("/opt"));
        assert_eq!(install_root_from_exe_dir(Path::new("/opt/versions/v1.2.0/bin")), PathBuf::from("/opt"));
        assert_eq!(
            install_root_from_exe_dir(Path::new("/opt/versions/tools/bin")),
            PathBuf::from("/opt/versions/tools/bin")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_layout_uses_sibling_openbf() {
        let dir = scratch("paths_rel");
        let exe = dir.join(format!("openbf-launcher{EXE_SUFFIX}"));
        let openbf = dir.join(format!("openbf{EXE_SUFFIX}"));
        std::fs::write(&openbf, b"stub").unwrap();

        let paths = LauncherPaths::from_exe(&exe, None);
        assert_eq!(paths.checkout_root.as_deref(), Some(dir.as_path()));
        assert_eq!(paths.game_out, openbf);
        assert_eq!(paths.base_game_bin().as_deref(), Some(openbf.as_path()));
        assert_eq!(paths.logs_dir, dir.join("openbf_data").join("logs"));
        assert!(!paths.is_game_ready());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cargo_target_layout_points_to_dist_openbf() {
        let dir = scratch("paths_dev");
        let exe = dir
            .join("engine")
            .join("target")
            .join("debug")
            .join(format!("openbf-launcher{EXE_SUFFIX}"));

        let paths = LauncherPaths::from_exe(&exe, Some(&dir));
        assert_eq!(paths.checkout_root.as_deref(), Some(dir.as_path()));
        assert_eq!(
            paths.game_out,
            dir.join("dist").join(format!("openbf{EXE_SUFFIX}"))
        );
        assert_eq!(paths.base_game_bin(), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn built_status_reads_the_archive_index() {
        let dir = scratch("built_status");
        let exe = dir.join(format!("openbf-launcher{EXE_SUFFIX}"));
        let paths = LauncherPaths::from_exe(&exe, None);
        let stub = dir.join("stub.exe");
        std::fs::write(&stub, b"not an archive").unwrap();
        std::fs::copy(&stub, &paths.game_out).unwrap();
        assert_eq!(paths.built_status(), BuiltStatus::default());

        let asset = dir.join("common.ron");
        std::fs::write(&asset, b"()").unwrap();
        for (name, has_bf1) in [
            ("assets_baked/common_bf2/common.ron", false),
            (BF1_MARKER, true),
        ] {
            pak::write_pack(&stub, &paths.game_out, &[(name.to_owned(), asset.clone())]).unwrap();
            assert_eq!(
                paths.built_status(),
                BuiltStatus {
                    ready: true,
                    has_bf1
                }
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extension_paths_and_fallback_catalog_work() {
        let dir = scratch("ext_paths");
        let exe = dir.join(format!("openbf-launcher{EXE_SUFFIX}"));
        let paths = LauncherPaths::from_exe(&exe, None);
        assert_eq!(
            paths.extensions_profile_path(),
            paths.data_dir.join(extensions::profile::PROFILE_FILE)
        );
        assert_eq!(
            paths.startup_error_path(),
            paths.data_dir.join(extensions::profile::STARTUP_ERROR_FILE)
        );
        let catalog = paths.probe_bundled_extensions();
        assert!(catalog.iter().any(|m| m.id == extensions::OPENBF_VR_ID));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn data_dir_env_override_keeps_exe_and_game_out_intact() {
        let dir = scratch("env_override");
        let exe = dir.join(format!("openbf-launcher{EXE_SUFFIX}"));
        let custom = dir.join("isolated_user_data");

        let paths = LauncherPaths::from_exe_with_env(&exe, None, Some(custom.as_os_str()));
        assert_eq!(paths.exe_dir, dir);
        assert_eq!(paths.game_out, dir.join(format!("openbf{EXE_SUFFIX}")));
        assert_eq!(paths.data_dir, custom);
        assert_eq!(paths.config_path, custom.join("launcher.ron"));
        assert_eq!(paths.mods_dir(), custom.join("mods"));
        assert_eq!(paths.mod_cache_dir(), custom.join("mod_cache"));
        assert_eq!(
            paths.extensions_profile_path(),
            custom.join("extensions.ron")
        );
        assert_eq!(
            paths.startup_error_path(),
            custom.join("last_startup_error.ron")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ffmpeg_bin_prefers_data_tools_then_sibling() {
        let dir = scratch("ffmpeg_bin");
        let exe = dir.join(format!("openbf-launcher{EXE_SUFFIX}"));
        let paths = LauncherPaths::from_exe(&exe, None);
        let name = format!("ffmpeg{EXE_SUFFIX}");

        // Without OPENBF_FFMPEG or bundled files, returns None (callers fall back to PATH).
        if std::env::var_os("OPENBF_FFMPEG").is_none() {
            assert_eq!(paths.ffmpeg_bin(), None);

            let sibling = dir.join(&name);
            std::fs::write(&sibling, b"stub").unwrap();
            assert_eq!(paths.ffmpeg_bin(), Some(sibling));

            let in_tools = paths.data_dir.join("tools").join(&name);
            std::fs::create_dir_all(in_tools.parent().unwrap()).unwrap();
            std::fs::write(&in_tools, b"stub").unwrap();
            assert_eq!(paths.ffmpeg_bin(), Some(in_tools));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
