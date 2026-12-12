//! Automatic detection of legally installed PC copies of Star Wars: Battlefront
//! (2004) and Star Wars: Battlefront II (2005) across Steam (including custom
//! `libraryfolders.vdf` libraries and Steam Deck / Flatpak), GOG, EA/Origin,
//! and classic retail folders.
//!
//! Every candidate folder is validated through [`resolve_pc_lvl_dir`] so
//! incomplete installs and the 64-bit Classic Collection are never selected.

use crate::pipeline::scan::{resolve_pc_lvl_dir, GameId};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// Detected valid PC installations for Battlefront I and Battlefront II.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetectedInstalls {
    pub bf1: Option<PathBuf>,
    pub bf2: Option<PathBuf>,
}

impl DetectedInstalls {
    pub fn any(&self) -> bool {
        self.bf1.is_some() || self.bf2.is_some()
    }
}

const BF1_FOLDER_NAMES: &[&str] = &[
    "Star Wars Battlefront (Classic 2004)",
    "Star Wars Battlefront (Classic, 2004)",
    "Star Wars Battlefront",
    "STAR WARS Battlefront (Classic, 2004)",
    "STAR WARS Battlefront",
];

const BF2_FOLDER_NAMES: &[&str] = &[
    "Star Wars Battlefront II",
    "Star Wars Battlefront II (Classic, 2005)",
    "STAR WARS Battlefront II",
    "STAR WARS Battlefront II (Classic, 2005)",
    "Star Wars Battlefront 2",
];

/// Scan standard Steam, GOG, EA/Origin, and retail paths on the current machine.
pub fn detect_pc_installs() -> DetectedInstalls {
    let roots = standard_library_roots();
    detect_in_roots(&roots)
}

/// Scan the supplied library roots (`steamapps/common`, `GOG Games`, etc.) and
/// return the first valid Battlefront I and Battlefront II installs found.
pub fn detect_in_roots(roots: &[PathBuf]) -> DetectedInstalls {
    let mut found = DetectedInstalls::default();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        if found.bf1.is_none() {
            for name in BF1_FOLDER_NAMES {
                let candidate = root.join(name);
                if candidate.is_dir() && resolve_pc_lvl_dir(&candidate, GameId::Bf1).is_ok() {
                    found.bf1 = Some(candidate);
                    break;
                }
            }
        }
        if found.bf2.is_none() {
            for name in BF2_FOLDER_NAMES {
                let candidate = root.join(name);
                if candidate.is_dir() && resolve_pc_lvl_dir(&candidate, GameId::Bf2).is_ok() {
                    found.bf2 = Some(candidate);
                    break;
                }
            }
        }
        if found.bf1.is_some() && found.bf2.is_some() {
            break;
        }
    }
    found
}

/// Extract library root paths from a Steam `libraryfolders.vdf` file.
///
/// Parses quoted `"path" "<value>"` entries (with `\\` unescaped) in order,
/// returning `<library>/steamapps/common` for each entry.
pub fn parse_steam_library_vdf(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut tokens = quoted_tokens(line);
        let Some(key) = tokens.next() else { continue };
        let Some(val) = tokens.next() else { continue };
        if key.eq_ignore_ascii_case("path") && !val.is_empty() {
            let unescaped = val.replace("\\\\", "\\");
            out.push(PathBuf::from(unescaped).join("steamapps").join("common"));
        }
    }
    out
}

fn quoted_tokens(line: &str) -> impl Iterator<Item = String> + '_ {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    std::iter::from_fn(move || {
        while i < bytes.len() && bytes[i] != b'"' {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        i += 1; // opening quote
        let start = i;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                let s = String::from_utf8_lossy(&bytes[start..i]).into_owned();
                i += 1;
                return Some(s);
            }
            i += 1;
        }
        None
    })
}

