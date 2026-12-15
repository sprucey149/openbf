//! Game files: what each folder or file the player added holds.
//!
//! The player keeps one list of labelled paths. Each path is a folder (of
//! disc images, a PC install, the Xbox DLC pack, or all of these) or a
//! single disc image. [`scan_path`] walks it with the checks the setup
//! pipeline uses (pipeline/scan.rs) and names every copy it finds.
//! [`select`] then picks one copy per game and platform and fills the
//! per-game [`SourceConfig`]s the pipeline builds from, so the bake itself
//! is unchanged.

use crate::config::{Platform, SourceConfig};
use crate::pipeline::scan::{
    check_not_compressed_wrapper, ci_path, detect_dlc, detect_dlc_file, has_ps2_system_id,
    has_remaster_exe_beside, is_iso9660, looks_like_pc_lvl_dir, GameId, PRIMARY_ORDER,
};
use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How deep below an added folder the scan looks.
pub const MAX_DEPTH: usize = 6;
/// Folders and files one scan visits before it stops (a whole drive added).
const MAX_DIRS: usize = 4000;
const MAX_FILES: usize = 40_000;
const TIME_BUDGET: Duration = Duration::from_secs(20);
/// File name endings looked at as disc images inside a folder.
const DISC_EXTENSIONS: &[&str] = &["iso", "xiso", "img"];

/// The PS2 discs' own file sets (scripts/console_input.py REQUIRED and
/// REQUIRED_BF1): the disc's content says which game it is.
const PS2_BF2_FILES: &[&str] = &[
    "DATA/_LVL_PS2/CORE.LVL",
    "DATA/_LVL_PS2/INGAME.LVL",
    "DATA/_LVL_PS2/SHELL.LVL",
    "SWBFRNT2.ELF",
    "SYSTEM.CNF",
];
const PS2_BF1_FILES: &[&str] = &[
    "DATA/_LVL_PS2/COMMON/ENG/COMMON.LVL",
    "SWBFRONT.ELF",
    "SYSTEM.CNF",
];
/// The Xbox discs' marker files (scripts/input_scan.py XBOX_GAME_FILES).
const XBOX_CORE: &str = "data/_lvl_xbox/core.lvl";
const XBOX_BF2_FILE: &str = "data/_lvl_xbox/ingame.lvl";
const XBOX_BF1_FILE: &str = "data/_lvl_xbox/common/eng/common.lvl";

/// What one found copy is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKind {
    Game(GameId, Platform),
    /// The Xbox DLC heroes (Kit Fisto and Asajj Ventress).
    Dlc,
}

/// Whether the build uses a found copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyUse {
    /// The game's main copy (gameplay data and base assets).
    Main,
    /// Used beside the main copy (textures, fonts, sounds, models).
    Extra,
    /// Used (DLC heroes).
    Used,
    /// Another copy of the same kind comes first.
    #[default]
    Duplicate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundCopy {
    pub kind: CopyKind,
    /// The path the pipeline reads: a disc image, a PC _LVL_PC folder or
    /// the DLC folder.
    pub path: PathBuf,
    pub used: CopyUse,
}

/// Something under the path that looks like game data but is not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: PathBuf,
    pub why: String,
}

/// Everything one added path holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryScan {
    pub root: PathBuf,
    pub copies: Vec<FoundCopy>,
    pub skipped: Vec<Skipped>,
    /// The path does not exist (an unplugged drive, a moved folder).
    pub missing: bool,
    /// The scan stopped at its size or time limit before the end.
    pub cut_short: bool,
}

impl FoundCopy {
    /// One short line for the list, e.g. "Battlefront II - PS2 disc image".
    pub fn title(&self) -> String {
        match self.kind {
            CopyKind::Game(game, platform) => {
                let what = match platform {
                    Platform::Ps2 => "PS2 disc image",
                    Platform::Xbox => "Xbox disc image",
                    Platform::Pc => "PC install",
                };
                format!("{} - {what}", game_name(game))
            }
            CopyKind::Dlc => "Battlefront II - Xbox DLC heroes".to_owned(),
        }
    }
}

/// The games' names as the player knows them.
pub fn game_name(game: GameId) -> &'static str {
    match game {
        GameId::Bf1 => "Battlefront",
        GameId::Bf2 => "Battlefront II",
    }
}

