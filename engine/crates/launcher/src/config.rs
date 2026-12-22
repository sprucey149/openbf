//! Persistent launcher configuration (`openbf_data/launcher.ron`).
//!
//! Stores the player's labelled game file paths (folders or disc images the
//! launcher scans, see `sources.rs`) and preferred graphics API override.
//! The per-game sources the pipeline builds from are worked out from those
//! paths at run time and saved beside them for older launchers; a file from
//! before the path list is converted on load. Writes are atomic (`.tmp`
//! then rename) so an interrupted save never leaves a partial config behind.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Which edition of a game the user is supplying.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Platform {
    #[default]
    Pc,
    Ps2,
    Xbox,
}

impl Platform {
    pub const ALL: [Platform; 3] = [Platform::Pc, Platform::Ps2, Platform::Xbox];

    pub fn label(self) -> &'static str {
        match self {
            Platform::Pc => "PC",
            Platform::Ps2 => "PS2",
            Platform::Xbox => "Xbox",
        }
    }

    /// True when this platform is selected as an install folder rather than a
    /// disc image file.
    pub fn picks_folder(self) -> bool {
        matches!(self, Platform::Pc)
    }
}

/// One game's input sources: at most one path per platform, and the
/// platform the picker currently shows (`platform`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceConfig {
    #[serde(default)]
    pub platform: Platform,
    #[serde(default)]
    pub paths: BTreeMap<Platform, PathBuf>,
    /// The single path older launchers saved for `platform`; folded into
    /// `paths` on load and never written back.
    #[serde(default, skip_serializing)]
    path: Option<PathBuf>,
}

impl SourceConfig {
    /// A config whose only source is `path` for `platform`, shown in the picker.
    pub fn single(platform: Platform, path: impl Into<PathBuf>) -> Self {
        let mut source = Self {
            platform,
            ..Self::default()
        };
        source.set_path(platform, path.into());
        source
    }

    fn migrate_legacy(&mut self) {
        if let Some(path) = self.path.take() {
            self.paths.entry(self.platform).or_insert(path);
        }
    }

    /// The path chosen for `platform`, if any.
    pub fn path(&self, platform: Platform) -> Option<&Path> {
        self.paths.get(&platform).map(PathBuf::as_path)
    }

    /// The path chosen for the platform the picker shows.
    pub fn active_path(&self) -> Option<&Path> {
        self.path(self.platform)
    }

    pub fn set_path(&mut self, platform: Platform, path: PathBuf) {
        self.paths.insert(platform, path);
    }

    /// Forget `platform`'s path, keeping the other platforms'.
    pub fn clear(&mut self, platform: Platform) {
        self.paths.remove(&platform);
    }

    /// Every chosen source in [`Platform::ALL`] order.
    pub fn sources(&self) -> impl Iterator<Item = (Platform, &Path)> {
        self.paths.iter().map(|(p, path)| (*p, path.as_path()))
    }

    /// True when at least one platform has a path.
    pub fn has_any(&self) -> bool {
        !self.paths.is_empty()
    }

    /// True when at least one path is chosen and every chosen path exists on
    /// disk with its platform's filesystem kind (directory for PC, file for
    /// PS2/Xbox).
    pub fn is_present(&self) -> bool {
        self.has_any()
            && self.sources().all(|(platform, path)| {
                if platform.picks_folder() {
                    path.is_dir()
                } else {
                    path.is_file()
                }
            })
    }
}

/// Optional `WGPU_BACKEND` override passed when launching `openbf`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicsApi {
    #[default]
    Auto,
    Vulkan,
    Dx12,
    Metal,
}

