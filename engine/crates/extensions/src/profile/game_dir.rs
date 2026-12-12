//! Where the game itself writes (profiles, saves, logs, black box, round stats),
//! and the one-time move out of the old nested folder.
//!
//! A launcher-installed game runs as `<install>/openbf_data/game/openbf`. Before
//! this fix the game wrote beside itself, so everything landed in
//! `<install>/openbf_data/game/openbf_data/` while the launcher and its "Open
//! logs folder" used `<install>/openbf_data/`. [`resolve_game_data_dir`] now
//! gives the game the launcher's folder, and [`migrate_nested_data`] moves what
//! the old builds wrote into it without dropping a file.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

/// Folder inside `openbf_data/` that holds the launcher-built game.
pub const GAME_SUBDIR: &str = "game";
/// Data folder name.
pub const DATA_SUBDIR: &str = "openbf_data";
/// Suffix of a file kept aside when both folders held different copies.
pub const CONFLICT_TAG: &str = "from-game-folder";

/// The game's data folder.
///
/// 1. `OPENBF_DATA_DIR` when set and not empty (the launcher always sets it).
/// 2. `<root>/openbf_data` when the game runs as `<root>/openbf_data/game/openbf`
///    (launcher install started directly, without the launcher).
/// 3. `openbf_data/` beside the game file, as before (source checkouts, flat
///    release folders).
pub fn resolve_game_data_dir(exe_path: Option<&Path>, env_override: Option<&OsStr>) -> PathBuf {
    if let Some(dir) = env_override.filter(|s| !s.is_empty()) {
        return PathBuf::from(dir);
    }
    let Some(exe_dir) = exe_path.and_then(Path::parent) else {
        return PathBuf::from(DATA_SUBDIR);
    };
    if exe_dir.file_name().is_some_and(|n| n == GAME_SUBDIR) {
        if let Some(parent) = exe_dir.parent() {
            if parent.file_name().is_some_and(|n| n == DATA_SUBDIR) {
                return parent.to_path_buf();
            }
        }
    }
    exe_dir.join(DATA_SUBDIR)
}

/// The old nested folder of a launcher install: `<data_dir>/game/openbf_data`.
pub fn nested_game_data_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(GAME_SUBDIR).join(DATA_SUBDIR)
}

/// What [`migrate_nested_data`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Files and folders moved to the same place in `data_dir`.
    pub moved: usize,
    /// Nested copies identical to the one already in `data_dir`, removed.
    pub duplicates: usize,
    /// Different copies: the older one kept beside the newer under a
    /// `.from-game-folder` name.
    pub kept_aside: Vec<PathBuf>,
    /// Entries that could not be moved (in use, permissions); left in place for
    /// the next start.
    pub failed: Vec<(PathBuf, String)>,
}

impl MigrationReport {
    pub fn is_empty(&self) -> bool {
        self.moved == 0
            && self.duplicates == 0
            && self.kept_aside.is_empty()
            && self.failed.is_empty()
    }

    /// A short note for the player when files were set aside or left behind;
    /// `None` when everything simply moved.
    pub fn player_notice(&self) -> Option<String> {
        if self.kept_aside.is_empty() && self.failed.is_empty() {
            return None;
        }
        let name = |p: &PathBuf| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        };
        let mut parts = Vec::new();
        if !self.kept_aside.is_empty() {
            let names: Vec<_> = self.kept_aside.iter().map(name).collect();
            parts.push(format!("Kept older copies aside: {}.", names.join(", ")));
        }
        if !self.failed.is_empty() {
            let names: Vec<_> = self.failed.iter().map(|(p, _)| name(p)).collect();
            parts.push(format!(
                "Could not move: {} (retried next start).",
                names.join(", ")
            ));
        }
        Some(format!(
            "Moved data from the old game folder. {} See logs/{MIGRATION_LOG}.",
            parts.join(" ")
        ))
    }
}

/// Log of every move, in `<data_dir>/logs/`.
pub const MIGRATION_LOG: &str = "migration.log";

/// Append `report` to `<data_dir>/logs/migration.log`. Does nothing for an
/// empty report.
pub fn log_migration(data_dir: &Path, report: &MigrationReport) -> io::Result<()> {
    use std::io::Write;
    if report.is_empty() {
        return Ok(());
    }
    let logs = data_dir.join("logs");
    std::fs::create_dir_all(&logs)?;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(logs.join(MIGRATION_LOG))?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    writeln!(
        f,
        "[{secs}] moved {} item(s) from {} ({} duplicate(s) removed)",
        report.moved,
        nested_game_data_dir(data_dir).display(),
        report.duplicates
    )?;
    for p in &report.kept_aside {
        writeln!(f, "  kept aside: {}", p.display())?;
    }
    for (p, e) in &report.failed {
        writeln!(f, "  not moved: {} ({e})", p.display())?;
    }
    Ok(())
}

