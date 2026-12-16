//! Safe mod archive (.zip) import for the launcher.
//!
//! Unpacks a player-supplied ZIP archive into a temporary staging folder inside
//! mods/, enforces cross-platform path safety (rejecting absolute paths,
//! parent traversal, Windows drive/device names, symlinks, file-count caps, and
//! actual-byte zip-bomb limits), and atomically moves the completed mod folder
//! into place. Any failure cleans up the staging folder completely.
//!
//! 7z archives are not supported because no pure-Rust 7z crate is vendored or
//! locked in this workspace.

use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use zip::ZipArchive;

/// Default maximum number of entries allowed in one mod archive.
pub const DEFAULT_MAX_FILES: usize = 4_096;
/// Default maximum total unpacked bytes allowed from one mod archive (2 GiB).
pub const DEFAULT_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Safety limits enforced while unpacking a mod archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    pub max_files: usize,
    pub max_bytes: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_files: DEFAULT_MAX_FILES,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

/// Outcome of a successful mod archive import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedMod {
    pub folder_name: String,
    pub dest_dir: PathBuf,
    pub files: usize,
    pub bytes: u64,
}

/// Shared between a background import and the UI: a cancel flag and the
/// bytes unpacked so far out of the archive's declared total.
#[derive(Debug, Default)]
pub struct ImportControl {
    cancel: AtomicBool,
    done_bytes: AtomicU64,
    total_bytes: AtomicU64,
}

impl ImportControl {
    /// Ask the import to stop; it removes its staging folder and fails.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// (bytes unpacked, declared total); the total is 0 until checked.
    pub fn progress(&self) -> (u64, u64) {
        (
            self.done_bytes.load(Ordering::Relaxed),
            self.total_bytes.load(Ordering::Relaxed),
        )
    }

    fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            bail!("import cancelled");
        }
        Ok(())
    }
}

/// RAII cleanup guard for the hidden staging folder inside mods/.
struct StagingDir {
    path: PathBuf,
    active: bool,
}