impl GraphicsApi {
    /// Choices that make sense on the host operating system.
    pub fn supported_on_host() -> &'static [GraphicsApi] {
        #[cfg(target_os = "windows")]
        {
            &[GraphicsApi::Auto, GraphicsApi::Dx12, GraphicsApi::Vulkan]
        }
        #[cfg(target_os = "macos")]
        {
            &[GraphicsApi::Auto, GraphicsApi::Metal]
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            &[GraphicsApi::Auto, GraphicsApi::Vulkan]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GraphicsApi::Auto => "Auto (default)",
            GraphicsApi::Vulkan => "Vulkan",
            GraphicsApi::Dx12 => "DirectX 12",
            GraphicsApi::Metal => "Metal",
        }
    }

    /// Value for `WGPU_BACKEND`, or `None` for automatic selection, also for
    /// a backend this system lacks (a data folder copied from another one).
    pub fn wgpu_backend(self) -> Option<&'static str> {
        match self {
            GraphicsApi::Auto => None,
            GraphicsApi::Vulkan => Some("vulkan"),
            GraphicsApi::Dx12 => cfg!(target_os = "windows").then_some("dx12"),
            GraphicsApi::Metal => cfg!(target_os = "macos").then_some("metal"),
        }
    }
}

/// One path in the player's game files list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamePath {
    pub label: String,
    pub path: PathBuf,
}

/// Full launcher state persisted in `openbf_data/launcher.ron`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherConfig {
    /// The player's game files: every folder or disc image to scan.
    #[serde(default)]
    pub game_paths: Vec<GamePath>,
    /// The copies the build reads, worked out from `game_paths` by
    /// `sources::select` (or set by the headless flags). Still written, so
    /// an older launcher (a rollback after a failed update) keeps building
    /// from the same copies; read back only to convert a file without
    /// `game_paths`.
    #[serde(default)]
    pub bf1: SourceConfig,
    #[serde(default)]
    pub bf2: SourceConfig,
    #[serde(default)]
    pub dlc_dir: Option<PathBuf>,
    #[serde(default)]
    pub graphics_api: GraphicsApi,
    #[serde(default)]
    pub group_maps_by_source: bool,
    /// Last launcher version the user acknowledged in the "What's New" banner.
    #[serde(default)]
    pub last_seen_version: Option<String>,
    /// True once first-run auto-detection has completed, so cleared sources are
    /// not refilled on subsequent launches.
    #[serde(default)]
    pub auto_detect_done: bool,
    /// Texture packs in `openbf_data/visual_packs/` the player switched off
    /// (pack names as the launcher lists them). Packs are on by default.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled_visual_packs: BTreeSet<String>,
    /// True when the player turned "Desktop shortcut" off (on by default):
    /// no menu entry or Start Menu shortcut after a build (`app_icons`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub desktop_shortcut_off: bool,
    /// True when `load` converted an older per-game file (save it again).
    #[serde(skip)]
    pub migrated_from_slots: bool,
}

impl LauncherConfig {
    /// Load config from `path`, returning defaults when missing or unreadable.
    /// If `path` exists but fails to decode (invalid UTF-8 or RON), back it up
    /// to `launcher.ron.bak` before falling back to defaults.
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        let parsed = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| ron::from_str::<Self>(text).ok());
        match parsed {
            Some(mut config) => {
                config.bf1.migrate_legacy();
                config.bf2.migrate_legacy();
                config.migrate_slots();
                config
            }
            None => {
                let backup = path.with_extension("ron.bak");
                let _ = std::fs::copy(path, &backup);
                Self::default()
            }
        }
    }

    /// Turn an older file's per-game slots into labelled paths, one per
    /// distinct path, e.g. "Battlefront II PC". The slots stay filled so
    /// the build works before the first scan.
    fn migrate_slots(&mut self) {
        if !self.game_paths.is_empty() {
            return;
        }
        let before = self.game_paths.len();
        let mut add = |label: String, path: &Path| {
            if !self.game_paths.iter().any(|g| g.path == path) {
                self.game_paths.push(GamePath {
                    label,
                    path: path.to_path_buf(),
                });
            }
        };
        for (game, source) in [("Battlefront II", &self.bf2), ("Battlefront", &self.bf1)] {
            for (platform, path) in source.sources() {
                add(format!("{game} {}", platform.label()), path);
            }
        }
        if let Some(dlc) = &self.dlc_dir {
            add("DLC heroes".to_owned(), dlc);
        }
        self.migrated_from_slots = self.game_paths.len() > before;
    }

    /// Fill the build's sources from scans of `game_paths` (in list order).
    pub fn apply_selection(&mut self, selection: crate::sources::Selection) {
        self.bf1 = selection.bf1;
        self.bf2 = selection.bf2;
        self.dlc_dir = selection.dlc_dir;
    }

    /// Save config atomically to `path`.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let pretty = ron::ser::PrettyConfig::new()
            .depth_limit(4)
            .new_line("\n".to_string());
        let text =
            ron::ser::to_string_pretty(self, pretty).context("serializing launcher config")?;
        let tmp = path.with_extension("ron.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }
}