/// `path` shown below `root`: the file or folder name for the root itself,
/// else the relative path with '/' separators.
pub fn shown_below(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        _ => path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned()),
    }
}

/// What one directory is as a whole.
enum DirClass {
    Copy(FoundCopy),
    Skip(Skipped),
    /// An addon folder without the DLC heroes: nothing below is used.
    Addon,
    /// Nothing by itself: look inside.
    Plain,
}

fn found(kind: CopyKind, path: &Path) -> FoundCopy {
    FoundCopy {
        kind,
        path: path.to_path_buf(),
        used: CopyUse::Duplicate,
    }
}

fn skipped(path: &Path, why: impl Into<String>) -> Skipped {
    Skipped {
        path: path.to_path_buf(),
        why: why.into(),
    }
}

fn classify_dir(dir: &Path, root: &Path) -> DirClass {
    for game in [GameId::Bf2, GameId::Bf1] {
        if looks_like_pc_lvl_dir(dir, game) {
            // The LVL checks read only headers, so an extracted console disc
            // passes them too. Every PC release keeps its LVLs in _LVL_PC.
            let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !name.eq_ignore_ascii_case("_LVL_PC") {
                return DirClass::Skip(skipped(
                    dir,
                    "game data outside a PC _LVL_PC folder (an extracted disc?); \
                     add the PC install or the disc image instead",
                ));
            }
            if has_remaster_exe_beside(dir, root) {
                return DirClass::Skip(skipped(
                    dir,
                    "the 64-bit Classic Collection, which is not supported; use the original PC release",
                ));
            }
            return DirClass::Copy(found(CopyKind::Game(game, Platform::Pc), dir));
        }
    }
    if ci_path(dir, "addme.script").is_file() {
        if !detect_dlc(dir).is_empty() {
            return DirClass::Copy(found(CopyKind::Dlc, dir));
        }
        return DirClass::Addon;
    }
    DirClass::Plain
}

/// What one file is: a found copy, a skipped look-alike, or nothing.
/// `direct` is true when the player added this very file, so anything
/// unrecognised is reported rather than passed over.
fn classify_file(path: &Path, direct: bool) -> Option<Result<FoundCopy, Skipped>> {
    let len = path.metadata().ok()?.len();
    if len < 17 * 2048 {
        return direct.then(|| Err(skipped(path, "too small to be a disc image")));
    }
    if check_not_compressed_wrapper(path).is_err() {
        return Some(Err(skipped(
            path,
            "a compressed image or archive; unpack it to a plain .iso first",
        )));
    }
    if let Some(found) = classify_xbox(path) {
        return Some(found);
    }
    if is_iso9660(path).unwrap_or(false) {
        let game = ps2_disc_game(path);
        let ps2 = has_ps2_system_id(path).unwrap_or(false);
        return match (game, ps2) {
            (Some(game), true) => Some(Ok(found(CopyKind::Game(game, Platform::Ps2), path))),
            (None, true) => Some(Err(skipped(
                path,
                "a PS2 disc image, but not Battlefront or cut short",
            ))),
            (Some(game), false) => Some(Err(skipped(
                path,
                format!(
                    "a rebuilt or modified {} disc image (no PLAYSTATION system ID)",
                    game_name(game)
                ),
            ))),
            (None, false) if !detect_dlc_file(path).is_empty() => {
                Some(Ok(found(CopyKind::Dlc, path)))
            }
            (None, false) => direct.then(|| Err(skipped(path, "not a Battlefront disc image"))),
        };
    }
    direct.then(|| Err(skipped(path, "not a disc image this build reads")))
}

/// The game on an ISO9660 image, known by its file set; `None` when the
/// image is unreadable or holds neither game's files.
pub fn ps2_disc_game(path: &Path) -> Option<GameId> {
    let iso = mungefs::iso::Iso::open(File::open(path).ok()?).ok()?;
    let files: HashSet<String> = iso
        .files
        .iter()
        .map(|f| f.path.to_ascii_uppercase())
        .collect();
    let has_all = |set: &[&str]| set.iter().all(|f| files.contains(*f));
    if has_all(PS2_BF2_FILES) {
        Some(GameId::Bf2)
    } else if has_all(PS2_BF1_FILES) {
        Some(GameId::Bf1)
    } else {
        None
    }
}

