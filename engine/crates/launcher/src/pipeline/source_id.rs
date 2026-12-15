//! Cheap content identities for the player's game files, for the bake unit keys.
//!
//! A disc image is several GB, so hashing it whole on every setup costs more
//! than some of the bakes it would save. The identity is its size, its
//! modification time and a digest of 16 blocks of 64 KiB spread over the file
//! (about 1 MB read). A folder (a PC install's LVL tree, a DLC folder) is every
//! file's relative path, size and modification time. The path of the image or
//! folder is left out: moving the files does not make them different.
//!
//! What this misses: a file rewritten in place to the same size with its old
//! modification time put back, and differing only outside the sampled blocks.
//! Nothing in setup does that; a player who replaces a file gets a new time.

use super::scan::GameSource;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Sampled blocks per file.
const SAMPLES: u64 = 16;
/// Bytes per sampled block.
const BLOCK: u64 = 64 << 10;

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Length-prefixed parts into one SHA-256.
pub(crate) fn digest_parts<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part);
    }
    hex(&h.finalize())
}

fn mtime_ns(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// Size, time and sampled content of one file; "missing" when it cannot be read.
pub fn file_id(path: &Path) -> String {
    file_id_inner(path).unwrap_or_else(|_| "missing".to_owned())
}

fn file_id_inner(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let meta = f.metadata()?;
    let len = meta.len();
    let mut h = Sha256::new();
    h.update(len.to_le_bytes());
    h.update(mtime_ns(&meta).to_le_bytes());
    let mut buf = vec![0u8; BLOCK as usize];
    if len <= SAMPLES * BLOCK {
        std::io::copy(&mut f, &mut h)?;
    } else {
        let span = len - BLOCK;
        for i in 0..SAMPLES {
            f.seek(SeekFrom::Start(span * i / (SAMPLES - 1)))?;
            f.read_exact(&mut buf)?;
            h.update(&buf);
        }
    }
    Ok(format!("{len}:{}", hex(&h.finalize())))
}

/// Every file under `root` by relative path, size and time; a file `root` is
/// [`file_id`]; "missing" for neither.
pub fn tree_id(root: &Path) -> String {
    if root.is_file() {
        return file_id(root);
    }
    if !root.is_dir() {
        return "missing".to_owned();
    }
    let mut rows = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            rows.push(format!("unreadable {}", rel(root, &dir)));
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(path);
            } else {
                rows.push(format!(
                    "{} {} {}",
                    rel(root, &path),
                    meta.len(),
                    mtime_ns(&meta)
                ));
            }
        }
    }
    rows.sort();
    digest_parts(rows.iter().map(String::as_bytes))
}

fn rel(root: &Path, path: &Path) -> String {
    let r = path.strip_prefix(root).unwrap_or(path);
    r.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The identity of one chosen copy of a game: its kind and its files.
pub fn source_id(source: &GameSource) -> String {
    match source {
        GameSource::Ps2Iso(iso) => format!("ps2-iso {}", file_id(iso)),
        GameSource::XboxIso(iso) => format!("xbox-iso {}", file_id(iso)),
        GameSource::PcLvlDir(dir) => format!("pc-lvl {}", tree_id(dir)),
    }
}

/// `ffmpeg -version` and, when it is a file path, its [`file_id`].
pub fn ffmpeg_id(ffmpeg: &Path) -> String {
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.arg("-version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::hide_console(&mut cmd);
    let version = cmd
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let file = if ffmpeg.is_file() {
        file_id(ffmpeg)
    } else {
        String::new()
    };
    digest_parts([version.as_bytes(), file.as_bytes()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("openbf_srcid_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn file_id_sees_size_and_sampled_bytes_but_not_the_path() {
        let dir = scratch("file");
        let a = dir.join("a.iso");
        let big: Vec<u8> = (0..(3 << 20)).map(|i| (i % 251) as u8).collect();
        std::fs::write(&a, &big).unwrap();
        let id = file_id(&a);
        assert_eq!(id, file_id(&a));
        // Same bytes and time under another name: same identity.
        let b = dir.join("b.iso");
        std::fs::rename(&a, &b).unwrap();
        assert_eq!(id, file_id(&b));
        // A changed first block (always sampled), time put back: still seen.
        let meta = std::fs::metadata(&b).unwrap();
        let mut changed = big.clone();
        changed[10] ^= 0xff;
        std::fs::write(&b, &changed).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&b)
            .unwrap()
            .set_modified(meta.modified().unwrap())
            .unwrap();
        assert_ne!(id, file_id(&b));
        assert_eq!(file_id(&dir.join("none")), "missing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tree_id_follows_names_and_sizes() {
        let dir = scratch("tree");
        std::fs::create_dir_all(dir.join("SIDE")).unwrap();
        std::fs::write(dir.join("SIDE/REP.LVL"), b"ucfb").unwrap();
        let one = tree_id(&dir);
        assert_eq!(one, tree_id(&dir));
        std::fs::write(dir.join("SIDE/REP.LVL"), b"ucfb2").unwrap();
        let two = tree_id(&dir);
        assert_ne!(one, two);
        std::fs::write(dir.join("CORE.LVL"), b"x").unwrap();
        assert_ne!(two, tree_id(&dir));
        assert_eq!(tree_id(&dir.join("none")), "missing");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