impl StagingDir {
    fn create(mods_dir: &Path) -> Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(mods_dir)
            .with_context(|| format!("creating mods directory {}", mods_dir.display()))?;
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = mods_dir.join(format!(".openbf-import-{}-{n}.tmp", std::process::id()));
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
        fs::create_dir_all(&path)
            .with_context(|| format!("creating staging folder {}", path.display()))?;
        Ok(Self { path, active: true })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Import a .zip mod archive into mods_dir using default safety limits.
pub fn import_zip_mod(archive_path: &Path, mods_dir: &Path) -> Result<ImportedMod> {
    import_zip_mod_with_limits(archive_path, mods_dir, ArchiveLimits::default())
}

/// Import a .zip mod archive into mods_dir using explicit safety limits.
pub fn import_zip_mod_with_limits(
    archive_path: &Path,
    mods_dir: &Path,
    limits: ArchiveLimits,
) -> Result<ImportedMod> {
    import_zip_mod_controlled(archive_path, mods_dir, limits, &ImportControl::default())
}

/// Import as import_zip_mod_with_limits, reporting progress to control and
/// stopping (with nothing left behind) once control is cancelled.
pub fn import_zip_mod_controlled(
    archive_path: &Path,
    mods_dir: &Path,
    limits: ArchiveLimits,
    control: &ImportControl,
) -> Result<ImportedMod> {
    if !archive_path.is_file() {
        bail!("archive does not exist: {}", archive_path.display());
    }
    let ext = archive_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if ext.as_deref() != Some("zip") {
        bail!("unsupported archive format (only .zip is supported)");
    }

    let file = File::open(archive_path)
        .with_context(|| format!("opening archive {}", archive_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("reading ZIP archive {}", archive_path.display()))?;

    let entry_count = archive.len();
    if entry_count == 0 {
        bail!("archive is empty");
    }
    if entry_count > limits.max_files {
        bail!(
            "archive has {entry_count} entries, exceeding the limit of {} files",
            limits.max_files
        );
    }

    // Pass 1: validate every entry's path, mode, and declared size before touching disk.
    let mut plan: Vec<(usize, Vec<String>, bool)> = Vec::with_capacity(entry_count);
    let mut seen_files_lower: BTreeSet<String> = BTreeSet::new();
    let mut spellings: BTreeMap<String, (String, bool)> = BTreeMap::new();
    let mut top_roots: BTreeSet<String> = BTreeSet::new();
    let mut has_root_file = false;
    let mut declared_total: u64 = 0;

    for idx in 0..entry_count {
        control.check()?;
        let entry = archive
            .by_index(idx)
            .with_context(|| format!("reading ZIP entry #{idx}"))?;
        let raw_name = entry.name().to_owned();
        if let Some(mode) = entry.unix_mode() {
            let kind = mode & 0o170_000;
            if kind == 0o120_000 {
                bail!("archive contains a symlink ({raw_name}), which is refused for safety");
            }
            if kind != 0 && kind != 0o100_000 && kind != 0o040_000 {
                bail!("archive contains a special file ({raw_name}), which is refused for safety");
            }
        }

        let is_dir = entry.is_dir() || raw_name.ends_with('/') || raw_name.ends_with('\\');
        let parts = validate_entry_path(&raw_name)?;
        if is_ignored_metadata(&parts) {
            continue;
        }
        check_case_spelling(&parts, is_dir, &mut spellings, &raw_name)?;
        if !is_dir {
            declared_total = declared_total.saturating_add(entry.size());
            if declared_total > limits.max_bytes {
                bail!(
                    "archive unpacked size exceeds limit of {} bytes",
                    limits.max_bytes
                );
            }
            let lower_key = parts
                .iter()
                .map(|p| p.to_lowercase())
                .collect::<Vec<_>>()
                .join("/");
            if !seen_files_lower.insert(lower_key) {
                bail!("archive contains colliding file paths (case-insensitive): {raw_name}");
            }
            if parts.len() == 1 {
                has_root_file = true;
            }
        }
        top_roots.insert(parts[0].clone());
        plan.push((idx, parts, is_dir));
    }

    let file_count = plan.iter().filter(|(_, _, is_dir)| !*is_dir).count();
    if file_count == 0 {
        bail!("archive contains no files to import");
    }
    if file_count > limits.max_files {
        bail!(
            "archive has {file_count} files, exceeding the limit of {}",
            limits.max_files
        );
    }

    // Decide whether the archive wraps everything in a single top-level folder.
    let unwrap_root = !has_root_file && top_roots.len() == 1;
    let folder_name = if unwrap_root {
        sanitize_folder_name(top_roots.iter().next().unwrap())?
    } else {
        let stem = archive_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("imported_mod");
        sanitize_folder_name(stem)?
    };

    // Refuse overwriting an existing mod folder (case-insensitive for cross-OS consistency).
    if has_existing_folder_ci(mods_dir, &folder_name)? {
        bail!("a mod folder named '{folder_name}' already exists in mods/");
    }

    // Pass 2: unpack into hidden staging dir with live decompressed byte cap.
    control.total_bytes.store(declared_total, Ordering::Relaxed);
    control.check()?;
    let staging = StagingDir::create(mods_dir)?;
    let staged_payload = staging.path().join("payload");
    fs::create_dir_all(&staged_payload)?;

    let mut total_bytes: u64 = 0;
    let mut buf = [0u8; 32 * 1024];

    for (idx, parts, is_dir) in &plan {
        let rel_parts = if unwrap_root { &parts[1..] } else { &parts[..] };
        if rel_parts.is_empty() {
            continue;
        }
        let target = join_components(&staged_payload, rel_parts);
        if *is_dir {
            fs::create_dir_all(&target)
                .with_context(|| format!("creating directory {}", target.display()))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating parent directory {}", parent.display()))?;
        }

        let entry = archive
            .by_index(*idx)
            .with_context(|| format!("opening ZIP entry #{idx}"))?;
        let remaining = limits.max_bytes.saturating_sub(total_bytes);
        let mut reader = entry.take(remaining.saturating_add(1));
        let mut out =
            File::create(&target).with_context(|| format!("creating file {}", target.display()))?;
        let mut entry_bytes: u64 = 0;
        loop {
            control.check()?;
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            entry_bytes = entry_bytes.saturating_add(n as u64);
            if total_bytes.saturating_add(entry_bytes) > limits.max_bytes {
                bail!(
                    "archive unpacked size exceeds limit of {} bytes (possible zip bomb)",
                    limits.max_bytes
                );
            }
            out.write_all(&buf[..n])?;
            control.done_bytes.fetch_add(n as u64, Ordering::Relaxed);
        }
        out.flush()?;
        total_bytes += entry_bytes;
    }

    // Atomically move the completed mod folder into mods/<folder_name>.
    let dest_dir = mods_dir.join(&folder_name);
    control.check()?;
    if has_existing_folder_ci(mods_dir, &folder_name)? {
        bail!("a mod folder named '{folder_name}' already exists in mods/");
    }
    fs::rename(&staged_payload, &dest_dir)
        .with_context(|| format!("moving unpacked mod into {}", dest_dir.display()))?;

    // StagingDir::drop removes the now-empty hidden wrapper directory.
    Ok(ImportedMod {
        folder_name,
        dest_dir,
        files: file_count,
        bytes: total_bytes,
    })
}

/// Validate one raw ZIP entry path identically across Windows, macOS, and Linux.
fn validate_entry_path(raw: &str) -> Result<Vec<String>> {
    if raw.is_empty() {
        bail!("archive contains an empty path");
    }
    if raw.contains('\0') {
        bail!("archive path contains NUL byte");
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        bail!("archive contains absolute path: {raw}");
    }
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        bail!("archive contains root-only path: {raw}");
    }

    let mut parts = Vec::new();
    for seg in trimmed.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            bail!("archive contains parent path traversal (..): {raw}");
        }
        validate_component(seg, raw)?;
        parts.push(seg.to_owned());
    }
    if parts.is_empty() {
        bail!("archive path resolves to empty: {raw}");
    }
    Ok(parts)
}

