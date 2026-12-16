//! The launcher's own logo, drawn by code, and the icon containers.
//!
//! The logo is our own art: a light armor plate shaped like a shield, a
//! helmet-blue crest band across its top with OPEN cut in white, a blue
//! chevron and a dark BF in the middle. The letters follow the style of the
//! game's menu font but are our own shapes, never traced. The source of
//! truth is branding/launcher-logo.svg; the path data below is copied from
//! it word for word, and a test keeps the two equal. It is drawn by
//! logo_raster.rs with f64 add, multiply, divide and square root only, so
//! every OS gives the same bytes.
//!
//! The same file holds the container writers: PNG (through the png crate),
//! Windows .ico and macOS .icns, both holding PNG entries, and a box filter
//! for scaling a rendered square down by whole factors. The launcher's build
//! script includes this file to embed the .ico in OpenBF.exe, and the
//! launcher uses it at run time for its window icon and the game's helmet.

use super::logo_raster::{circle, coverage, parse_path, stroke, Join, Pt};

/// The shield plate (also the clip for the band).
const SHIELD: &str =
    "M48 28 Q128 12 208 28 L232 52 L232 144 Q232 198 128 246 Q24 198 24 144 L24 52 Z";
/// The blue crest band and its dark lower edge.
const BAND: &str = "M0 0 H256 V96 Q128 60 0 96 Z";
const BAND_EDGE: &str = "M0 96 Q128 60 256 96";
/// The inset armor seam.
const SEAM: &str = "M38 102 Q128 66 218 102 L218 142 Q218 186 128 228 Q38 186 38 142 Z";
/// The blue chevron.
const CHEVRON: &str = "M80 168 L128 194 L176 168 V186 L128 212 L80 186 Z";
/// OPEN, one subpath per letter part.
const OPEN: &str = concat!(
    "M73.39 35.5 H88.56 C91.3 35.5 93.52 37.72 93.52 40.45 V63.55 C93.52 66.28 91.3 68.5 88.56 68.5 H73.39 C70.65 68.5 68.44 66.28 68.44 63.55 V40.45 C68.44 37.72 70.65 35.5 73.39 35.5 Z",
    " M76.02 41.77 C75.3 41.77 74.7 42.36 74.7 43.09 V60.91 C74.7 61.64 75.3 62.23 76.02 62.23 H85.93 C86.65 62.23 87.25 61.64 87.25 60.91 V43.09 C87.25 42.36 86.65 41.77 85.93 41.77 H76.02 Z",
    " M101.44 35.5 H107.7 V65.36 C107.7 67.1 106.3 68.5 104.57 68.5 H104.57 C102.84 68.5 101.44 67.1 101.44 65.36 V35.5 Z",
    " M101.44 35.5 H121.23 C123.97 35.5 126.19 37.72 126.19 40.45 V49.03 C126.19 51.76 123.97 53.98 121.23 53.98 H101.44 V35.5 Z",
    " M107.7 41.77 V47.71 H118.59 C119.32 47.71 119.91 47.12 119.91 46.39 V43.09 C119.91 42.36 119.32 41.77 118.59 41.77 H107.7 Z",
    " M136.09 35.5 H140.38 V68.5 H136.09 C134.99 68.5 134.11 67.61 134.11 66.52 V37.48 C134.11 36.39 134.99 35.5 136.09 35.5 Z",
    " M136.09 35.5 H151.43 C153.16 35.5 154.57 36.9 154.57 38.63 V38.64 C154.57 40.37 153.16 41.77 151.43 41.77 H134.11 V37.48 C134.11 36.39 134.99 35.5 136.09 35.5 Z",
    " M134.11 47.55 H147.34 C149.07 47.55 150.47 48.95 150.47 50.68 V50.68 C150.47 52.41 149.07 53.82 147.34 53.82 H134.11 V47.55 Z",
    " M134.11 62.23 H154.57 V65.36 C154.57 67.1 153.16 68.5 151.43 68.5 H136.09 C134.99 68.5 134.11 67.61 134.11 66.52 V62.23 Z",
    " M164.47 35.5 H168.76 V65.36 C168.76 67.1 167.35 68.5 165.62 68.5 H165.62 C163.89 68.5 162.49 67.1 162.49 65.36 V37.48 C162.49 36.39 163.37 35.5 164.47 35.5 Z",
    " M184.43 35.5 H184.43 C186.16 35.5 187.57 36.9 187.57 38.63 V66.52 C187.57 67.61 186.68 68.5 185.59 68.5 H181.3 V38.63 C181.3 36.9 182.7 35.5 184.43 35.5 Z",
    " M162.49 35.5 L169.34 35.5 L187.57 68.5 L180.71 68.5 Z",
);
/// BF, before its scale about (128, 127).
const BF: &str = concat!(
    "M81.52 99 H113.44 C118.08 99 121.84 102.76 121.84 107.4 V123.08 C121.84 127.72 118.08 131.48 113.44 131.48 H81.52 V99 Z",
    " M81.52 121.4 H115.68 C120.32 121.4 124.08 125.16 124.08 129.8 V146.6 C124.08 151.24 120.32 155 115.68 155 H81.52 V121.4 Z",
    " M91.6 109.08 V121.4 H109.52 C110.76 121.4 111.76 120.4 111.76 119.16 V111.32 C111.76 110.08 110.76 109.08 109.52 109.08 H91.6 Z",
    " M91.6 131.48 V144.92 H111.76 C113 144.92 114 143.92 114 142.68 V133.72 C114 132.48 113 131.48 111.76 131.48 H91.6 Z",
    " M143.12 99 H149.84 V149.96 C149.84 152.74 147.58 155 144.8 155 H144.8 C142.02 155 139.76 152.74 139.76 149.96 V102.36 C139.76 100.5 141.26 99 143.12 99 Z",
    " M143.12 99 H169.44 C172.22 99 174.48 101.26 174.48 104.04 V104.04 C174.48 106.82 172.22 109.08 169.44 109.08 H139.76 V102.36 C139.76 100.5 141.26 99 143.12 99 Z",
    " M139.76 119.72 H162.5 C165.28 119.72 167.54 121.98 167.54 124.76 V124.76 C167.54 127.54 165.28 129.8 162.5 129.8 H139.76 V119.72 Z",
);
/// BF scale about its centre.
const BF_SCALE: f64 = 1.14;
const BF_CENTRE: Pt = (128.0, 127.0);
/// Rivet centres and radius (the SVG draws each as a 4-unit arc circle).
const RIVETS: [Pt; 2] = [(44.005, 116.0), (212.005, 116.0)];
const RIVET_RADIUS: f64 = 4.0;