impl LauncherConfig {
    /// The original games' files as the mod converter reads them: soldier
    /// replacements bake against the stock sibling sides and animation banks
    /// of the install or disc this lists.
    pub fn stock_sources(&self) -> extensions::mods::catalog::StockSourceList {
        use extensions::mods::catalog::{SourceGame, SourcePlatform, StockSourceEntry};
        let mut sources = Vec::new();
        for (game, cfg) in [(SourceGame::Bf1, &self.bf1), (SourceGame::Bf2, &self.bf2)] {
            for (platform, path) in cfg.sources() {
                sources.push(StockSourceEntry {
                    game,
                    platform: match platform {
                        Platform::Pc => SourcePlatform::Pc,
                        Platform::Ps2 => SourcePlatform::Ps2,
                        Platform::Xbox => SourcePlatform::Xbox,
                    },
                    path: path.to_path_buf(),
                });
            }
        }
        extensions::mods::catalog::StockSourceList { sources }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_config() {
        let dir =
            std::env::temp_dir().join(format!("openbf_launcher_cfg_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("openbf_data").join("launcher.ron");

        let cfg = LauncherConfig {
            game_paths: vec![
                GamePath {
                    label: "bf games original".to_owned(),
                    path: PathBuf::from("/games"),
                },
                GamePath {
                    label: String::new(),
                    path: PathBuf::from("/discs/bf2.iso"),
                },
            ],
            graphics_api: GraphicsApi::Vulkan,
            group_maps_by_source: true,
            last_seen_version: Some("0.2.0".to_owned()),
            auto_detect_done: true,
            disabled_visual_packs: BTreeSet::from(["upscaled/endor".to_owned()]),
            ..LauncherConfig::default()
        };
        cfg.save(&path).expect("save config");
        let loaded = LauncherConfig::load(&path);
        assert_eq!(loaded, cfg);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn single_path_configs_from_older_launchers_still_load() {
        let dir =
            std::env::temp_dir().join(format!("openbf_launcher_old_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("launcher.ron");
        std::fs::write(
            &path,
            r#"(bf1: (platform: Ps2, path: Some("/games/bf1.iso")), bf2: (platform: Pc, path: Some("/games/SWBF2")), dlc_dir: None, graphics_api: Auto)"#,
        )
        .unwrap();
        let loaded = LauncherConfig::load(&path);
        assert_eq!(
            loaded.bf1,
            SourceConfig::single(Platform::Ps2, "/games/bf1.iso")
        );
        assert_eq!(
            loaded.bf2,
            SourceConfig::single(Platform::Pc, "/games/SWBF2")
        );
        loaded.save(&path).unwrap();
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("path: Some"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn per_game_slot_files_convert_to_labelled_paths() {
        let dir =
            std::env::temp_dir().join(format!("openbf_launcher_slot_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("launcher.ron");
        // A launcher.ron as the per-slot launchers wrote it.
        std::fs::write(
            &path,
            r#"(
    bf1: (
        platform: Ps2,
        paths: {
            Ps2: "/games/bf1.iso",
        },
    ),
    bf2: (
        platform: Pc,
        paths: {
            Pc: "/games/SWBF2",
            Ps2: "/games/bf2.iso",
            Xbox: "/games/bf2x.iso",
        },
    ),
    dlc_dir: Some("/games/DLC_XBOX"),
    graphics_api: Vulkan,
    group_maps_by_source: true,
    last_seen_version: Some("0.1.0"),
    auto_detect_done: true,
)"#,
        )
        .unwrap();
        let loaded = LauncherConfig::load(&path);
        let got: Vec<(&str, &str)> = loaded
            .game_paths
            .iter()
            .map(|g| (g.label.as_str(), g.path.to_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("Battlefront II PC", "/games/SWBF2"),
                ("Battlefront II PS2", "/games/bf2.iso"),
                ("Battlefront II Xbox", "/games/bf2x.iso"),
                ("Battlefront PS2", "/games/bf1.iso"),
                ("DLC heroes", "/games/DLC_XBOX"),
            ]
        );
        assert!(loaded.migrated_from_slots);
        // The slots still feed a build until the first scan.
        assert_eq!(
            loaded.bf2.path(Platform::Xbox),
            Some(Path::new("/games/bf2x.iso"))
        );
        assert_eq!(
            loaded.dlc_dir.as_deref(),
            Some(Path::new("/games/DLC_XBOX"))
        );
        assert_eq!(loaded.graphics_api, GraphicsApi::Vulkan);
        assert!(loaded.group_maps_by_source && loaded.auto_detect_done);

        // Written back with the path list, and read back without converting
        // again.
        loaded.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("game_paths"), "{text}");
        let again = LauncherConfig::load(&path);
        assert!(!again.migrated_from_slots);
        assert_eq!(again.game_paths, loaded.game_paths);
        assert_eq!(again.bf2, loaded.bf2);

        // A launcher from before the path list (a rollback after a failed
        // update) still reads the copies from the new file.
        #[derive(Deserialize)]
        struct SlotLauncher {
            bf1: SourceConfig,
            bf2: SourceConfig,
            dlc_dir: Option<PathBuf>,
        }
        let old: SlotLauncher = ron::from_str(&text).expect("older launcher reads it");
        assert_eq!(old.bf2, loaded.bf2);
        assert_eq!(old.bf1, loaded.bf1);
        assert_eq!(old.dlc_dir, loaded.dlc_dir);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn switching_the_shown_platform_keeps_the_other_paths() {
        let mut source = SourceConfig::single(Platform::Pc, "/games/SWBF2");
        source.platform = Platform::Ps2;
        assert_eq!(source.active_path(), None);
        assert_eq!(source.path(Platform::Pc), Some(Path::new("/games/SWBF2")));
        source.set_path(Platform::Ps2, PathBuf::from("/games/bf2.iso"));
        source.set_path(Platform::Xbox, PathBuf::from("/games/bf2x.iso"));
        assert_eq!(source.sources().count(), 3);
        source.clear(Platform::Ps2);
        assert_eq!(
            source.sources().map(|(p, _)| p).collect::<Vec<_>>(),
            [Platform::Pc, Platform::Xbox]
        );
    }

    #[test]
    fn missing_or_corrupt_config_falls_back_to_default() {
        let dir =
            std::env::temp_dir().join(format!("openbf_launcher_bad_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("launcher.ron");
        assert_eq!(LauncherConfig::load(&path), LauncherConfig::default());

        std::fs::write(&path, "not valid ron {{{").unwrap();
        assert_eq!(LauncherConfig::load(&path), LauncherConfig::default());
        let backup = path.with_extension("ron.bak");
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "not valid ron {{{"
        );

        // Non-UTF-8 bytes must also be backed up to `launcher.ron.bak`.
        let _ = std::fs::remove_file(&backup);
        std::fs::write(&path, [0xffu8, 0xfe, 0xfd]).unwrap();
        assert_eq!(LauncherConfig::load(&path), LauncherConfig::default());
        assert_eq!(std::fs::read(&backup).unwrap(), [0xffu8, 0xfe, 0xfd]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