/// Refuse paths that unpack differently on case-folding file systems: one
/// folder spelled two ways, or a name used as both a file and a folder.
/// Without this, Linux keeps two folders where Windows and macOS merge them.
fn check_case_spelling(
    parts: &[String],
    is_dir: bool,
    spellings: &mut BTreeMap<String, (String, bool)>,
    raw: &str,
) -> Result<()> {
    for i in 1..=parts.len() {
        let exact = parts[..i].join("/");
        let key = exact.to_lowercase();
        let file_here = i == parts.len() && !is_dir;
        match spellings.get(&key) {
            Some((seen, seen_file)) => {
                if *seen != exact || *seen_file != file_here {
                    bail!("archive contains colliding paths (case-insensitive): {raw}");
                }
            }
            None => {
                spellings.insert(key, (exact, file_here));
            }
        }
    }
    Ok(())
}

fn validate_component(seg: &str, full: &str) -> Result<()> {
    if seg.ends_with(' ') || seg.ends_with('.') {
        bail!("archive path component ends with space or dot: {full}");
    }
    for ch in seg.chars() {
        if (ch as u32) < 0x20 || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
            bail!("archive path contains invalid character '{ch}': {full}");
        }
    }
    let stem = seg.split('.').next().unwrap_or(seg);
    if is_windows_reserved_name(stem) {
        bail!("archive path uses reserved Windows device name '{stem}': {full}");
    }
    Ok(())
}

fn is_windows_reserved_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn sanitize_folder_name(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed.starts_with('.') || trimmed == ".." {
        bail!("invalid mod folder name '{raw}'");
    }
    validate_component(trimmed, raw)?;
    Ok(trimmed.to_owned())
}

fn is_ignored_metadata(parts: &[String]) -> bool {
    parts.first().is_some_and(|p| p == "__MACOSX") || parts.last().is_some_and(|p| p == ".DS_Store")
}

fn has_existing_folder_ci(mods_dir: &Path, name: &str) -> Result<bool> {
    if !mods_dir.is_dir() {
        return Ok(false);
    }
    let needle = name.to_lowercase();
    for entry in fs::read_dir(mods_dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().to_lowercase() == needle {
            return Ok(true);
        }
    }
    Ok(false)
}