fn classify_xbox(path: &Path) -> Option<Result<FoundCopy, Skipped>> {
    let xbox = mungefs::xdvdfs::Xdvdfs::open(File::open(path).ok()?).ok()?;
    let has = |name: &str| xbox.find(name).is_some();
    let game = if !has(XBOX_CORE) {
        None
    } else if has(XBOX_BF2_FILE) {
        Some(GameId::Bf2)
    } else if has(XBOX_BF1_FILE) {
        Some(GameId::Bf1)
    } else {
        None
    };
    Some(match game {
        Some(game) => Ok(found(CopyKind::Game(game, Platform::Xbox), path)),
        None => Err(skipped(path, "an Xbox disc image, but not Battlefront")),
    })
}

fn looks_like_disc_name(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| DISC_EXTENSIONS.iter().any(|d| e.eq_ignore_ascii_case(d)))
}

/// Everything under `root`: a single disc image, or a folder walked
/// breadth first to [`MAX_DEPTH`]. Folders that are a copy as a whole are
/// not looked into. Links are followed once each, so a link loop ends.
pub fn scan_path(root: &Path) -> EntryScan {
    let mut scan = EntryScan {
        root: root.to_path_buf(),
        ..EntryScan::default()
    };
    if !root.exists() {
        scan.missing = true;
        return scan;
    }
    if root.is_file() {
        match classify_file(root, true) {
            Some(Ok(copy)) => scan.copies.push(copy),
            Some(Err(skip)) => scan.skipped.push(skip),
            None => {}
        }
        return scan;
    }
    let started = Instant::now();
    let mut seen = HashSet::new();
    seen.insert(std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf()));
    let mut queue = VecDeque::from([(root.to_path_buf(), 0usize)]);
    let (mut dirs, mut files) = (0usize, 0usize);
    while let Some((dir, depth)) = queue.pop_front() {
        dirs += 1;
        if dirs > MAX_DIRS || files > MAX_FILES || started.elapsed() > TIME_BUDGET {
            scan.cut_short = true;
            break;
        }
        match classify_dir(&dir, root) {
            DirClass::Copy(copy) => {
                scan.copies.push(copy);
                continue;
            }
            DirClass::Skip(skip) => {
                scan.skipped.push(skip);
                continue;
            }
            DirClass::Addon => continue,
            DirClass::Plain => {}
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            files += 1;
            let hidden = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                if depth < MAX_DEPTH {
                    let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                    if seen.insert(real) {
                        queue.push_back((path, depth + 1));
                    }
                }
            } else if looks_like_disc_name(&path) {
                match classify_file(&path, false) {
                    Some(Ok(copy)) => scan.copies.push(copy),
                    Some(Err(skip)) => scan.skipped.push(skip),
                    None => {}
                }
            }
        }
    }
    scan
}

/// The copies the build reads, as the pipeline takes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub bf1: SourceConfig,
    pub bf2: SourceConfig,
    pub dlc_dir: Option<PathBuf>,
}

/// Pick the copies the build uses and mark each found copy with its use.
/// The first copy of each game and platform (list order, then scan order)
/// is used; of a game's used copies the one first in the pipeline's
/// primary order (PS2, Xbox, PC) is its main copy and the rest are extras.
/// The first DLC copy is used.
pub fn select(scans: &mut [EntryScan]) -> Selection {
    let mut sel = Selection::default();
    let copies = || scans.iter().flat_map(|s| s.copies.iter());
    let mut chosen: Vec<(usize, CopyKind)> = Vec::new();
    for (index, copy) in copies().enumerate() {
        match copy.kind {
            CopyKind::Game(game, platform) => {
                let slot = match game {
                    GameId::Bf1 => &mut sel.bf1,
                    GameId::Bf2 => &mut sel.bf2,
                };
                if slot.path(platform).is_none() {
                    slot.set_path(platform, copy.path.clone());
                    chosen.push((index, copy.kind));
                }
            }
            CopyKind::Dlc if sel.dlc_dir.is_none() => {
                sel.dlc_dir = Some(copy.path.clone());
                chosen.push((index, copy.kind));
            }
            CopyKind::Dlc => {}
        }
    }
    for game in [GameId::Bf1, GameId::Bf2] {
        let slot = match game {
            GameId::Bf1 => &mut sel.bf1,
            GameId::Bf2 => &mut sel.bf2,
        };
        if let Some(main) = PRIMARY_ORDER.into_iter().find(|p| slot.path(*p).is_some()) {
            slot.platform = main;
        }
    }
    let uses: Vec<CopyUse> = copies()
        .enumerate()
        .map(
            |(index, _)| match chosen.iter().find(|(i, _)| *i == index).map(|(_, k)| *k) {
                Some(CopyKind::Game(game, platform)) => {
                    let slot = if game == GameId::Bf1 {
                        &sel.bf1
                    } else {
                        &sel.bf2
                    };
                    if slot.platform == platform {
                        CopyUse::Main
                    } else {
                        CopyUse::Extra
                    }
                }
                Some(CopyKind::Dlc) => CopyUse::Used,
                None => CopyUse::Duplicate,
            },
        )
        .collect();
    let mut uses = uses.into_iter();
    for scan in scans.iter_mut() {
        for copy in &mut scan.copies {
            copy.used = uses.next().unwrap_or_default();
        }
    }
    sel
}

