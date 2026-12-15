//! Checks on the finished bake, before anything is packed (ported from
//! pack.py's missing_music and missing_shadows).
//!
//! - Every music stream a stream index names has its retail body, and every
//!   restored take it names is a FLAC of the recorded size, rate and length.
//! - The BF1 sides carry vehicle shadows: a side with vehicles and no shadow
//!   at all is a bake from before them.

use anyhow::{bail, Result};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The fields of a stream index (`streams.ron`, `global.ron`) the check reads.
#[derive(Deserialize)]
struct Index {
    #[serde(default)]
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    name_hash: u32,
    source: String,
    data_offset: u64,
    baked: bool,
    #[serde(default)]
    segments: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    id: u32,
    #[serde(default)]
    frequency: u32,
    #[serde(default)]
    offset: u64,
    #[serde(default)]
    frames: u64,
    #[serde(default)]
    restored_bytes: u64,
}

/// Fail when the bake at `baked` misses music or (with BF1) vehicle shadows.
pub fn check(baked: &Path, has_bf1: bool) -> Result<()> {
    let left = missing_music(baked)?;
    if let Some(first) = left.first() {
        bail!(
            "{} music files missing or incomplete after the bake, e.g. {}",
            left.len(),
            first.display()
        );
    }
    if has_bf1 {
        if let Some(first) = missing_shadows(baked).first() {
            bail!(
                "the BF1 sides were baked without vehicle shadows, e.g. {}",
                first.display()
            );
        }
    }
    Ok(())
}

/// Folders one level below `dir`.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

/// The stream indexes of a bake: each folder's sounds/streams/streams.ron,
/// its shell's, and audio/global_*/global.ron.
fn indexes(baked: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in subdirs(baked) {
        out.push(dir.join("sounds/streams/streams.ron"));
        out.push(dir.join("shell/sounds/streams/streams.ron"));
    }
    for dir in subdirs(&baked.join("audio")) {
        let global = dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("global_"));
        if global {
            out.push(dir.join("global.ron"));
        }
    }
    out.retain(|p| p.is_file());
    out
}

/// Retail music bodies and restored takes the indexes name but the bake
/// lacks or wrote wrong.
pub fn missing_music(baked: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for idx in indexes(baked) {
        let text = std::fs::read_to_string(&idx)?;
        let index: Index = match ron::from_str(&text) {
            Ok(index) => index,
            Err(e) => bail!("{}: {e}", idx.display()),
        };
        let dir = idx.parent().unwrap();
        for s in index.streams.iter().filter(|s| !s.baked) {
            let body = dir.join(manifest_music_body(&s.source, s.data_offset));
            if !body.is_file() {
                out.push(body);
            }
            for seg in s.segments.iter().filter(|g| g.restored_bytes > 0) {
                let take = dir.join(manifest_restored_take(
                    &s.source,
                    s.data_offset,
                    s.name_hash,
                    seg.id,
                    seg.offset,
                ));
                if !flac_matches(&take, seg.frequency, seg.frames, seg.restored_bytes) {
                    out.push(take);
                }
            }
        }
    }
    Ok(out)
}

/// manifest::music_body (the launcher does not link the manifest crate).
fn manifest_music_body(source: &str, data_offset: u64) -> String {
    let stem = source.rsplit_once('.').map_or(source, |(s, _)| s);
    format!("music/{}_{data_offset:x}.bin", stem.to_ascii_lowercase())
}

/// manifest::restored_music_take.
fn manifest_restored_take(
    source: &str,
    data_offset: u64,
    stream: u32,
    segment: u32,
    offset: u64,
) -> String {
    let stem = source.rsplit_once('.').map_or(source, |(s, _)| s);
    format!(
        "music_restored/{}_{data_offset:x}/{stream:08x}_{segment:08x}_{offset:x}.flac",
        stem.to_ascii_lowercase()
    )
}

/// A FLAC of `size` bytes whose STREAMINFO says `rate` Hz, stereo, 16 bit
/// and `frames` samples, as the audio bake writes it.
pub fn flac_matches(path: &Path, rate: u32, frames: u64, size: u64) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    if file.metadata().map(|m| m.len()).ok() != Some(size) {
        return false;
    }
    let mut h = [0u8; 43];
    if file.read_exact(&mut h).is_err() {
        return false;
    }
    if &h[..4] != b"fLaC" || h[4] & 0x7f != 0 || h[5..8] != [0, 0, 0x22] {
        return false;
    }
    let layout = u64::from_be_bytes(h[18..26].try_into().unwrap());
    (
        layout >> 44,
        (layout >> 41) & 7,
        (layout >> 36) & 31,
        layout & ((1 << 36) - 1),
    ) == (u64::from(rate), 1, 15, frames)
}

/// BF1 sides with vehicles and not one shadow, which means a bake from
/// before the shadows. Empty when no side is baked.
pub fn missing_shadows(baked: &Path) -> Vec<PathBuf> {
    let sides: Vec<PathBuf> = subdirs(&baked.join("side_bf1/vehicles"))
        .into_iter()
        .map(|d| d.join("vehicles.ron"))
        .filter(|p| p.is_file())
        .collect();
    let any_shadow = subdirs(&baked.join("side_bf1/vehicles")).iter().any(|d| {
        std::fs::read_dir(d.join("shadows"))
            .into_iter()
            .flatten()
            .flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "ron"))
    });
    if any_shadow {
        Vec::new()
    } else {
        sides
    }
}

#[cfg(test)]
#[path = "bake_checks_tests.rs"]
mod tests;
