//! PNG read and write (the png crate) and a Lanczos-3 resizer for parity
//! frame scoring and worst.png sheet generation.

use anyhow::{bail, Context, Result};
use std::fs;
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

pub fn decode_png_rgb(path: &Path) -> Result<RgbImage> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    decode_png_rgb_bytes(&bytes).with_context(|| format!("decoding PNG {}", path.display()))
}

/// Any PNG as 8-bit RGB: palettes and low bit depths expand, 16-bit
/// samples keep their high byte, gray is copied to all three channels and
/// alpha is dropped (not blended).
pub fn decode_png_rgb_bytes(bytes: &[u8]) -> Result<RgbImage> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info()?;
    let size = reader.output_buffer_size().context("PNG frame too large")?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf)?;
    buf.truncate(info.buffer_size());
    let data = match info.color_type {
        png::ColorType::Rgb => buf,
        png::ColorType::Rgba => buf
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0]])
            .collect(),
        png::ColorType::Indexed => bail!("PNG palette was not expanded"),
    };
    Ok(RgbImage {
        width: info.width as usize,
        height: info.height as usize,
        data,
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

/// Write 8-bit RGB pixels as a PNG file.
pub fn write_rgb_png(path: &Path, width: usize, height: usize, rgb: &[u8]) -> Result<()> {
    let file = fs::File::create(path).with_context(|| format!("writing {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header()?;
    w.write_image_data(rgb)?;
    w.finish()?;
    Ok(())
}

pub fn encode_png_rgb(path: &Path, img: &RgbImage) -> Result<()> {
    write_rgb_png(path, img.width, img.height, &img.data)
}