#[cfg(test)]
pub(crate) mod testing {
    //! A tiny ISO9660 image builder for tests: a volume descriptor with the
    //! given system ID and one sector per directory and per file.

    const SECTOR: usize = 2048;

    fn both32(v: u32) -> [u8; 8] {
        let mut b = [0u8; 8];
        b[..4].copy_from_slice(&v.to_le_bytes());
        b[4..].copy_from_slice(&v.to_be_bytes());
        b
    }

    fn record(name: &[u8], lba: u32, len: u32, dir: bool) -> Vec<u8> {
        let mut r = vec![0u8; 33];
        r[2..10].copy_from_slice(&both32(lba));
        r[10..18].copy_from_slice(&both32(len));
        r[25] = if dir { 2 } else { 0 };
        r[28..32].copy_from_slice(&[1, 0, 0, 1]);
        r[32] = name.len() as u8;
        r.extend_from_slice(name);
        if r.len() % 2 == 1 {
            r.push(0);
        }
        r[0] = r.len() as u8;
        r
    }

    /// An image holding `files` (paths with '/'), each a few bytes.
    pub fn fake_iso(system_id: &str, files: &[&str]) -> Vec<u8> {
        // Directories: every prefix of every file path, root first.
        let mut dirs: Vec<String> = vec![String::new()];
        for f in files {
            let parts: Vec<&str> = f.split('/').collect();
            for i in 1..parts.len() {
                let d = parts[..i].join("/");
                if !dirs.contains(&d) {
                    dirs.push(d);
                }
            }
        }
        let dir_lba = |d: &str| 18 + dirs.iter().position(|x| x == d).unwrap() as u32;
        let file_lba = |i: usize| 18 + dirs.len() as u32 + i as u32;
        let total = 18 + dirs.len() + files.len();
        let mut img = vec![0u8; total * SECTOR];
        let pvd = &mut img[16 * SECTOR..17 * SECTOR];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        let mut sys = [b' '; 32];
        sys[..system_id.len()].copy_from_slice(system_id.as_bytes());
        pvd[8..40].copy_from_slice(&sys);
        pvd[80..88].copy_from_slice(&both32(total as u32));
        pvd[128..132].copy_from_slice(&[0, 8, 8, 0]);
        let root = record(&[0], dir_lba(""), SECTOR as u32, true);
        pvd[156..156 + root.len()].copy_from_slice(&root);
        let term = &mut img[17 * SECTOR..18 * SECTOR];
        term[0] = 255;
        term[1..6].copy_from_slice(b"CD001");
        term[6] = 1;
        for d in &dirs {
            let mut table = record(&[0], dir_lba(d), SECTOR as u32, true);
            table.extend(record(&[1], dir_lba(d), SECTOR as u32, true));
            let parent_of = |p: &str| p.rsplit_once('/').map_or("", |(a, _)| a).to_owned();
            for sub in dirs.iter().filter(|s| !s.is_empty() && parent_of(s) == *d) {
                let name = sub.rsplit('/').next().unwrap();
                table.extend(record(name.as_bytes(), dir_lba(sub), SECTOR as u32, true));
            }
            for (i, f) in files.iter().enumerate() {
                if parent_of(f) == *d {
                    let name = format!("{};1", f.rsplit('/').next().unwrap());
                    table.extend(record(name.as_bytes(), file_lba(i), 4, false));
                }
            }
            let at = dir_lba(d) as usize * SECTOR;
            img[at..at + table.len()].copy_from_slice(&table);
        }
        for i in 0..files.len() {
            let at = file_lba(i) as usize * SECTOR;
            img[at..at + 4].copy_from_slice(b"ucfb");
        }
        img
    }