fn standard_library_roots() -> Vec<PathBuf> {
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if seen.insert(p.clone()) {
            roots.push(p);
        }
    };

    let mut steam_roots: Vec<PathBuf> = Vec::new();

    #[cfg(target_os = "windows")]
    {
        for base in [
            std::env::var_os("ProgramFiles(x86)").map(PathBuf::from),
            std::env::var_os("ProgramFiles").map(PathBuf::from),
            Some(PathBuf::from(r"C:\Program Files (x86)")),
            Some(PathBuf::from(r"C:\Program Files")),
        ]
        .into_iter()
        .flatten()
        {
            steam_roots.push(base.join("Steam"));
            push(base.join("GOG Galaxy").join("Games"));
            push(base.join("EA Games"));
            push(base.join("Origin Games"));
            push(base.join("LucasArts"));
        }
        for drive in ["C:", "D:", "E:", "F:"] {
            let root = PathBuf::from(format!("{drive}\\"));
            push(root.join("GOG Games"));
            push(root.join("Games"));
            steam_roots.push(root.join("SteamLibrary"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            steam_roots.push(
                home.join("Library")
                    .join("Application Support")
                    .join("Steam"),
            );
            push(home.join("Games"));
            push(home.join("GOG Games"));
        }
    }

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            steam_roots.push(home.join(".local").join("share").join("Steam"));
            steam_roots.push(home.join(".steam").join("steam"));
            steam_roots.push(home.join(".steam").join("root"));
            // Flatpak Steam (common on SteamOS / Fedora Silverblue / immutable desktops).
            steam_roots.push(
                home.join(".var")
                    .join("app")
                    .join("com.valvesoftware.Steam")
                    .join(".local")
                    .join("share")
                    .join("Steam"),
            );
            push(home.join("Games"));
            push(home.join("GOG Games"));
        }
    }

    for steam in steam_roots {
        let common = steam.join("steamapps").join("common");
        push(common);
        for vdf_rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            let vdf = steam.join(vdf_rel);
            if let Ok(text) = std::fs::read_to_string(&vdf) {
                for lib_common in parse_steam_library_vdf(&text) {
                    push(lib_common);
                }
            }
        }
    }

    roots
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_steam_libraryfolders_vdf_paths() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
        "label"     ""
    }
    "1"
    {
        "path"      "/run/media/mmcblk0p1"
    }
}
"#;
        let paths = parse_steam_library_vdf(vdf);
        assert_eq!(
            paths,
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam")
                    .join("steamapps")
                    .join("common"),
                PathBuf::from("/run/media/mmcblk0p1")
                    .join("steamapps")
                    .join("common"),
            ]
        );
    }

    #[test]
    fn detects_valid_pc_bf1_and_bf2_and_ignores_incomplete_dirs() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("openbf_detect_{}_{nanos}", std::process::id()));
        let bf1 = root
            .join("Star Wars Battlefront (Classic 2004)")
            .join("GameData")
            .join("Data")
            .join("_LVL_PC");
        let bf2 = root
            .join("Star Wars Battlefront II")
            .join("GameData")
            .join("data")
            .join("_lvl_pc");
        let broken = root
            .join("Star Wars Battlefront")
            .join("GameData")
            .join("Data")
            .join("_LVL_PC");
        std::fs::create_dir_all(bf1.join("COMMON").join("ENG")).unwrap();
        std::fs::create_dir_all(&bf2).unwrap();
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(bf1.join("CORE.LVL"), b"ucfb").unwrap();
        std::fs::write(bf1.join("MISSION.LVL"), b"ucfb").unwrap();
        std::fs::write(bf1.join("COMMON").join("ENG").join("COMMON.LVL"), b"ucfb").unwrap();
        std::fs::write(bf2.join("core.lvl"), b"ucfb").unwrap();
        std::fs::write(bf2.join("mission.lvl"), b"ucfb").unwrap();
        std::fs::write(bf2.join("ingame.lvl"), b"ucfb").unwrap();
        // Incomplete install (missing CORE.LVL) must be ignored.
        std::fs::write(broken.join("MISSION.LVL"), b"ucfb").unwrap();

        let detected = detect_in_roots(std::slice::from_ref(&root));
        assert_eq!(
            detected.bf1.as_deref(),
            Some(root.join("Star Wars Battlefront (Classic 2004)").as_path())
        );
        assert_eq!(
            detected.bf2.as_deref(),
            Some(root.join("Star Wars Battlefront II").as_path())
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