/// Helmet blue, lit, base and shade.
const BLUE_LIT: u32 = 0x7898C8;
const BLUE: u32 = 0x7895BF;
const BLUE_SHADE: u32 = 0x7088B0;
/// Dark edge, seam, rivet and letter keyline colours.
const EDGE: u32 = 0x23262B;
const SEAM_GREY: u32 = 0x9AA3AF;
const RIVET_GREY: u32 = 0x7D8694;
const KEYLINE: u32 = 0x2A3550;

/// A linear gradient across a shape's box: start and end in box units, and
/// its stops (offset, colour).
struct Linear {
    from: Pt,
    to: Pt,
    stops: [(f64, u32); 3],
}

const PLATE: Linear = Linear {
    from: (0.2, 0.0),
    to: (0.8, 1.0),
    stops: [(0.0, 0xFFFFFF), (0.6, 0xE6E9EE), (1.0, 0xAEB6C2)],
};
const BAND_PAINT: Linear = Linear {
    from: (0.0, 0.0),
    to: (1.0, 1.0),
    stops: [(0.0, BLUE_LIT), (0.5, BLUE), (1.0, BLUE_SHADE)],
};
const CHEVRON_PAINT: Linear = Linear {
    from: (0.0, 0.0),
    to: (0.0, 1.0),
    stops: [(0.0, BLUE_LIT), (0.5, BLUE), (1.0, BLUE_SHADE)],
};
const VISOR: Linear = Linear {
    from: (0.0, 0.0),
    to: (0.0, 1.0),
    stops: [(0.0, 0x3A404A), (1.0, 0x16191E), (1.0, 0x16191E)],
};

fn rgb(v: u32) -> [f64; 3] {
    [
        f64::from((v >> 16) & 255),
        f64::from((v >> 8) & 255),
        f64::from(v & 255),
    ]
}

/// What a layer is painted with.
enum Paint<'a> {
    Solid(u32),
    /// A gradient over the box (x0, y0, x1, y1) of the shape, in pixels.
    Linear(&'a Linear, [f64; 4]),
}

