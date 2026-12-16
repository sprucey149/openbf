//! HD pack textures stored as BC7.
//!
//! A replacement texture larger than its stock original (an HD pack) is
//! written to the game as BC7 sRGB KTX2: a quarter of the RGBA8 memory on
//! the GPU. Stock textures and same-size replacements stay RGBA8, so a game
//! without HD packs is unchanged. The game reads these files (render::bc).

use super::formats::{self, KTX_MAGIC};
use anyhow::{bail, Result};
use block_compression::{encode::compress_rgba8, BC7Settings, CompressionVariant};

/// Names the BC7 encoder and its settings. Change it whenever either
/// changes: cached copies and games built with another name are redone.
pub const ENCODER: &str = "block_compression 0.11 bc7 very_fast v1";

/// VK_FORMAT_BC7_SRGB_BLOCK.
pub const VK_BC7_SRGB: u32 = 146;
/// VK_FORMAT_R8G8B8A8_SRGB, the bake's format.
pub const VK_RGBA8_SRGB: u32 = 43;
/// Bytes in one 4x4 BC7 block.
pub const BLOCK_BYTES: usize = 16;

/// The basic data format descriptor of a BC7 sRGB texture: colour model
/// BC7, BT709 primaries, sRGB transfer, straight alpha, 4x4 blocks of 16
/// bytes, one 128-bit sample.
pub fn bc7_dfd() -> Vec<u8> {
    let mut d = Vec::with_capacity(44);
    d.extend(44u32.to_le_bytes()); // total size
    d.extend(0u32.to_le_bytes()); // vendor 0, basic descriptor
    d.extend(2u16.to_le_bytes()); // version 1.3
    d.extend(40u16.to_le_bytes()); // block size: 24 + one sample
    d.extend([134, 1, 2, 0]); // BC7, BT709, sRGB, straight alpha
    d.extend([3, 3, 0, 0]); // 4x4x1x1 texels
    d.extend([16, 0, 0, 0, 0, 0, 0, 0]); // bytes per plane
    d.extend(0u16.to_le_bytes()); // bit offset
    d.extend([127, 0]); // 128 bits, BC7 colour channel
    d.extend([0u8; 4]); // sample position
    d.extend(0u32.to_le_bytes()); // lower
    d.extend(u32::MAX.to_le_bytes()); // upper
    d
}

/// Bytes of one `w x h` BC7 level: whole blocks, rounded up.
pub fn level_bytes(w: u32, h: u32) -> u64 {
    w.div_ceil(4) as u64 * h.div_ceil(4) as u64 * BLOCK_BYTES as u64
}

fn u32_at(raw: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(raw.get(at..at + 4)?.try_into().ok()?))
}

/// vkFormat and top-level size from a KTX2 header.
fn header(raw: &[u8]) -> Option<(u32, u32, u32)> {
    if raw.get(..12)? != KTX_MAGIC {
        return None;
    }
    Some((u32_at(raw, 12)?, u32_at(raw, 20)?, u32_at(raw, 24)?))
}

/// Whether the launcher stores `replacement` as BC7 in place of `stock`:
/// an RGBA8 replacement whose top level is larger than the stock one, with
/// both sides whole blocks (the GPU takes BC only then).
pub fn wants_bc7(stock: &[u8], replacement: &[u8]) -> bool {
    match (header(stock), header(replacement)) {
        (Some((_, sw, _)), Some((fmt, w, h))) => {
            fmt == VK_RGBA8_SRGB && w > sw && w % 4 == 0 && h % 4 == 0
        }
        _ => false,
    }
}

