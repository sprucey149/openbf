//! The launcher's own logo, drawn by code, and the icon containers.
//!
//! The logo is our own geometry: a blue rounded tile with a thick white ring
//! that is broken open at the upper right, and an amber dot sitting in the
//! opening ("open" ring, the launcher's mark). It is drawn from signed
//! distances with one pixel of edge blending, using only add, multiply,
//! divide and square root on f64, so every OS gives the same bytes.
//!
//! The same file holds the container writers: PNG (through the png crate),
//! Windows .ico and macOS .icns, both holding PNG entries, and a box filter
//! for scaling a rendered square down by whole factors. The launcher's build
//! script includes this file to embed the .ico in OpenBF.exe, and the
//! launcher uses it at run time for its window icon and the game's helmet.

/// Tile colour (the launcher's accent blue).
const TILE: [f64; 3] = [37.0, 99.0, 235.0];
/// Ring colour.
const RING: [f64; 3] = [255.0, 255.0, 255.0];
/// Dot colour (amber).
const DOT: [f64; 3] = [251.0, 191.0, 36.0];

/// Tile inset from the square's edge and its corner radius (unit square).
const TILE_MARGIN: f64 = 0.03;
const TILE_RADIUS: f64 = 0.22;
/// Ring middle radius and stroke width.
const RING_MID: f64 = 0.215;
const RING_WIDTH: f64 = 0.13;
/// The opening runs from 20 to 70 degrees above the +x axis (y up).
const SIN20: f64 = 0.342_020_143_325_668_7;
const COS20: f64 = 0.939_692_620_785_908_4;
/// Dot centre: 0.30 from the middle along 45 degrees, and its radius.
const DOT_OFFSET: f64 = 0.212_132_034_355_964_26; // 0.30 * sqrt(0.5)
const DOT_RADIUS: f64 = 0.075;

fn length(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

/// Signed distance to the rounded tile (negative inside).
fn tile_sd(x: f64, y: f64) -> f64 {
    let half = 0.5 - TILE_MARGIN - TILE_RADIUS;
    let qx = (x - 0.5).abs() - half;
    let qy = (y - 0.5).abs() - half;
    length(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - TILE_RADIUS
}

/// Signed distance to the open ring.
fn ring_sd(x: f64, y: f64) -> f64 {
    let u = x - 0.5;
    let v = 0.5 - y;
    let band = (length(u, v) - RING_MID).abs() - RING_WIDTH * 0.5;
    // The opening is the wedge between the 20 and 70 degree rays: inside when
    // the point is left of the first ray and right of the second.
    let left_of_20 = -u * SIN20 + v * COS20;
    let right_of_70 = u * COS20 - v * SIN20;
    let wedge = (-left_of_20).max(-right_of_70);
    band.max(-wedge)
}

/// Signed distance to the dot.
fn dot_sd(x: f64, y: f64) -> f64 {
    length(x - (0.5 + DOT_OFFSET), y - (0.5 - DOT_OFFSET)) - DOT_RADIUS
}

/// Coverage of a pixel by a shape, from its distance in pixels.
fn coverage(sd: f64, size: f64) -> f64 {
    (0.5 - sd * size).clamp(0.0, 1.0)
}

fn byte(v: f64) -> u8 {
    (v + 0.5).floor().clamp(0.0, 255.0) as u8
}

/// The logo as straight-alpha RGBA8, `size` by `size`.
pub fn logo_rgba(size: u32) -> Vec<u8> {
    let n = size as usize;
    let s = size as f64;
    let mut out = vec![0u8; n * n * 4];
    for py in 0..n {
        for px in 0..n {
            let x = (px as f64 + 0.5) / s;
            let y = (py as f64 + 0.5) / s;
            let alpha = coverage(tile_sd(x, y), s);
            if alpha <= 0.0 {
                continue;
            }
            let mut c = TILE;
            for (colour, a) in [
                (RING, coverage(ring_sd(x, y), s)),
                (DOT, coverage(dot_sd(x, y), s)),
            ] {
                for k in 0..3 {
                    c[k] += (colour[k] - c[k]) * a;
                }
            }
            let i = (py * n + px) * 4;
            out[i] = byte(c[0]);
            out[i + 1] = byte(c[1]);
            out[i + 2] = byte(c[2]);
            out[i + 3] = byte(alpha * 255.0);
        }
    }
    out
}

/// Scale a square RGBA8 image down by a whole `factor`, averaging with
/// alpha weights so transparent pixels lend no colour.
pub fn box_down(rgba: &[u8], size: u32, factor: u32) -> Vec<u8> {
    let (n, f) = (size as usize, factor.max(1) as usize);
    let m = n / f;
    let mut out = vec![0u8; m * m * 4];
    for oy in 0..m {
        for ox in 0..m {
            let (mut sa, mut sc) = (0u64, [0u64; 3]);
            for y in oy * f..oy * f + f {
                for x in ox * f..ox * f + f {
                    let i = (y * n + x) * 4;
                    let a = u64::from(rgba[i + 3]);
                    sa += a;
                    for k in 0..3 {
                        sc[k] += u64::from(rgba[i + k]) * a;
                    }
                }
            }
            let o = (oy * m + ox) * 4;
            let cells = (f * f) as u64;
            out[o + 3] = ((sa + cells / 2) / cells) as u8;
            for k in 0..3 {
                if let Some(v) = (sc[k] + sa / 2).checked_div(sa) {
                    out[o + k] = v as u8;
                }
            }
        }
    }
    out
}

/// Encode RGBA8 as a PNG file.
pub fn encode_png(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut bytes, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("png header");
        w.write_image_data(rgba).expect("png data");
    }
    bytes
}

/// Decode a square RGBA8 PNG; None for anything else.
pub fn decode_square_rgba(bytes: &[u8]) -> Option<(Vec<u8>, u32)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let ok = info.width == info.height
        && info.color_type == png::ColorType::Rgba
        && info.bit_depth == png::BitDepth::Eight;
    buf.truncate(info.buffer_size());
    ok.then_some((buf, info.width))
}