fn join_components(base: &Path, parts: &[String]) -> PathBuf {
    let mut out = base.to_path_buf();
    for part in parts {
        out.push(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::FileOptions;
    use zip::CompressionMethod;

    fn temp_root(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "openbf-mod-archive-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
        let file = File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        for &(name, data, mode) in entries {
            let mut opts = FileOptions::default().compression_method(CompressionMethod::Deflated);
            if let Some(m) = mode {
                opts = opts.unix_permissions(m);
            }
            if name.ends_with('/') {
                writer.add_directory(name, opts).unwrap();
            } else {
                writer.start_file(name, opts).unwrap();
                writer.write_all(data).unwrap();
            }
        }
        writer.finish().unwrap();
    }

    fn list_entries(dir: &Path) -> Vec<String> {
        if !dir.is_dir() {
            return Vec::new();
        }
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn imports_wrapped_and_loose_zip_archives_cleanly() {
        let root = temp_root("happy");
        let mods = root.join("mods");
        let wrapped = root.join("wrapped.zip");
        write_zip(
            &wrapped,
            &[
                ("__MACOSX/MyMod/._all.lvl", b"junk", None),
                ("MyMod/data/_LVL_PC/SIDE/all.lvl", b"ucfb-payload", None),
                ("MyMod/.DS_Store", b"ds", None),
            ],
        );

        let res = import_zip_mod(&wrapped, &mods).unwrap();
        assert_eq!(res.folder_name, "MyMod");
        assert_eq!(res.files, 1);
        assert_eq!(res.bytes, 12);
        assert_eq!(
            fs::read(mods.join("MyMod/data/_LVL_PC/SIDE/all.lvl")).unwrap(),
            b"ucfb-payload"
        );
        assert!(!mods.join("__MACOSX").exists());
        assert_eq!(list_entries(&mods), vec!["MyMod"]);

        // Loose files at root unpack into a folder named after the ZIP stem.
        let loose = root.join("LoosePack.zip");
        write_zip(
            &loose,
            &[
                ("addme.script", b"script", None),
                ("data/_LVL_PC/mission.lvl", b"mission", None),
            ],
        );
        let res2 = import_zip_mod(&loose, &mods).unwrap();
        assert_eq!(res2.folder_name, "LoosePack");
        assert_eq!(res2.files, 2);
        assert_eq!(
            fs::read(mods.join("LoosePack/addme.script")).unwrap(),
            b"script"
        );
        assert_eq!(list_entries(&mods), vec!["LoosePack", "MyMod"]);

        // Re-importing same name (even different case) fails and leaves mods/ unchanged.
        let dup = root.join("loosepack.zip");
        write_zip(&dup, &[("addme.script", b"other", None)]);
        assert!(import_zip_mod(&dup, &mods).is_err());
        assert_eq!(list_entries(&mods), vec!["LoosePack", "MyMod"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_zip_slip_absolute_and_windows_paths_leaving_nothing_behind() {
        let root = temp_root("zipslip");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();

        for (tag, bad_name) in [
            ("parent_posix", "../escape.txt"),
            ("parent_nested", "MyMod/../../escape.txt"),
            ("parent_win", r"MyMod\..\..\escape.txt"),
            ("abs_posix", "/etc/passwd"),
            ("abs_win", r"\Windows\System32\evil.dll"),
            ("drive_win", r"C:\evil.txt"),
            ("reserved_win", "MyMod/CON.txt"),
        ] {
            let zip_path = root.join(format!("{tag}.zip"));
            write_zip(&zip_path, &[(bad_name, b"evil", None)]);
            let err = import_zip_mod(&zip_path, &mods)
                .expect_err(&format!("must reject {tag}: {bad_name}"))
                .to_string();
            assert!(!err.is_empty(), "{tag}");
            assert!(
                list_entries(&mods).is_empty(),
                "{tag}: failed import left files behind: {:?}",
                list_entries(&mods)
            );
            assert!(
                !root.join("escape.txt").exists(),
                "{tag}: wrote outside mods/"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_symlinks_leaving_nothing_behind() {
        let root = temp_root("symlink");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let zip_path = root.join("link.zip");
        let file = File::create(&zip_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = FileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("ModLink/ok.txt", opts).unwrap();
        writer.write_all(b"ok").unwrap();
        writer
            .add_symlink("ModLink/bad_link", "/etc/passwd", opts)
            .unwrap();
        writer.finish().unwrap();

        let err = import_zip_mod(&zip_path, &mods).unwrap_err().to_string();
        assert!(err.contains("symlink"), "unexpected error: {err}");
        assert!(list_entries(&mods).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_archives_exceeding_file_count_limit_leaving_nothing_behind() {
        let root = temp_root("maxfiles");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let zip_path = root.join("many.zip");
        let file = File::create(&zip_path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = FileOptions::default().compression_method(CompressionMethod::Deflated);
        for i in 0..6 {
            writer.start_file(format!("Many/f{i}.txt"), opts).unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();

        let err = import_zip_mod_with_limits(
            &zip_path,
            &mods,
            ArchiveLimits {
                max_files: 5,
                max_bytes: 1024 * 1024,
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("exceeding the limit"), "{err}");
        assert!(list_entries(&mods).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_zip_bomb_exceeding_byte_limit_leaving_nothing_behind() {
        let root = temp_root("zipbomb");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let zip_path = root.join("bomb.zip");
        // Highly compressible 256 KiB of zeroes compresses to ~300 bytes in deflate.
        let payload = vec![0u8; 256 * 1024];
        write_zip(&zip_path, &[("Bomb/zeros.bin", &payload, None)]);

        let err = import_zip_mod_with_limits(
            &zip_path,
            &mods,
            ArchiveLimits {
                max_files: 100,
                max_bytes: 32 * 1024,
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("exceeds limit"), "{err}");
        assert!(list_entries(&mods).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_case_insensitive_file_collisions_for_cross_os_consistency() {
        let root = temp_root("case-collide");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let zip_path = root.join("collide.zip");
        write_zip(
            &zip_path,
            &[
                ("CaseMod/Data/All.lvl", b"one", None),
                ("CaseMod/data/all.lvl", b"two", None),
            ],
        );
        let err = import_zip_mod(&zip_path, &mods).unwrap_err().to_string();
        assert!(err.contains("colliding"), "{err}");
        assert!(list_entries(&mods).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_duplicate_names_and_folder_case_or_kind_clashes() {
        let root = temp_root("dup-names");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        for (tag, entries) in [
            (
                "exact_dup",
                vec![("Dup/a.txt", &b"one"[..]), ("Dup/a.txt", &b"two"[..])],
            ),
            (
                "folder_case",
                vec![("Dup/Data/x.lvl", &b"x"[..]), ("Dup/data/y.lvl", &b"y"[..])],
            ),
            (
                "file_then_dir",
                vec![("Dup/a", &b"file"[..]), ("Dup/A/b.txt", &b"b"[..])],
            ),
            (
                "dir_entry_then_file",
                vec![("Dup/a/", &b""[..]), ("Dup/a", &b"file"[..])],
            ),
        ] {
            let zip_path = root.join(format!("{tag}.zip"));
            let list: Vec<(&str, &[u8], Option<u32>)> =
                entries.iter().map(|&(n, d)| (n, d, None)).collect();
            write_zip(&zip_path, &list);
            let err = import_zip_mod(&zip_path, &mods).expect_err(tag).to_string();
            assert!(err.contains("colliding"), "{tag}: {err}");
            assert!(list_entries(&mods).is_empty(), "{tag}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn size_that_lies_in_the_headers_is_still_capped_while_unpacking() {
        let root = temp_root("liar");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let zip_path = root.join("liar.zip");
        write_zip(
            &zip_path,
            &[("Liar/zeros.bin", &vec![0u8; 256 * 1024][..], None)],
        );
        // Claim 1 byte unpacked in both the local and central headers.
        let mut bytes = fs::read(&zip_path).unwrap();
        let mut patched = 0;
        for i in 0..bytes.len() - 4 {
            let sig = &bytes[i..i + 4];
            let at = if sig == b"PK\x03\x04" {
                i + 22
            } else if sig == b"PK\x01\x02" {
                i + 24
            } else {
                continue;
            };
            bytes[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
            patched += 1;
        }
        assert_eq!(patched, 2);
        fs::write(&zip_path, &bytes).unwrap();

        let err = import_zip_mod_with_limits(
            &zip_path,
            &mods,
            ArchiveLimits {
                max_files: 100,
                max_bytes: 32 * 1024,
            },
        )
        .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("zip bomb"), "{msg}");
        assert!(list_entries(&mods).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn truncated_or_garbage_archives_fail_cleanly() {
        let root = temp_root("garbage");
        let mods = root.join("mods");
        fs::create_dir_all(&mods).unwrap();
        let good = root.join("good.zip");
        write_zip(&good, &[("Cut/a.bin", &vec![7u8; 4096][..], None)]);
        let bytes = fs::read(&good).unwrap();
        for cut in [0, 4, 30, bytes.len() / 2, bytes.len() - 1] {
            let bad = root.join(format!("cut{cut}.zip"));
            fs::write(&bad, &bytes[..cut]).unwrap();
            assert!(import_zip_mod(&bad, &mods).is_err(), "cut at {cut}");
            assert!(list_entries(&mods).is_empty(), "cut at {cut}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn controlled_import_reports_progress_and_cancel_leaves_nothing() {
        let root = temp_root("control");
        let mods = root.join("mods");
        let zip_path = root.join("Big.zip");
        let data = vec![7u8; 200_000];
        write_zip(
            &zip_path,
            &[("Big/a.lvl", &data, None), ("Big/b.lvl", &data, None)],
        );

        let control = ImportControl::default();
        control.cancel();
        let err = import_zip_mod_controlled(&zip_path, &mods, ArchiveLimits::default(), &control)
            .unwrap_err();
        assert!(format!("{err}").contains("cancelled"), "{err}");
        assert!(list_entries(&mods).is_empty());

        let control = ImportControl::default();
        let imported =
            import_zip_mod_controlled(&zip_path, &mods, ArchiveLimits::default(), &control)
                .unwrap();
        assert_eq!(imported.bytes, 400_000);
        assert_eq!(control.progress(), (400_000, 400_000));
        assert_eq!(list_entries(&mods), vec!["Big".to_owned()]);
        let _ = fs::remove_dir_all(&root);
    }
}