/// Move everything under `<data_dir>/game/openbf_data/` into `data_dir`.
///
/// Nothing is deleted except a byte-identical duplicate that is a separate
/// file. When both folders hold a different file of the same name, the newer
/// one (by modification time) takes the name and the older one stays beside it
/// as `<name>.from-game-folder[-N]`. `profiles.ron` is the exception: the outer
/// copy always keeps the name, because a nested one written after the first
/// move comes from an old game build that started with a fresh profile. Each
/// step is a rename inside one folder tree, so an interrupted run leaves every
/// file in one of the two places and the next run finishes the job. The
/// emptied nested folders are removed.
///
/// A nested folder that is a link (symlink, Windows junction) or that resolves
/// to `data_dir` or into or around it is left alone: merging a folder with
/// itself would remove the only copy of every file.
pub fn migrate_nested_data(data_dir: &Path) -> MigrationReport {
    let mut report = MigrationReport::default();
    let nested = nested_game_data_dir(data_dir);
    if !safe_to_migrate(data_dir, &nested) {
        return report;
    }
    if let Err(e) = std::fs::create_dir_all(data_dir) {
        report.failed.push((data_dir.to_path_buf(), e.to_string()));
        return report;
    }
    merge_dir(&nested, data_dir, &mut report);
    remove_empty_tree(&nested);
    report
}

/// The nested folder is a real folder, reached without links, and is neither
/// `data_dir` itself nor an ancestor or descendant of it once resolved.
fn safe_to_migrate(data_dir: &Path, nested: &Path) -> bool {
    let Some(game) = nested.parent() else {
        return false;
    };
    for p in [game, nested] {
        match std::fs::symlink_metadata(p) {
            Ok(m) if m.is_dir() && !is_link(&m) => {}
            _ => return false,
        }
    }
    let (Ok(data_real), Ok(nested_real)) = (
        std::fs::canonicalize(data_dir),
        std::fs::canonicalize(nested),
    ) else {
        return false;
    };
    // The nested folder must sit exactly two levels under data_dir.
    if nested_real.parent().and_then(Path::parent) != Some(data_real.as_path()) {
        return false;
    }
    !(data_real.starts_with(&nested_real) || nested_real == data_real)
}

/// A symlink, or on Windows any reparse point (junctions included).
fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// Both paths name the same file on disk (hard links, or a path through a link).
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        // Unknown: treat as the same so nothing is removed.
        _ => true,
    }
}

/// Files whose outer copy always keeps the name (see [`migrate_nested_data`]).
const OUTER_WINS: &[&str] = &["profiles.ron"];

fn merge_dir(src_dir: &Path, dst_dir: &Path, report: &mut MigrationReport) {
    let entries = match std::fs::read_dir(src_dir) {
        Ok(rd) => rd,
        Err(e) => {
            report.failed.push((src_dir.to_path_buf(), e.to_string()));
            return;
        }
    };
    let mut names: Vec<_> = entries.flatten().map(|e| e.file_name()).collect();
    names.sort();
    for name in names {
        let src = src_dir.join(&name);
        let dst = dst_dir.join(&name);
        if let Err(e) = merge_entry(&src, &dst, report) {
            report.failed.push((src, e.to_string()));
        }
    }
}

fn merge_entry(src: &Path, dst: &Path, report: &mut MigrationReport) -> io::Result<()> {
    let src_meta = std::fs::symlink_metadata(src)?;
    let dst_meta = match std::fs::symlink_metadata(dst) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::rename(src, dst)?;
            report.moved += 1;
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    if same_file(src, dst) {
        // One file or folder reached two ways: leave it.
        return Ok(());
    }
    if src_meta.is_dir() && dst_meta.is_dir() {
        merge_dir(src, dst, report);
        return Ok(());
    }
    if src_meta.is_file() && dst_meta.is_file() && same_bytes(src, dst)? {
        std::fs::remove_file(src)?;
        report.duplicates += 1;
        return Ok(());
    }
    // Different copies (or a file against a folder): the newer takes the name,
    // except for the files the outer copy always keeps.
    let outer_wins = dst
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(|n| OUTER_WINS.contains(&n));
    let src_newer = !outer_wins && modified(&src_meta) > modified(&dst_meta);
    let aside = free_aside_name(dst);
    if src_newer && src_meta.is_file() == dst_meta.is_file() {
        std::fs::rename(dst, &aside)?;
        if let Err(e) = std::fs::rename(src, dst) {
            // Put the destination back so the game still finds a copy.
            let _ = std::fs::rename(&aside, dst);
            return Err(e);
        }
    } else {
        std::fs::rename(src, &aside)?;
    }
    report.moved += 1;
    report.kept_aside.push(aside);
    Ok(())
}

