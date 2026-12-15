//! The SVG path the game drew its button icons and menu cursor with before
//! they were pre-rendered (issue: the shipped game no longer links resvg).
//! The SVGs stay the source; this module is the check that the committed PNGs
//! are exactly what that path draws, and the tool that rewrites them:
//!
//! cargo test -p game --lib prerendered -- --ignored
//!
//! rewrites every PNG whose pixels changed and scripts/public_images.txt, the
//! export's allowlist of these files by path and SHA-256.

use crate::input_icons::{self, ARTS, HOLE_SEARCH_PX, ICON_SIZES, RENDER_SIDES};
use crate::menu_cursor;
use core::fmath::FloatExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The share of the sheet an icon's ink fills: the disc's own icons fill
/// theirs, Kenney's stand inside a margin.
const ICON_FILL: f32 = 0.96;
/// What shows through an icon's enclosed cut-outs. Kenney's letters and symbols
/// are holes in the button, which over a grey backdrop read as grey on colour.
const HOLE: [u8; 3] = [16, 18, 22];
/// The export's allowlist, relative to this crate.
const ALLOWLIST: &str = "../../../scripts/public_images.txt";
/// This crate's path from the repository root, as the allowlist names files.
const CRATE_FROM_ROOT: &str = "engine/crates/game";

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn icon_svg(file: &str) -> String {
    let path = crate_dir().join(format!("assets/input_icons/{file}.svg"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn cursor_svg() -> String {
    std::fs::read_to_string(crate_dir().join("assets/menu_cursor/menu_cursor.svg")).unwrap()
}

/// Back an image's enclosed transparent texels with [`HOLE`], in place.
/// `premul` is premultiplied RGBA, `side` texels square. Everything the image's
/// edge reaches through less than full alpha, the outer soft rim among it, stays.
fn fill_holes(premul: &mut [u8], side: usize) {
    let mut outside = vec![false; side * side];
    let mut todo: Vec<usize> = (0..side)
        .flat_map(|i| [i, side * (side - 1) + i, side * i, side * i + side - 1])
        .collect();
    while let Some(at) = todo.pop() {
        if outside[at] || premul[at * 4 + 3] == 255 {
            continue;
        }
        outside[at] = true;
        let (x, y) = (at % side, at / side);
        if x > 0 {
            todo.push(at - 1);
        }
        if x + 1 < side {
            todo.push(at + 1);
        }
        if y > 0 {
            todo.push(at - side);
        }
        if y + 1 < side {
            todo.push(at + side);
        }
    }
    for (p, out) in premul.as_chunks_mut::<4>().0.iter_mut().zip(outside) {
        if !out && p[3] < 255 {
            let rest = 255 - u32::from(p[3]);
            for (c, hole) in p.iter_mut().zip(HOLE) {
                *c += (u32::from(hole) * rest / 255) as u8;
            }
            p[3] = 255;
        }
    }
}

/// An icon's SVG drawn `big` square, holes filled: premultiplied RGBA, what
/// its PNG at that side holds.
fn render_icon(svg: &str, big: u32) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).unwrap();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(big, big).unwrap();
    let ink = tree.root().abs_stroke_bounding_box();
    let side = big as f32;
    let k = side * ICON_FILL / ink.width().fmax(ink.height());
    let at = |start: f32, len: f32| (side - len * k) * 0.5 - start * k;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_row(
            k,
            0.0,
            0.0,
            k,
            at(ink.x(), ink.width()),
            at(ink.y(), ink.height()),
        ),
        &mut pixmap.as_mut(),
    );
    let mut data = pixmap.take();
    fill_holes(&mut data, big as usize);
    data
}

/// The old rasterize, line for line: the SVG drawn at the render side for
/// `px`, holes filled, a box down to `px`, then straight alpha.
fn old_rasterize(svg: &str, px: u32) -> Vec<u8> {
    let scale = HOLE_SEARCH_PX.div_ceil(px).max(1);
    let data = render_icon(svg, px * scale);
    let (scale, px_us) = (scale as usize, px as usize);
    let mut rgba = Vec::with_capacity(px_us * px_us * 4);
    for y in 0..px_us {
        for x in 0..px_us {
            let mut sum = [0u32; 4];
            for row in y * scale..(y + 1) * scale {
                let from = (row * px_us * scale + x * scale) * 4;
                for p in data[from..from + scale * 4].as_chunks::<4>().0 {
                    for (s, c) in sum.iter_mut().zip(p) {
                        *s += u32::from(*c);
                    }
                }
            }
            let n = (scale * scale) as u32;
            let alpha = sum[3] / n;
            for c in &sum[..3] {
                let c = (c / n * 255).checked_div(alpha).unwrap_or(0);
                rgba.push(c.min(255) as u8);
            }
            rgba.push(alpha as u8);
        }
    }
    rgba
}

/// The old menu cursor: the SVG drawn at `px` square, straight RGBA.
fn old_cursor(svg: &str, px: u32) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).unwrap();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px).unwrap();
    let k = px as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(k, k),
        &mut pixmap.as_mut(),
    );
    pixmap.take_demultiplied()
}

/// Every pre-rendered PNG with the pixels it must hold, from the SVGs.
fn expected() -> Vec<(PathBuf, u32, Vec<u8>)> {
    let mut out = Vec::new();
    for art in &ARTS {
        let svg = icon_svg(art.file);
        for side in RENDER_SIDES {
            let path = crate_dir().join(input_icons::png_path(art.file, side));
            out.push((path, side, render_icon(&svg, side)));
        }
    }
    let svg = cursor_svg();
    for px in menu_cursor::SIDES {
        let path = crate_dir().join(menu_cursor::png_path(px));
        out.push((path, px, old_cursor(&svg, px)));
    }
    out
}