impl Paint<'_> {
    fn at(&self, x: f64, y: f64) -> [f64; 3] {
        let (g, b) = match self {
            Paint::Solid(c) => return rgb(*c),
            Paint::Linear(g, b) => (g, b),
        };
        let u = (x - b[0]) / (b[2] - b[0]);
        let v = (y - b[1]) / (b[3] - b[1]);
        let (dx, dy) = (g.to.0 - g.from.0, g.to.1 - g.from.1);
        let t = (((u - g.from.0) * dx + (v - g.from.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let mut lo = g.stops[0];
        for &hi in &g.stops {
            if t <= hi.0 {
                if hi.0 <= lo.0 {
                    return rgb(hi.1);
                }
                let f = (t - lo.0) / (hi.0 - lo.0);
                let (a, c) = (rgb(lo.1), rgb(hi.1));
                return [0, 1, 2].map(|k| a[k] + (c[k] - a[k]) * f);
            }
            lo = hi;
        }
        rgb(lo.1)
    }
}

/// The box of polygons, in pixels.
fn bounds(polys: &[Vec<Pt>]) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for &(x, y) in polys.iter().flatten() {
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

/// Premultiplied RGBA in f64, composited front to back by source-over.
struct Canvas {
    n: usize,
    px: Vec<[f64; 4]>,
}

impl Canvas {
    fn paint(&mut self, cov: &[f64], clip: Option<&[f64]>, paint: &Paint, opacity: f64) {
        for py in 0..self.n {
            for px in 0..self.n {
                let i = py * self.n + px;
                let a = cov[i] * clip.map_or(1.0, |c| c[i]) * opacity;
                if a <= 0.0 {
                    continue;
                }
                let c = paint.at(px as f64 + 0.5, py as f64 + 0.5);
                let d = &mut self.px[i];
                for k in 0..3 {
                    d[k] = c[k] * a + d[k] * (1.0 - a);
                }
                d[3] = a + d[3] * (1.0 - a);
            }
        }
    }
}

fn byte(v: f64) -> u8 {
    (v + 0.5).floor().clamp(0.0, 255.0) as u8
}

/// The logo as straight-alpha RGBA8, `size` by `size`.
pub fn logo_rgba(size: u32) -> Vec<u8> {
    let n = size as usize;
    let s = f64::from(size) / 256.0;
    // Flattening error, pixels (0.05 matched rsvg-convert best).
    let tol = 0.05;
    let to_px = move |p: Pt| (p.0 * s, p.1 * s);
    let bf_px = move |p: Pt| {
        to_px((
            BF_CENTRE.0 + BF_SCALE * (p.0 - BF_CENTRE.0),
            BF_CENTRE.1 + BF_SCALE * (p.1 - BF_CENTRE.1),
        ))
    };
    let path = |d: &str| parse_path(d, &to_px, tol);
    let fill =
        |sub: Vec<(Vec<Pt>, bool)>| -> Vec<Vec<Pt>> { sub.into_iter().map(|(p, _)| p).collect() };
    let mut canvas = Canvas {
        n,
        px: vec![[0.0; 4]; n * n],
    };

    let shield = fill(path(SHIELD));
    let clip = coverage(&shield, n);
    canvas.paint(&clip, None, &Paint::Linear(&PLATE, bounds(&shield)), 1.0);
    let band = fill(path(BAND));
    let band_paint = Paint::Linear(&BAND_PAINT, bounds(&band));
    canvas.paint(&coverage(&band, n), Some(&clip), &band_paint, 1.0);
    let edge = stroke(&path(BAND_EDGE), 4.0 * s, Join::Miter(4.0), tol);
    canvas.paint(&coverage(&edge, n), Some(&clip), &Paint::Solid(EDGE), 1.0);
    let seam = stroke(&path(SEAM), 2.0 * s, Join::Miter(4.0), tol);
    canvas.paint(&coverage(&seam, n), None, &Paint::Solid(SEAM_GREY), 0.55);
    let rivets: Vec<Vec<Pt>> = RIVETS
        .iter()
        .map(|&c| circle(to_px(c), RIVET_RADIUS * s, tol))
        .collect();
    canvas.paint(&coverage(&rivets, n), None, &Paint::Solid(RIVET_GREY), 1.0);
    // OPEN: the keyline under the white letters.
    let open = path(OPEN);
    let keyline = stroke(&open, 2.4 * s, Join::Round, tol);
    canvas.paint(&coverage(&keyline, n), None, &Paint::Solid(KEYLINE), 0.9);
    canvas.paint(
        &coverage(&fill(open), n),
        None,
        &Paint::Solid(0xFFFFFF),
        1.0,
    );
    let chevron = fill(path(CHEVRON));
    let chevron_paint = Paint::Linear(&CHEVRON_PAINT, bounds(&chevron));
    canvas.paint(&coverage(&chevron, n), None, &chevron_paint, 1.0);
    let bf = fill(parse_path(BF, &bf_px, tol));
    canvas.paint(
        &coverage(&bf, n),
        None,
        &Paint::Linear(&VISOR, bounds(&bf)),
        1.0,
    );
    let outline = stroke(&path(SHIELD), 8.0 * s, Join::Round, tol);
    canvas.paint(&coverage(&outline, n), None, &Paint::Solid(EDGE), 1.0);

    let mut out = vec![0u8; n * n * 4];
    for (o, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(&canvas.px) {
        if p[3] <= 0.0 {
            continue;
        }
        for k in 0..3 {
            o[k] = byte(p[k] / p[3]);
        }
        o[3] = byte(p[3] * 255.0);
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
    let mut buf = vec![0u8; reader.output_buffer_size()?];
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
#[path = "icon_art_reference.rs"]
mod reference;
#[cfg(test)]
#[path = "icon_art_tests.rs"]
mod tests;