fn modified(meta: &std::fs::Metadata) -> std::time::SystemTime {
    meta.modified().unwrap_or(std::time::UNIX_EPOCH)
}

/// `<name>.from-game-folder`, or `-2`, `-3`, ... when taken.
fn free_aside_name(dst: &Path) -> PathBuf {
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut n = 1u32;
    loop {
        let candidate = if n == 1 {
            dst.with_file_name(format!("{name}.{CONFLICT_TAG}"))
        } else {
            dst.with_file_name(format!("{name}.{CONFLICT_TAG}-{n}"))
        };
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    use std::io::Read;
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let mut fa = io::BufReader::new(std::fs::File::open(a)?);
    let mut fb = io::BufReader::new(std::fs::File::open(b)?);
    let mut ba = [0u8; 64 * 1024];
    let mut bb = [0u8; 64 * 1024];
    loop {
        let n = fa.read(&mut ba)?;
        if n == 0 {
            return Ok(true);
        }
        fb.read_exact(&mut bb[..n])?;
        if ba[..n] != bb[..n] {
            return Ok(false);
        }
    }
}

/// Remove `dir` and its sub-folders when they hold no files.
fn remove_empty_tree(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_tree(&entry.path());
            }
        }
    }
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openbf_gamedir_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_mtime(path: &Path, secs_ago: u64) {
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(secs_ago))
            .unwrap();
    }

    #[test]
    fn game_data_dir_uses_env_then_launcher_layout_then_beside_the_game() {
        let root = Path::new("/inst");
        let installed = root.join("openbf_data").join("game").join("openbf");
        let custom = Path::new("/elsewhere/data");

        // The launcher passes its folder.
        assert_eq!(
            resolve_game_data_dir(Some(&installed), Some(custom.as_os_str())),
            custom
        );
        // An empty override is ignored.
        assert_eq!(
            resolve_game_data_dir(Some(&installed), Some(OsStr::new(""))),
            root.join("openbf_data")
        );
        // Started directly from the install: the launcher's folder, not a nested one.
        assert_eq!(
            resolve_game_data_dir(Some(&installed), None),
            root.join("openbf_data")
        );
        // Source checkout and flat release folders keep the old place.
        let dist = Path::new("/repo/dist/openbf");
        assert_eq!(
            resolve_game_data_dir(Some(dist), None),
            Path::new("/repo/dist/openbf_data")
        );
        let target = Path::new("/repo/engine/target/release/game");
        assert_eq!(
            resolve_game_data_dir(Some(target), None),
            Path::new("/repo/engine/target/release/openbf_data")
        );
        // A folder named game that is not inside openbf_data keeps the old place.
        let other = Path::new("/srv/me/game/openbf");
        assert_eq!(
            resolve_game_data_dir(Some(other), None),
            Path::new("/srv/me/game/openbf_data")
        );
        assert_eq!(resolve_game_data_dir(None, None), Path::new("openbf_data"));
    }

    #[test]
    fn migration_moves_everything_and_loses_nothing() {
        let data = scratch("migrate").join("openbf_data");
        let nested = nested_game_data_dir(&data);
        std::fs::create_dir_all(nested.join("saves").join("Rex")).unwrap();
        std::fs::create_dir_all(nested.join("logs")).unwrap();
        std::fs::create_dir_all(data.join("logs")).unwrap();
        std::fs::create_dir_all(data.join("game")).unwrap();
        std::fs::write(data.join("game").join("openbf"), b"exe").unwrap();
        std::fs::write(nested.join("profiles.ron"), b"nested profile").unwrap();
        std::fs::write(nested.join("profiles.lock"), b"").unwrap();
        std::fs::write(nested.join("saves").join("Rex").join("a.ron"), b"save a").unwrap();
        std::fs::write(nested.join("logs").join("openbf-1.log"), b"log 1").unwrap();
        std::fs::write(data.join("logs").join("openbf-2.log"), b"log 2").unwrap();
        std::fs::write(data.join("launcher.ron"), b"launcher").unwrap();
        // Same name, same bytes: one copy remains.
        std::fs::write(data.join("profiles.lock"), b"").unwrap();
        // Same name, different bytes: the newer wins the name.
        std::fs::write(data.join("recent_games.ron"), b"outer older").unwrap();
        std::fs::write(nested.join("recent_games.ron"), b"nested newer").unwrap();
        set_mtime(&data.join("recent_games.ron"), 3600);
        std::fs::write(data.join("settings.ron"), b"outer newer").unwrap();
        std::fs::write(nested.join("settings.ron"), b"nested older").unwrap();
        set_mtime(&nested.join("settings.ron"), 3600);

        let report = migrate_nested_data(&data);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.duplicates, 1);
        assert_eq!(report.kept_aside.len(), 2);

        let read = |p: PathBuf| std::fs::read(p).unwrap();
        assert_eq!(read(data.join("profiles.ron")), b"nested profile");
        assert_eq!(
            read(data.join("saves").join("Rex").join("a.ron")),
            b"save a"
        );
        assert_eq!(read(data.join("logs").join("openbf-1.log")), b"log 1");
        assert_eq!(read(data.join("logs").join("openbf-2.log")), b"log 2");
        assert_eq!(read(data.join("launcher.ron")), b"launcher");
        assert_eq!(read(data.join("recent_games.ron")), b"nested newer");
        assert_eq!(
            read(data.join(format!("recent_games.ron.{CONFLICT_TAG}"))),
            b"outer older"
        );
        assert_eq!(read(data.join("settings.ron")), b"outer newer");
        assert_eq!(
            read(data.join(format!("settings.ron.{CONFLICT_TAG}"))),
            b"nested older"
        );
        // The nested folder is gone; the game itself is untouched.
        assert!(!nested.exists());
        assert_eq!(read(data.join("game").join("openbf")), b"exe");

        // A second run has nothing to do.
        assert!(migrate_nested_data(&data).is_empty());
        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[test]
    fn interrupted_migration_finishes_on_the_next_run() {
        let data = scratch("migrate_resume").join("openbf_data");
        let nested = nested_game_data_dir(&data);
        std::fs::create_dir_all(nested.join("saves")).unwrap();
        std::fs::create_dir_all(data.join("saves")).unwrap();
        // As if the first run moved one save and stopped.
        std::fs::write(data.join("saves").join("one.ron"), b"1").unwrap();
        std::fs::write(nested.join("saves").join("two.ron"), b"2").unwrap();
        std::fs::write(nested.join("profiles.ron"), b"p").unwrap();

        let report = migrate_nested_data(&data);
        assert!(report.failed.is_empty());
        assert_eq!(report.moved, 2);
        assert_eq!(
            std::fs::read(data.join("saves").join("one.ron")).unwrap(),
            b"1"
        );
        assert_eq!(
            std::fs::read(data.join("saves").join("two.ron")).unwrap(),
            b"2"
        );
        assert_eq!(std::fs::read(data.join("profiles.ron")).unwrap(), b"p");
        assert!(!nested.exists());
        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn nested_folder_linked_back_to_the_data_folder_deletes_nothing() {
        use std::os::unix::fs::symlink;
        let data = scratch("migrate_loop").join("openbf_data");
        std::fs::create_dir_all(data.join("game")).unwrap();
        std::fs::create_dir_all(data.join("saves")).unwrap();
        std::fs::create_dir_all(data.join("cache")).unwrap();
        std::fs::write(data.join("game").join("openbf"), b"exe").unwrap();
        std::fs::write(data.join("extensions.ron"), b"ext").unwrap();
        std::fs::write(data.join("profiles.ron"), b"profile").unwrap();
        std::fs::write(data.join("saves").join("a.ron"), b"save").unwrap();
        std::fs::write(data.join("cache").join("c.bin"), b"cache").unwrap();
        // The player's workaround: game/openbf_data -> .. (the data folder).
        symlink("..", nested_game_data_dir(&data)).unwrap();

        let report = migrate_nested_data(&data);
        assert!(report.is_empty(), "{report:?}");
        let read = |p: PathBuf| std::fs::read(p).unwrap();
        assert_eq!(read(data.join("game").join("openbf")), b"exe");
        assert_eq!(read(data.join("extensions.ron")), b"ext");
        assert_eq!(read(data.join("profiles.ron")), b"profile");
        assert_eq!(read(data.join("saves").join("a.ron")), b"save");
        assert_eq!(read(data.join("cache").join("c.bin")), b"cache");
        assert!(std::fs::symlink_metadata(nested_game_data_dir(&data))
            .unwrap()
            .file_type()
            .is_symlink());

        // An absolute link, and a linked game folder, are left alone as well.
        std::fs::remove_file(nested_game_data_dir(&data)).unwrap();
        symlink(&data, nested_game_data_dir(&data)).unwrap();
        assert!(migrate_nested_data(&data).is_empty());
        std::fs::remove_file(nested_game_data_dir(&data)).unwrap();
        let outside = data.parent().unwrap().join("elsewhere");
        std::fs::create_dir_all(outside.join("openbf_data")).unwrap();
        std::fs::write(outside.join("openbf_data").join("x.ron"), b"x").unwrap();
        std::fs::rename(data.join("game"), data.join("game.real")).unwrap();
        symlink(&outside, data.join("game")).unwrap();
        assert!(migrate_nested_data(&data).is_empty());
        assert_eq!(read(outside.join("openbf_data").join("x.ron")), b"x");
        assert_eq!(read(data.join("game.real").join("openbf")), b"exe");
        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn nested_entries_that_are_the_outer_ones_are_left_alone() {
        use std::os::unix::fs::symlink;
        let data = scratch("migrate_samefile").join("openbf_data");
        let nested = nested_game_data_dir(&data);
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(data.join("saves")).unwrap();
        std::fs::write(data.join("saves").join("a.ron"), b"save").unwrap();
        std::fs::write(data.join("profiles.ron"), b"profile").unwrap();
        std::fs::write(data.join("settings.ron"), b"settings").unwrap();
        // Links and a hard link back to the outer copies.
        symlink(data.join("saves"), nested.join("saves")).unwrap();
        symlink(data.join("profiles.ron"), nested.join("profiles.ron")).unwrap();
        std::fs::hard_link(data.join("settings.ron"), nested.join("settings.ron")).unwrap();

        let report = migrate_nested_data(&data);
        assert!(report.is_empty(), "{report:?}");
        let read = |p: PathBuf| std::fs::read(p).unwrap();
        assert_eq!(read(data.join("saves").join("a.ron")), b"save");
        assert_eq!(read(data.join("profiles.ron")), b"profile");
        assert_eq!(read(data.join("settings.ron")), b"settings");
        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[test]
    fn a_newer_nested_profile_never_replaces_the_outer_one_and_is_reported() {
        let data = scratch("migrate_profile").join("openbf_data");
        let nested = nested_game_data_dir(&data);
        std::fs::create_dir_all(&nested).unwrap();
        // The player's real profile, already moved up by an earlier run.
        std::fs::write(data.join("profiles.ron"), b"real profile").unwrap();
        set_mtime(&data.join("profiles.ron"), 3600);
        // An old game build ran again and wrote a fresh default beside itself.
        std::fs::write(nested.join("profiles.ron"), b"fresh default").unwrap();

        let report = migrate_nested_data(&data);
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(
            std::fs::read(data.join("profiles.ron")).unwrap(),
            b"real profile"
        );
        let aside = data.join(format!("profiles.ron.{CONFLICT_TAG}"));
        assert_eq!(std::fs::read(&aside).unwrap(), b"fresh default");
        assert_eq!(report.kept_aside, vec![aside]);

        let notice = report.player_notice().unwrap();
        assert!(notice.contains("profiles.ron.from-game-folder"), "{notice}");
        log_migration(&data, &report).unwrap();
        let log = std::fs::read_to_string(data.join("logs").join(MIGRATION_LOG)).unwrap();
        assert!(log.contains("kept aside:"), "{log}");
        assert!(log.contains("profiles.ron.from-game-folder"), "{log}");
        // A plain move needs no notice and an empty report writes no log line.
        assert_eq!(MigrationReport::default().player_notice(), None);
        let before = log.len();
        log_migration(&data, &MigrationReport::default()).unwrap();
        assert_eq!(
            std::fs::read_to_string(data.join("logs").join(MIGRATION_LOG))
                .unwrap()
                .len(),
            before
        );
        let _ = std::fs::remove_dir_all(data.parent().unwrap());
    }

    #[test]
    fn no_nested_folder_means_no_work() {
        let data = scratch("migrate_none").join("openbf_data");
        assert!(migrate_nested_data(&data).is_empty());
        assert!(!data.exists());
    }
}