/// The smallest of the encoder's filter choices; the same pixels always give
/// the same bytes.
fn encode(rgba: &[u8], side: u32) -> Vec<u8> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let filters = [
        FilterType::NoFilter,
        FilterType::Sub,
        FilterType::Up,
        FilterType::Avg,
        FilterType::Paeth,
        FilterType::Adaptive,
    ];
    let mut best: Option<Vec<u8>> = None;
    for filter in filters {
        let mut out = Vec::new();
        PngEncoder::new_with_quality(&mut out, CompressionType::Best, filter)
            .write_image(rgba, side, side, image::ExtendedColorType::Rgba8)
            .unwrap();
        if best.as_ref().is_none_or(|b| out.len() < b.len()) {
            best = Some(out);
        }
    }
    best.unwrap()
}

/// The PNGs in the pre-rendered folders, sorted.
fn pngs_on_disk() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [
        "assets/input_icons/kenney/rendered",
        "assets/input_icons/drawn/rendered",
        "assets/menu_cursor/rendered",
    ] {
        let Ok(entries) = std::fs::read_dir(crate_dir().join(dir)) else {
            continue;
        };
        out.extend(entries.map(|e| e.unwrap().path()));
    }
    out.sort();
    out
}

/// The allowlist the files on disk call for: "sha256  path" lines, sorted.
fn allowlist_text(files: &[PathBuf]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|path| {
            let rel = path.strip_prefix(crate_dir()).unwrap().to_str().unwrap();
            let sha = Sha256::digest(std::fs::read(path).unwrap());
            let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
            format!("{hex}  {CRATE_FROM_ROOT}/{rel}\n")
        })
        .collect();
    lines.sort_by(|a, b| a[66..].cmp(&b[66..]));
    lines.concat()
}

/// Every icon at every size it is drawn at, and the cursor at every side,
/// read from its PNG is the same RGBA the SVG path drew.
#[test]
fn the_pngs_draw_exactly_what_the_svgs_drew() {
    let started = std::time::Instant::now();
    let mut checked = 0;
    for art in &ARTS {
        let svg = icon_svg(art.file);
        for px in ICON_SIZES {
            let got = input_icons::rasterize(art.sheets[0], px)
                .unwrap_or_else(|| panic!("{} at {px}: no PNG", art.file));
            assert_eq!((got.1, got.2), (px, px), "{}", art.file);
            assert!(
                got.0 == old_rasterize(&svg, px),
                "{} at {px} differs from its SVG; rerun the ignored prerendered test",
                art.file
            );
            checked += 1;
        }
    }
    let svg = cursor_svg();
    for px in menu_cursor::SIDES {
        let got = menu_cursor::rgba(px).unwrap_or_else(|| panic!("cursor {px}: no PNG"));
        assert!(
            got == old_cursor(&svg, px),
            "cursor {px} differs from its SVG"
        );
        checked += 1;
    }
    eprintln!("{checked} images compared in {:?}", started.elapsed());
}

/// A sheet name draws one icon, and each icon's SVG is listed once.
#[test]
fn each_sheet_and_svg_is_listed_once() {
    let mut sheets: Vec<&str> = ARTS.iter().flat_map(|a| a.sheets.iter().copied()).collect();
    let mut files: Vec<&str> = ARTS.iter().map(|a| a.file).collect();
    let (n_sheets, n_files) = (sheets.len(), files.len());
    sheets.sort_unstable();
    sheets.dedup();
    files.sort_unstable();
    files.dedup();
    assert_eq!((sheets.len(), files.len()), (n_sheets, n_files));
}

/// The export's allowlist names exactly the PNGs here, with their hashes, and
/// nothing else sits in the pre-rendered folders.
#[test]
fn the_export_allowlist_names_exactly_these_pngs() {
    let mut want: Vec<PathBuf> = expected_paths();
    want.sort();
    assert_eq!(pngs_on_disk(), want, "stray or missing pre-rendered files");
    let list = std::fs::read_to_string(crate_dir().join(ALLOWLIST)).unwrap();
    assert!(
        list == allowlist_text(&want),
        "scripts/public_images.txt is stale; rerun the ignored prerendered test"
    );
}

fn expected_paths() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ARTS
        .iter()
        .flat_map(|art| RENDER_SIDES.map(|side| input_icons::png_path(art.file, side)))
        .collect();
    out.extend(menu_cursor::SIDES.map(menu_cursor::png_path));
    out.into_iter().map(|p| crate_dir().join(p)).collect()
}

/// Rewrites the PNGs whose pixels changed, deletes strays and rewrites the
/// export allowlist.
#[test]
#[ignore = "rewrites assets; run after changing an SVG"]
fn prerendered_rewrite() {
    let mut written = 0;
    let expected = expected();
    for (path, side, rgba) in &expected {
        let same = std::fs::read(path)
            .ok()
            .and_then(|png| input_icons::png_rgba(&png, *side))
            .is_some_and(|old| old == *rgba);
        if !same {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, encode(rgba, *side)).unwrap();
            written += 1;
        }
    }
    let keep: Vec<&PathBuf> = expected.iter().map(|(p, ..)| p).collect();
    for stray in pngs_on_disk() {
        if !keep.contains(&&stray) {
            std::fs::remove_file(&stray).unwrap();
            eprintln!("removed {}", stray.display());
        }
    }
    let mut paths = expected_paths();
    paths.sort();
    std::fs::write(crate_dir().join(ALLOWLIST), allowlist_text(&paths)).unwrap();
    eprintln!("{written} of {} PNGs written", expected.len());
}