    pub const BF2_PS2: &[&str] = &[
        "DATA/_LVL_PS2/CORE.LVL",
        "DATA/_LVL_PS2/INGAME.LVL",
        "DATA/_LVL_PS2/SHELL.LVL",
        "SWBFRNT2.ELF",
        "SYSTEM.CNF",
    ];
    pub const BF1_PS2: &[&str] = &[
        "DATA/_LVL_PS2/COMMON/ENG/COMMON.LVL",
        "DATA/_LVL_PS2/CORE.LVL",
        "SWBFRONT.ELF",
        "SYSTEM.CNF",
    ];

    /// A PC _LVL_PC folder of 8-byte stub LVLs under `root`.
    pub fn fake_pc_install(root: &std::path::Path, bf2: bool) -> std::path::PathBuf {
        let lvl = root.join("GameData").join("Data").join("_LVL_PC");
        let extra = if bf2 {
            "INGAME.LVL"
        } else {
            "COMMON/ENG/COMMON.LVL"
        };
        for f in ["CORE.LVL", "MISSION.LVL", extra] {
            let p = lvl.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"ucfb\0\0\0\0").unwrap();
        }
        lvl
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openbf_sources_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ps2_discs_are_told_apart_by_their_files() {
        let dir = temp("ps2_game");
        let bf2 = dir.join("any name.iso");
        let bf1 = dir.join("other.iso");
        let neither = dir.join("neither.iso");
        std::fs::write(&bf2, fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        std::fs::write(&bf1, fake_iso("PLAYSTATION", BF1_PS2)).unwrap();
        std::fs::write(&neither, fake_iso("PLAYSTATION", &["SYSTEM.CNF"])).unwrap();
        assert_eq!(ps2_disc_game(&bf2), Some(GameId::Bf2));
        assert_eq!(ps2_disc_game(&bf1), Some(GameId::Bf1));
        assert_eq!(ps2_disc_game(&neither), None);

        let scan = scan_path(&dir);
        let kinds: Vec<CopyKind> = scan.copies.iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [
                CopyKind::Game(GameId::Bf2, Platform::Ps2),
                CopyKind::Game(GameId::Bf1, Platform::Ps2)
            ]
        );
        assert_eq!(scan.skipped.len(), 1, "{:?}", scan.skipped);
        assert!(scan.skipped[0].why.contains("not Battlefront"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_iso_without_the_playstation_system_id_is_not_a_ps2_disc() {
        let dir = temp("sysid");
        let pc = dir.join("rebuilt.iso");
        std::fs::write(&pc, fake_iso("WIN32", BF2_PS2)).unwrap();
        assert!(is_iso9660(&pc).unwrap());
        assert!(!has_ps2_system_id(&pc).unwrap());
        let scan = scan_path(&pc);
        assert!(scan.copies.is_empty());
        assert!(scan.skipped[0].why.contains("no PLAYSTATION system ID"));
        // The pipeline refuses it too, whatever the player claims it is.
        let cfg = crate::config::LauncherConfig {
            bf2: SourceConfig::single(Platform::Ps2, &pc),
            ..Default::default()
        };
        let err = crate::pipeline::scan::BuildPlan::from_config(&cfg).unwrap_err();
        assert!(format!("{err:#}").contains("PLAYSTATION"), "{err:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_walk_finds_every_kind_and_stops_at_whole_copies() {
        let dir = temp("walk");
        let lvl2 = fake_pc_install(&dir.join("Steam").join("SWBF2"), true);
        let lvl1 = fake_pc_install(&dir.join("BF1"), false);
        // A disc image deep inside the PC install is not looked at.
        std::fs::write(lvl2.join("inside.iso"), fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        let discs = dir.join("discs");
        std::fs::create_dir_all(&discs).unwrap();
        std::fs::write(discs.join("SWBF2.ISO"), fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        std::fs::write(discs.join("notes.txt"), b"hello").unwrap();
        // An addon folder without the DLC heroes is passed over whole.
        let addon = dir.join("ADDON").join("UPDATE_XBOX");
        std::fs::create_dir_all(&addon).unwrap();
        std::fs::write(addon.join("addme.script"), b"ucfb").unwrap();
        std::fs::write(addon.join("x.iso"), fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        // An extracted disc tree passes the header checks but is not a PC install.
        let extracted = dir.join("extracted").join("xbox_bf2");
        std::fs::create_dir_all(&extracted).unwrap();
        for f in ["CORE.LVL", "MISSION.LVL", "INGAME.LVL"] {
            std::fs::write(extracted.join(f), b"ucfb\0\0\0\0").unwrap();
        }
        // Too deep to be found.
        let mut deep = dir.clone();
        for i in 0..=MAX_DEPTH {
            deep = deep.join(format!("d{i}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("deep.iso"), fake_iso("PLAYSTATION", BF1_PS2)).unwrap();

        let scan = scan_path(&dir);
        assert!(!scan.missing && !scan.cut_short);
        let got: Vec<(CopyKind, String)> = scan
            .copies
            .iter()
            .map(|c| (c.kind, shown_below(&dir, &c.path)))
            .collect();
        assert_eq!(
            got,
            [
                (
                    CopyKind::Game(GameId::Bf2, Platform::Ps2),
                    "discs/SWBF2.ISO".to_owned()
                ),
                (
                    CopyKind::Game(GameId::Bf1, Platform::Pc),
                    "BF1/GameData/Data/_LVL_PC".to_owned()
                ),
                (
                    CopyKind::Game(GameId::Bf2, Platform::Pc),
                    "Steam/SWBF2/GameData/Data/_LVL_PC".to_owned()
                ),
            ]
        );
        assert_eq!(lvl1, scan.copies[1].path);
        assert_eq!(scan.skipped.len(), 1, "{:?}", scan.skipped);
        assert_eq!(scan.skipped[0].path, extracted);
        assert!(scan.skipped[0].why.contains("extracted disc"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_loop_ends_and_a_missing_path_is_reported() {
        let dir = temp("loop");
        std::os::unix::fs::symlink(&dir, dir.join("again")).unwrap();
        std::fs::write(dir.join("SWBF2.iso"), fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        let scan = scan_path(&dir);
        assert_eq!(scan.copies.len(), 1);
        assert!(scan_path(&dir.join("gone")).missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_maps_copies_onto_the_pipeline_plan_in_primary_order() {
        let dir = temp("select");
        let a = dir.join("a");
        let b = dir.join("b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let lvl2 = fake_pc_install(&a, true);
        let disc_b = b.join("bf2.iso");
        let disc_b2 = b.join("bf2 again.iso");
        let disc_1 = b.join("bf1.iso");
        std::fs::write(&disc_b, fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        std::fs::write(&disc_b2, fake_iso("PLAYSTATION", BF2_PS2)).unwrap();
        std::fs::write(&disc_1, fake_iso("PLAYSTATION", BF1_PS2)).unwrap();

        let mut scans = vec![scan_path(&a), scan_path(&b)];
        let sel = select(&mut scans);
        assert_eq!(sel.bf2.platform, Platform::Ps2);
        assert_eq!(sel.bf2.path(Platform::Ps2), Some(disc_b2.as_path()));
        assert_eq!(sel.bf2.path(Platform::Pc), Some(lvl2.as_path()));
        assert_eq!(sel.bf1, SourceConfig::single(Platform::Ps2, &disc_1));
        assert_eq!(sel.dlc_dir, None);
        let uses: Vec<CopyUse> = scans
            .iter()
            .flat_map(|s| s.copies.iter().map(|c| c.used))
            .collect();
        // a: the PC install is an extra beside the PS2 disc.
        // b (sorted): "bf1.iso", "bf2 again.iso", "bf2.iso".
        assert_eq!(
            uses,
            [
                CopyUse::Extra,
                CopyUse::Main,
                CopyUse::Main,
                CopyUse::Duplicate
            ]
        );

        // The plan the pipeline builds from the selection.
        let cfg = crate::config::LauncherConfig {
            bf1: sel.bf1.clone(),
            bf2: sel.bf2.clone(),
            ..Default::default()
        };
        let plan = crate::pipeline::scan::BuildPlan::from_config(&cfg).unwrap();
        assert_eq!(
            plan.bf2,
            crate::pipeline::scan::GameSource::Ps2Iso(disc_b2.clone())
        );
        assert_eq!(
            plan.bf2_donors,
            [crate::pipeline::scan::GameSource::PcLvlDir(lvl2.clone())]
        );
        assert_eq!(
            plan.bf1,
            Some(crate::pipeline::scan::GameSource::Ps2Iso(disc_1.clone()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
