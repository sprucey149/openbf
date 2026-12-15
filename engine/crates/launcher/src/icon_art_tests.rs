use super::reference::{RSVG_16, RSVG_32};
use super::*;
use sha2::{Digest, Sha256};

/// The logo's source of truth, read at compile time.
const SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../branding/launcher-logo.svg"
));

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

/// Colour times alpha, then alpha, as 0 to 255 values.
fn premultiplied(p: [u8; 4]) -> [f64; 4] {
    let a = f64::from(p[3]) / 255.0;
    [
        f64::from(p[0]) * a,
        f64::from(p[1]) * a,
        f64::from(p[2]) * a,
        f64::from(p[3]),
    ]
}

#[test]
fn logo_pixels_are_pinned() {
    // Pinned so any change to the drawing is deliberate.
    assert_eq!(
        hex(&logo_rgba(64)),
        "49a5ef3c738db43d9c13e3954818b8652c25d9419f3de818086de016bd561585"
    );
    assert_eq!(
        hex(&logo_rgba(256)),
        "110a190d304c345a08faa20c1e75e2024e78ed55f937b3cd659fe1a744128d85"
    );
}

#[test]
fn logo_is_the_same_every_time_at_every_icon_size() {
    for s in ICO_SIZES {
        let img = logo_rgba(s);
        assert_eq!(img.len(), (s * s * 4) as usize);
        assert_eq!(img, logo_rgba(s), "{s}");
    }
}

#[test]
fn logo_matches_the_svg_render_within_tolerance() {
    // Measured: mean 0.73 and 0.39, max 9 and 14 (premultiplied, 0 to 255).
    for (size, want) in [(16u32, &RSVG_16[..]), (32, &RSVG_32[..])] {
        let got = logo_rgba(size);
        let (mut sum, mut max) = (0.0f64, 0.0f64);
        for (i, &w) in want.iter().enumerate() {
            let a = premultiplied(w.to_be_bytes());
            let b = premultiplied([got[i * 4], got[i * 4 + 1], got[i * 4 + 2], got[i * 4 + 3]]);
            for k in 0..4 {
                let d = (a[k] - b[k]).abs();
                sum += d;
                max = max.max(d);
            }
        }
        let mean = sum / (want.len() * 4) as f64;
        assert!(mean < 1.5, "{size} px: mean difference {mean:.3}");
        assert!(max < 24.0, "{size} px: largest difference {max:.1}");
    }
}

#[test]
fn logo_path_data_is_the_svg_word_for_word() {
    for d in [SHIELD, BAND, BAND_EDGE, SEAM, CHEVRON, OPEN, BF] {
        assert!(SVG.contains(&format!("d=\"{d}\"")), "{d}");
    }
    // The rivets, the BF scale and the colours.
    assert!(SVG.contains("d=\"M44 112 a4 4 0 1 0 0.01 0 Z\""));
    assert!(SVG.contains("d=\"M212 112 a4 4 0 1 0 0.01 0 Z\""));
    let (cx, cy) = BF_CENTRE;
    let t = format!("translate({cx} {cy}) scale({BF_SCALE}) translate(-{cx} -{cy})");
    assert!(SVG.contains(&t), "{t}");
    let stops = [PLATE, BAND_PAINT, CHEVRON_PAINT, VISOR]
        .into_iter()
        .flat_map(|g| g.stops.map(|(_, c)| c));
    for c in [
        BLUE_LIT, BLUE, BLUE_SHADE, EDGE, SEAM_GREY, RIVET_GREY, KEYLINE,
    ]
    .into_iter()
    .chain(stops)
    {
        assert!(SVG.contains(&format!("#{c:06X}")), "{c:06X}");
    }
}

#[test]
fn logo_draws_band_letters_chevron_and_outline() {
    let s = 256;
    let img = logo_rgba(s);
    // Corner is outside the shield.
    assert_eq!(pixel(&img, s, 0, 0)[3], 0);
    // Helmet-blue band, white OPEN, dark BF, blue chevron, dark outline.
    assert_eq!(pixel(&img, s, 40, 60), [120, 150, 193, 255]);
    assert_eq!(pixel(&img, s, 71, 50), [255, 255, 255, 255]);
    assert_eq!(pixel(&img, s, 80, 127), [40, 44, 52, 255]);
    assert_eq!(pixel(&img, s, 128, 203), [115, 141, 182, 255]);
    assert_eq!(pixel(&img, s, 24, 100), [35, 38, 43, 255]);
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
        let (img, got) = decode_square_rgba(&data[off..off + len]).unwrap();
        assert_eq!(got, size);
        assert_eq!(img, logo_rgba(size));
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
        let len =
            u32::from_be_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]]) as usize;
        let (_, got) = decode_square_rgba(&data[at + 8..at + len]).unwrap();
        assert_eq!(got, size, "{}", String::from_utf8_lossy(kind));
        at += len;
    }
    assert_eq!(at, data.len());
}