/// One level as RGBA8, padded to whole blocks by repeating the last row
/// and column.
fn padded(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
    if (pw, ph) == (w, h) {
        return (rgba.to_vec(), w, h);
    }
    let mut out = Vec::with_capacity(pw as usize * ph as usize * 4);
    for y in 0..ph {
        let sy = y.min(h - 1) as usize;
        for x in 0..pw {
            let at = (sy * w as usize + x.min(w - 1) as usize) * 4;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    (out, pw, ph)
}

/// The encoder settings: opaque ones skip alpha (faster, alpha stays 255).
/// "Very fast" measured within 1 dB of "basic" on hard edges at about a
/// quarter of the time (1024x1024, one thread: 1.6 s against 5.9 s).
pub fn settings(opaque: bool) -> BC7Settings {
    if opaque {
        BC7Settings::opaque_very_fast()
    } else {
        BC7Settings::alpha_very_fast()
    }
}

/// Encode one RGBA8 level to BC7 blocks, block rows split across threads.
pub fn encode_level(rgba: &[u8], w: u32, h: u32, opaque: bool) -> Vec<u8> {
    let (src, pw, ph) = padded(rgba, w, h);
    let variant = CompressionVariant::BC7(settings(opaque));
    let rows = (ph / 4) as usize;
    let row_src = pw as usize * 4 * 4;
    let row_out = (pw / 4) as usize * BLOCK_BYTES;
    let mut out = vec![0u8; rows * row_out];
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(rows);
    let per = rows.div_ceil(threads.max(1));
    std::thread::scope(|s| {
        for (src, dst) in src.chunks(per * row_src).zip(out.chunks_mut(per * row_out)) {
            let strip = (src.len() / row_src) as u32 * 4;
            s.spawn(move || compress_rgba8(variant, src, dst, pw, strip, pw * 4));
        }
    });
    out
}

/// Re-encode a validated RGBA8 KTX2 as BC7 sRGB KTX2 with the same mip
/// chain, each level from the pack's own level.
pub fn encode_ktx2(raw: &[u8]) -> Result<Vec<u8>> {
    let tex = formats::ktx2(raw)?;
    if tex.bc7 {
        bail!("already BC7");
    }
    let (w, h) = tex.size;
    let levels = tex.alpha.len();
    let opaque = tex.alpha.iter().all(|a| a.iter().all(|&x| x == 255));
    let mut blocks = Vec::with_capacity(levels);
    for level in 0..levels {
        let at = 80 + level * 24;
        let off = u64::from_le_bytes(raw[at..at + 8].try_into()?) as usize;
        let len = u64::from_le_bytes(raw[at + 8..at + 16].try_into()?) as usize;
        let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
        blocks.push(encode_level(&raw[off..off + len], lw, lh, opaque));
    }
    Ok(write_ktx2(w, h, &blocks))
}

/// A BC7 sRGB KTX2: header, level index, descriptor, then the levels from
/// the smallest up, each at a multiple of 16 bytes.
pub fn write_ktx2(w: u32, h: u32, levels: &[Vec<u8>]) -> Vec<u8> {
    let dfd = bc7_dfd();
    let n = levels.len();
    let doff = 80 + 24 * n;
    let mut at = (doff + dfd.len()).next_multiple_of(BLOCK_BYTES);
    let mut offsets = vec![0usize; n];
    for i in (0..n).rev() {
        offsets[i] = at;
        at = (at + levels[i].len()).next_multiple_of(BLOCK_BYTES);
    }
    let mut out = Vec::with_capacity(at);
    out.extend_from_slice(KTX_MAGIC);
    for v in [VK_BC7_SRGB, 1, w, h, 0, 0, 1, n as u32, 0] {
        out.extend(v.to_le_bytes());
    }
    for v in [doff as u32, dfd.len() as u32, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    out.extend([0u8; 16]); // no supercompression global data
    for (off, data) in offsets.iter().zip(levels) {
        for v in [*off as u64, data.len() as u64, data.len() as u64] {
            out.extend(v.to_le_bytes());
        }
    }
    out.extend(&dfd);
    for i in (0..n).rev() {
        out.resize(offsets[i], 0);
        out.extend(&levels[i]);
    }
    out
}

/// Decode one BC7 level to RGBA8 (for alpha checks on rescan).
pub fn decode_level(blocks: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (pw, ph) = (w.div_ceil(4) * 4, h.div_ceil(4) * 4);
    let mut full = vec![0u8; pw as usize * ph as usize * 4];
    block_compression::decode::decompress_blocks_as_rgba8(
        CompressionVariant::BC7(BC7Settings::alpha_basic()),
        pw,
        ph,
        blocks,
        &mut full,
    );
    if (pw, ph) == (w, h) {
        return full;
    }
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        let at = y * pw as usize * 4;
        out.extend_from_slice(&full[at..at + w as usize * 4]);
    }
    out
}

#[cfg(test)]
mod tests;