/// A Windows .ico holding one PNG entry per (size, png) pair.
pub fn ico(entries: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for (size, png) in entries {
        // 256 is written as 0 in the one-byte width and height.
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in entries {
        out.extend_from_slice(png);
    }
    out
}

/// The .icns entry types and the pixel size each holds (PNG in every one,
/// which macOS 10.7 and later reads).
pub const ICNS_TYPES: [(&[u8; 4], u32); 11] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic13", 256),
    (b"ic14", 512),
];

/// A macOS .icns from (type, png) pairs.
pub fn icns(entries: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let total: usize = 8 + entries.iter().map(|(_, p)| 8 + p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&(total as u32).to_be_bytes());
    for (kind, png) in entries {
        out.extend_from_slice(*kind);
        out.extend_from_slice(&((8 + png.len()) as u32).to_be_bytes());
        out.extend_from_slice(png);
    }
    out
}

/// Sizes in the launcher's .ico.
pub const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The launcher logo as a Windows .ico.
pub fn logo_ico() -> Vec<u8> {
    let entries: Vec<(u32, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&s| (s, encode_png(&logo_rgba(s), s)))
        .collect();
    ico(&entries)
}

/// The launcher logo as a macOS .icns.
pub fn logo_icns() -> Vec<u8> {
    let entries: Vec<(&[u8; 4], Vec<u8>)> = ICNS_TYPES
        .iter()
        .map(|&(kind, s)| (kind, encode_png(&logo_rgba(s), s)))
        .collect();
    icns(&entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn pixel(rgba: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    }

    #[test]
    fn logo_pixels_are_pinned() {
        // Pinned so any change to the drawing is deliberate.
        assert_eq!(
            hex(&logo_rgba(64)),
            "74122f81860179cefe1192b5dab0a7a0b848a92a27f9f54a1d530349407095b5"
        );
        assert_eq!(
            hex(&logo_rgba(256)),
            "1784d790cf1c9763fc94d97195e54d661d5d296c0c979cd952d7969d978c96fb"
        );
    }

    #[test]
    fn logo_draws_tile_ring_opening_and_dot() {
        let s = 256;
        let img = logo_rgba(s);
        // Corner is outside the rounded tile.
        assert_eq!(pixel(&img, s, 0, 0)[3], 0);
        // Centre is the tile colour (inside the ring's hole).
        assert_eq!(pixel(&img, s, 128, 128), [37, 99, 235, 255]);
        // Left of centre on the ring is white.
        let ring_x = (128.0 - RING_MID * 256.0) as u32;
        assert_eq!(pixel(&img, s, ring_x, 128), [255, 255, 255, 255]);
        // On the ring at 45 degrees is the opening: tile blue, not white.
        let d = (RING_MID * 256.0 * 0.5f64.sqrt()) as u32;
        let open = pixel(&img, s, 128 + d - 6, 128 - d + 6);
        assert_eq!(open, [37, 99, 235, 255]);
        // Dot centre is amber.
        let dc = (DOT_OFFSET * 256.0) as u32;
        assert_eq!(pixel(&img, s, 128 + dc, 128 - dc), [251, 191, 36, 255]);
    }

    #[test]
    fn box_down_weights_by_alpha() {
        // One opaque red pixel and three clear black ones: red at quarter alpha.
        let mut img = vec![0u8; 2 * 2 * 4];
        img[..4].copy_from_slice(&[255, 0, 0, 255]);
        assert_eq!(box_down(&img, 2, 2), vec![255, 0, 0, 64]);
        assert_eq!(box_down(&logo_rgba(64), 64, 4).len(), 16 * 16 * 4);
    }

    #[test]
    fn png_round_trips() {
        let img = logo_rgba(32);
        let (back, size) = decode_square_rgba(&encode_png(&img, 32)).unwrap();
        assert_eq!((back, size), (img, 32));
    }

    #[test]
    fn ico_structure_lists_every_size_with_png_entries() {
        let data = logo_ico();
        assert_eq!(&data[..4], &[0, 0, 1, 0]);
        let count = u16::from_le_bytes([data[4], data[5]]) as usize;
        assert_eq!(count, ICO_SIZES.len());
        let mut end = 6 + 16 * count;
        for (k, &size) in ICO_SIZES.iter().enumerate() {
            let e = &data[6 + 16 * k..6 + 16 * (k + 1)];
            let side = if size == 256 { 0 } else { size as u8 };
            assert_eq!((e[0], e[1]), (side, side));
            assert_eq!(u16::from_le_bytes([e[6], e[7]]), 32);
            let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            assert_eq!(off, end);
            let (_, got) = decode_square_rgba(&data[off..off + len]).unwrap();
            assert_eq!(got, size);
            end = off + len;
        }
        assert_eq!(end, data.len());
    }

    #[test]
    fn icns_structure_has_each_type_with_its_size() {
        let data = logo_icns();
        assert_eq!(&data[..4], b"icns");
        let total = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
        assert_eq!(total, data.len());
        let mut at = 8;
        for (kind, size) in ICNS_TYPES {
            assert_eq!(&data[at..at + 4], kind);
            let len = u32::from_be_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]])
                as usize;
            let (_, got) = decode_square_rgba(&data[at + 8..at + len]).unwrap();
            assert_eq!(got, size, "{}", String::from_utf8_lossy(kind));
            at += len;
        }
        assert_eq!(at, data.len());
    }
}
