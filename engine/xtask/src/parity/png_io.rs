//! Pure-Rust PNG decoder/encoder (using flate2) and Lanczos-3 resizer for
//! parity frame scoring and worst.png sheet generation.

use anyhow::{bail, Context, Result};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct RgbImage {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl RgbImage {
    pub fn new(width: usize, height: usize, fill: [u8; 3]) -> Self {
        let mut data = vec![0u8; width * height * 3];
        for px in data.as_chunks_mut::<3>().0 {
            *px = fill;
        }
        Self {
            width,
            height,
            data,
        }
    }

    pub fn paste(&mut self, src: &RgbImage, ox: usize, oy: usize) {
        for y in 0..src.height {
            if oy + y >= self.height {
                break;
            }
            for x in 0..src.width {
                if ox + x >= self.width {
                    break;
                }
                let si = (y * src.width + x) * 3;
                let di = ((oy + y) * self.width + (ox + x)) * 3;
                self.data[di..di + 3].copy_from_slice(&src.data[si..si + 3]);
            }
        }
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let a = a as i32;
    let b = b as i32;
    let c = c as i32;
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

pub fn decode_png_rgb(path: &Path) -> Result<RgbImage> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    decode_png_rgb_bytes(&bytes).with_context(|| format!("decoding PNG {}", path.display()))
}

pub fn decode_png_rgb_bytes(bytes: &[u8]) -> Result<RgbImage> {
    const SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 8 || &bytes[..8] != SIG {
        bail!("invalid PNG signature");
    }
    let mut pos = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut interlace = 0u8;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut idat: Vec<u8> = Vec::new();

    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start + len;
        if data_end + 4 > bytes.len() {
            bail!("truncated PNG chunk");
        }
        let chunk = &bytes[data_start..data_end];
        match kind {
            b"IHDR" => {
                if chunk.len() < 13 {
                    bail!("short IHDR");
                }
                width = u32::from_be_bytes(chunk[0..4].try_into().unwrap()) as usize;
                height = u32::from_be_bytes(chunk[4..8].try_into().unwrap()) as usize;
                bit_depth = chunk[8];
                color_type = chunk[9];
                interlace = chunk[12];
            }
            b"PLTE" => {
                for rgb in chunk.as_chunks::<3>().0 {
                    palette.push(*rgb);
                }
            }
            b"IDAT" => idat.extend_from_slice(chunk),
            b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }

    if width == 0 || height == 0 {
        bail!("missing IHDR");
    }
    if bit_depth != 8 || interlace != 0 {
        bail!("unsupported PNG format: bit_depth={bit_depth}, interlace={interlace}");
    }
    let bpp = match color_type {
        0 => 1usize, // grayscale
        2 => 3usize, // RGB
        3 => 1usize, // indexed
        4 => 2usize, // gray + alpha
        6 => 4usize, // RGBA
        _ => bail!("unsupported PNG color type {color_type}"),
    };

    let stride = width * bpp;
    let mut dec = ZlibDecoder::new(idat.as_slice());
    let mut raw = Vec::with_capacity(height * (1 + stride));
    dec.read_to_end(&mut raw).context("inflating PNG IDAT")?;
    if raw.len() < height * (1 + stride) {
        bail!("short PNG scanline data");
    }

    let mut prev = vec![0u8; stride];
    let mut cur = vec![0u8; stride];
    let mut out = Vec::with_capacity(width * height * 3);

    for y in 0..height {
        let row_off = y * (1 + stride);
        let filter = raw[row_off];
        let src = &raw[row_off + 1..row_off + 1 + stride];
        match filter {
            0 => cur.copy_from_slice(src),
            1 => {
                for i in 0..stride {
                    let a = if i >= bpp { cur[i - bpp] } else { 0 };
                    cur[i] = src[i].wrapping_add(a);
                }
            }
            2 => {
                for i in 0..stride {
                    cur[i] = src[i].wrapping_add(prev[i]);
                }
            }
            3 => {
                for i in 0..stride {
                    let a = if i >= bpp { cur[i - bpp] as u16 } else { 0 };
                    let b = prev[i] as u16;
                    cur[i] = src[i].wrapping_add(((a + b) / 2) as u8);
                }
            }
            4 => {
                for i in 0..stride {
                    let a = if i >= bpp { cur[i - bpp] } else { 0 };
                    let b = prev[i];
                    let c = if i >= bpp { prev[i - bpp] } else { 0 };
                    cur[i] = src[i].wrapping_add(paeth(a, b, c));
                }
            }
            _ => bail!("unknown PNG filter type {filter}"),
        }

        match color_type {
            0 => {
                for &g in &cur {
                    out.extend_from_slice(&[g, g, g]);
                }
            }
            2 => out.extend_from_slice(&cur),
            3 => {
                for &idx in &cur {
                    let rgb = palette.get(idx as usize).copied().unwrap_or([0, 0, 0]);
                    out.extend_from_slice(&rgb);
                }
            }
            4 => {
                for ga in cur.as_chunks::<2>().0 {
                    out.extend_from_slice(&[ga[0], ga[0], ga[0]]);
                }
            }
            6 => {
                for rgba in cur.as_chunks::<4>().0 {
                    out.extend_from_slice(&rgba[..3]);
                }
            }
            _ => unreachable!(),
        }
        std::mem::swap(&mut prev, &mut cur);
    }

    Ok(RgbImage {
        width,
        height,
        data: out,
    })
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

fn lanczos3(x: f64) -> f64 {
    let ax = x.abs();
    if ax < 3.0 {
        sinc(ax) * sinc(ax / 3.0)
    } else {
        0.0
    }
}

struct TapRow {
    start: usize,
    weights: Vec<f64>,
}

fn build_taps(src_len: usize, dst_len: usize) -> Vec<TapRow> {
    let scale = src_len as f64 / dst_len as f64;
    let filter_scale = scale.max(1.0);
    let support = 3.0 * filter_scale;
    let inv_scale = 1.0 / filter_scale;
    let mut rows = Vec::with_capacity(dst_len);
    for i in 0..dst_len {
        let center = (i as f64 + 0.5) * scale;
        let xmin = ((center - support + 0.5).floor() as isize).max(0) as usize;
        let xmax = ((center + support + 0.5).floor() as isize).min(src_len as isize) as usize;
        let mut weights = Vec::with_capacity(xmax.saturating_sub(xmin));
        let mut sum = 0.0;
        for j in xmin..xmax {
            let w = lanczos3(((j as f64 + 0.5) - center) * inv_scale);
            weights.push(w);
            sum += w;
        }
        if sum != 0.0 {
            for w in &mut weights {
                *w /= sum;
            }
        }
        rows.push(TapRow {
            start: xmin,
            weights,
        });
    }
    rows
}

/// Separable Lanczos-3 resize matching Pillow's Image.LANCZOS.
pub fn resize_lanczos(src: &RgbImage, dst_w: usize, dst_h: usize) -> RgbImage {
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    let x_taps = build_taps(src.width, dst_w);
    let y_taps = build_taps(src.height, dst_h);

    let mut tmp = vec![0.0f64; src.height * dst_w * 3];
    for y in 0..src.height {
        let row_src = &src.data[y * src.width * 3..(y + 1) * src.width * 3];
        let row_dst = &mut tmp[y * dst_w * 3..(y + 1) * dst_w * 3];
        for (x, tap) in x_taps.iter().enumerate() {
            let mut r = 0.0;
            let mut g = 0.0;
            let mut b = 0.0;
            for (k, &w) in tap.weights.iter().enumerate() {
                let idx = (tap.start + k) * 3;
                r += row_src[idx] as f64 * w;
                g += row_src[idx + 1] as f64 * w;
                b += row_src[idx + 2] as f64 * w;
            }
            let out_idx = x * 3;
            row_dst[out_idx] = r;
            row_dst[out_idx + 1] = g;
            row_dst[out_idx + 2] = b;
        }
    }

    let mut out = vec![0u8; dst_w * dst_h * 3];
    for (y, tap) in y_taps.iter().enumerate() {
        for x in 0..dst_w {
            let mut r = 0.0;
            let mut g = 0.0;
            let mut b = 0.0;
            for (k, &w) in tap.weights.iter().enumerate() {
                let idx = ((tap.start + k) * dst_w + x) * 3;
                r += tmp[idx] * w;
                g += tmp[idx + 1] * w;
                b += tmp[idx + 2] * w;
            }
            let out_idx = (y * dst_w + x) * 3;
            out[out_idx] = r.round().clamp(0.0, 255.0) as u8;
            out[out_idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            out[out_idx + 2] = b.round().clamp(0.0, 255.0) as u8;
        }
    }

    RgbImage {
        width: dst_w,
        height: dst_h,
        data: out,
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

pub fn encode_png_rgb(path: &Path, img: &RgbImage) -> Result<()> {
    let mut raw = Vec::with_capacity(img.height * (1 + img.width * 3));
    for y in 0..img.height {
        raw.push(0);
        let start = y * img.width * 3;
        raw.extend_from_slice(&img.data[start..start + img.width * 3]);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&raw)?;
    let idat = enc.finish()?;

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(img.width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(img.height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    png_chunk(&mut png, b"IHDR", &ihdr);
    png_chunk(&mut png, b"IDAT", &idat);
    png_chunk(&mut png, b"IEND", &[]);
    fs::write(path, png).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}
