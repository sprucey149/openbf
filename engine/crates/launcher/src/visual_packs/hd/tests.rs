//! BC7 for HD packs: quality, alpha, the game's reader, and the pack round
//! trip (2x replacement as BC7, same size as RGBA8, packs off = stock).

use super::super::apply::{self, PakStock};
use super::super::formats::{compatible_texture, ktx2, KTX_MAGIC};
use super::super::tests::{files, no, write_game};
use super::super::{digest_bytes, discover, resolve, DirStock};
use super::*;
use serde_json::json;
use std::path::PathBuf;

/// A level 0 image from `f(x, y)`, then box-filtered mips down to 1x1.
fn chain(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<Vec<u8>> {
    let mut top = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        for x in 0..w {
            top.extend(f(x, y));
        }
    }
    let mut levels = vec![top];
    let (mut lw, mut lh) = (w, h);
    while lw > 1 || lh > 1 {
        let (nw, nh) = ((lw / 2).max(1), (lh / 2).max(1));
        let src = levels.last().unwrap();
        let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(lw - 1);
                        let sy = (y * 2 + dy).min(lh - 1);
                        sum += src[((sy * lw + sx) * 4 + c) as usize] as u32;
                    }
                    out.push(((sum + 2) / 4) as u8);
                }
            }
        }
        levels.push(out);
        (lw, lh) = (nw, nh);
    }
    levels
}

/// The bake's RGBA8 sRGB KTX2 layout around `levels`.
fn rgba8_ktx2(w: u32, h: u32, levels: &[Vec<u8>]) -> Vec<u8> {
    let mut dfd = Vec::new();
    for v in [92u32, 0] {
        dfd.extend(v.to_le_bytes());
    }
    dfd.extend(2u16.to_le_bytes());
    dfd.extend(88u16.to_le_bytes());
    dfd.extend([1, 1, 2, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0]);
    for (i, c) in [0u8, 1, 2, 15].into_iter().enumerate() {
        dfd.extend(((i * 8) as u16).to_le_bytes());
        dfd.extend([7, c, 0, 0, 0, 0]);
        dfd.extend(0u32.to_le_bytes());
        dfd.extend(255u32.to_le_bytes());
    }
    let n = levels.len();
    let offset = 80 + 24 * n;
    let mut out = KTX_MAGIC.to_vec();
    for v in [43u32, 1, w, h, 0, 0, 1, n as u32, 0] {
        out.extend(v.to_le_bytes());
    }
    for v in [offset as u32, dfd.len() as u32, 0, 0] {
        out.extend(v.to_le_bytes());
    }
    out.extend([0u8; 16]);
    let mut at = (offset + dfd.len()) as u64;
    for l in levels {
        for v in [at, l.len() as u64, l.len() as u64] {
            out.extend(v.to_le_bytes());
        }
        at += l.len() as u64;
    }
    out.extend(dfd);
    for l in levels {
        out.extend(l);
    }
    out
}

/// A smooth opaque image: three slow gradients.
fn smooth(w: u32, h: u32) -> impl Fn(u32, u32) -> [u8; 4] {
    move |x, y| {
        let (fx, fy) = (x as f64 / (w - 1) as f64, y as f64 / (h - 1) as f64);
        [
            (fx * 255.0).round() as u8,
            (fy * 255.0).round() as u8,
            ((fx * 0.5 + (1.0 - fy) * 0.5) * 255.0).round() as u8,
            255,
        ]
    }
}

/// The game's own decode of every level of a BC7 KTX2.
fn game_decode(raw: &[u8]) -> Vec<Vec<u8>> {
    let r = ktx2::Reader::new(raw).expect("the game's KTX2 reader takes it");
    let hdr = r.header();
    assert_eq!(hdr.format.map(|f| f.value()), Some(VK_BC7_SRGB));
    let (w, h) = (hdr.pixel_width, hdr.pixel_height);
    r.levels()
        .enumerate()
        .map(|(i, l)| {
            let (lw, lh) = ((w >> i).max(1), (h >> i).max(1));
            render::bc::decode_level(render::BcFormat::Bc7, lw, lh, l.data)
                .expect("whole BC7 level")
        })
        .collect()
}

fn psnr_rgb(a: &[u8], b: &[u8]) -> f64 {
    let (mut sum, mut n) = (0f64, 0f64);
    for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        for c in 0..3 {
            let d = p[c] as f64 - q[c] as f64;
            sum += d * d;
            n += 1.0;
        }
    }
    let mse = sum / n;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0f64 * 255.0 / mse).log10()
    }
}

#[test]
fn bc7_keeps_a_smooth_image_above_40_db() {
    let (w, h) = (256, 128);
    let levels = chain(w, h, smooth(w, h));
    let bc7 = encode_ktx2(&rgba8_ktx2(w, h, &levels)).unwrap();
    let decoded = game_decode(&bc7);
    assert_eq!(decoded.len(), levels.len());
    let top = psnr_rgb(&levels[0], &decoded[0]);
    println!("BC7 PSNR on a smooth {w}x{h} image, level 0: {top:.2} dB");
    assert!(top >= 40.0, "{top:.2} dB");
    for (i, (a, b)) in levels.iter().zip(&decoded).enumerate() {
        // Small mips of a full-width ramp are steep, so only printed.
        println!("  level {i}: {:.2} dB", psnr_rgb(a, b));
        // Opaque in, opaque out: a rescan sees an opaque texture.
        assert!(b.iter().skip(3).step_by(4).all(|&a| a == 255), "level {i}");
    }
    // The launcher's own check reads the same alpha as the game.
    let t = ktx2(&bc7).unwrap();
    assert!(t.bc7 && t.size == (w, h));
    assert!(t.alpha.iter().all(|l| l.iter().all(|&a| a == 255)));
}

fn worst_alpha(a: &[u8], b: &[u8]) -> u8 {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .map(|(p, q)| p[3].abs_diff(q[3]))
        .max()
        .unwrap_or(0)
}

#[test]
fn bc7_keeps_an_alpha_ramp_within_4_levels() {
    let (w, h) = (256, 64);
    // A plain alpha ramp: every mip within 4 levels.
    let ramp = chain(w, h, |x, _| [200, 120, 40, (x * 255 / (w - 1)) as u8]);
    let decoded = game_decode(&encode_ktx2(&rgba8_ktx2(w, h, &ramp)).unwrap());
    for (i, (a, b)) in ramp.iter().zip(&decoded).enumerate() {
        let worst = worst_alpha(a, b);
        println!("BC7 alpha ramp, level {i}: worst alpha step {worst}");
        assert!(worst <= 4, "level {i}: worst alpha step {worst}");
    }
    // The ramp under a colour ramp across it: level 0 within 4 too. The
    // small mips (one block spans a large step both ways) reach 7 to 19 and
    // are only printed: a pack texture with alpha must keep its stock size
    // (compatible_texture), so the alpha encoder never runs on a real pack.
    let mixed = chain(w, h, |x, y| {
        let a = (x * 255 / (w - 1)) as u8;
        [(y * 4) as u8, 128, 255 - a, a]
    });
    let decoded = game_decode(&encode_ktx2(&rgba8_ktx2(w, h, &mixed)).unwrap());
    for (i, (a, b)) in mixed.iter().zip(&decoded).enumerate() {
        println!(
            "BC7 alpha ramp under a colour ramp, level {i}: worst alpha step {}",
            worst_alpha(a, b)
        );
    }
    let worst = worst_alpha(&mixed[0], &decoded[0]);
    assert!(worst <= 4, "worst alpha step {worst}");
}

#[test]
fn bc7_files_match_the_game_layout_and_the_pack_check() {
    // Odd mips under 4x4 still take one whole block each.
    let (w, h) = (12, 4);
    let levels = chain(w, h, smooth(w, h));
    let bc7 = encode_ktx2(&rgba8_ktx2(w, h, &levels)).unwrap();
    let r = ktx2::Reader::new(&bc7[..]).unwrap();
    let sizes: Vec<usize> = r.levels().map(|l| l.data.len()).collect();
    assert_eq!(sizes, [48, 32, 16, 16]);
    for l in r.levels() {
        let at = l.data.as_ptr() as usize - bc7.as_ptr() as usize;
        assert_eq!(at % 16, 0);
    }
    ktx2(&bc7).unwrap();
    // A broken descriptor or a top level that is not whole blocks fails.
    let doff = u32::from_le_bytes(bc7[48..52].try_into().unwrap()) as usize;
    let mut bad = bc7.clone();
    bad[doff + 14] = 1; // linear transfer
    assert!(ktx2(&bad).is_err());
    let mut bad = bc7.clone();
    bad[20..24].copy_from_slice(&10u32.to_le_bytes());
    assert!(ktx2(&bad).is_err());
    // Only larger RGBA8 replacements with whole blocks are encoded.
    let stock = rgba8_ktx2(4, 4, &chain(4, 4, smooth(4, 4)));
    let same = rgba8_ktx2(4, 4, &chain(4, 4, smooth(4, 4)));
    let big = rgba8_ktx2(8, 8, &chain(8, 8, smooth(8, 8)));
    assert!(wants_bc7(&stock, &big));
    assert!(!wants_bc7(&stock, &same));
    assert!(!wants_bc7(&stock, &encode_ktx2(&big).unwrap()));
    let stock6 = rgba8_ktx2(3, 3, &chain(3, 3, smooth(3, 3)));
    let odd = rgba8_ktx2(6, 6, &chain(6, 6, smooth(6, 6)));
    assert!(!wants_bc7(&stock6, &odd));
}

/// Seconds to encode one 2048x2048 full chain (opaque and with alpha).
/// Run in release: cargo test --release -p launcher bc7_encode_time -- --ignored --nocapture
#[test]
#[ignore]
fn bc7_encode_time_2048() {
    let (w, h) = (2048, 2048);
    for opaque in [true, false] {
        let levels = chain(w, h, |x, y| {
            let s = smooth(w, h)(x, y);
            let n = ((x * 7919 + y * 104729) % 23) as u8; // some texture
            let a = if opaque { 255 } else { (x / 8) as u8 };
            [s[0].saturating_add(n), s[1], s[2].saturating_sub(n), a]
        });
        let raw = rgba8_ktx2(w, h, &levels);
        let mut best = f64::MAX;
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let out = encode_ktx2(&raw).unwrap();
            best = best.min(t.elapsed().as_secs_f64());
            assert!(out.len() > raw.len() / 5);
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let bc7 = encode_ktx2(&raw).unwrap();
        // The game's CPU decode, used where the adapter has no BC support
        // (OpenGL): one thread, full chain, at texture load.
        let t = std::time::Instant::now();
        let decoded = game_decode(&bc7);
        let decode_s = t.elapsed().as_secs_f64();
        let p = psnr_rgb(&levels[0], &decoded[0]);
        println!(
            "BC7 encode 2048x2048 full chain, opaque {opaque}: {best:.2} s (best of 3, {threads} threads), level 0 {p:.2} dB"
        );
        println!("  game CPU decode, full chain, one thread: {decode_s:.3} s");
        // One thread, level 0 only: the cost on a machine with few cores.
        let t = std::time::Instant::now();
        let mut one = vec![0u8; level_bytes(w, h) as usize];
        let variant = CompressionVariant::BC7(settings(opaque));
        block_compression::encode::compress_rgba8(variant, &levels[0], &mut one, w, h, w * 4);
        println!("  one thread, level 0: {:.2} s", t.elapsed().as_secs_f64());
    }
}

// ---------- packs ----------

const BIG: &str = "bf1_rhn2/textures/wall.ktx2";
const SAME: &str = "bf1_rhn2/textures/floor.ktx2";

#[test]
fn a_2x_pack_is_bc7_same_size_stays_rgba8_and_packs_off_give_stock() {
    let root = std::env::temp_dir().join(format!(
        "openbf_hd_pack_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let baked = root.join("assets");
    let pack = root.join("packs/hd pack");
    std::fs::create_dir_all(baked.join("bf1_rhn2/textures")).unwrap();
    std::fs::create_dir_all(&pack).unwrap();
    let stock_big = rgba8_ktx2(64, 32, &chain(64, 32, smooth(64, 32)));
    let stock_same = rgba8_ktx2(8, 8, &chain(8, 8, |_, _| [40, 50, 60, 255]));
    std::fs::write(baked.join(BIG), &stock_big).unwrap();
    std::fs::write(baked.join(SAME), &stock_same).unwrap();
    let hd = rgba8_ktx2(128, 64, &chain(128, 64, smooth(128, 64)));
    let same = rgba8_ktx2(8, 8, &chain(8, 8, |x, _| [x as u8 * 30, 9, 9, 255]));
    std::fs::write(pack.join("wall.ktx2"), &hd).unwrap();
    std::fs::write(pack.join("floor.ktx2"), &same).unwrap();
    let manifest = json!({"version": 1, "replacements": [
        {"file": "wall.ktx2", "targets": [{"path": BIG, "sha256": [digest_bytes(&stock_big)]}]},
        {"file": "floor.ktx2", "targets": [{"path": SAME, "sha256": [digest_bytes(&stock_same)]}]}]});
    std::fs::write(
        pack.join("pack.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let stub = root.join("stub");
    std::fs::write(&stub, b"exe").unwrap();
    let game = root.join("game/openbf");
    std::fs::create_dir_all(game.parent().unwrap()).unwrap();
    let stock_mounts = vec![("assets_baked".to_owned(), baked.clone())];
    write_game(&stub, &game, &stock_mounts, None);
    let pak_path = game.with_file_name(pak::PAK_NAME);
    let stock_pak = std::fs::read(&pak_path).unwrap();

    // Apply: the 2x texture goes in as BC7, the same-size one as it is.
    let lookup = root.join("packs");
    let (packs, mut report) = discover(&lookup, true, &|_| false).unwrap();
    let mapping = resolve(&packs, &mut report, &DirStock(baked.clone()), true).unwrap();
    assert_eq!(mapping.len(), 2);
    let temp = root.join("t1");
    std::fs::create_dir_all(&temp).unwrap();
    let lines = std::sync::Mutex::new(Vec::new());
    let log = |l: &str| lines.lock().unwrap().push(l.to_owned());
    let cache = root.join("cache");
    let extras = apply::stage(&mapping, &report, &baked, &temp, &cache, &log, &no()).unwrap();
    println!("{}", lines.lock().unwrap().join("\n"));
    assert!(lines.lock().unwrap()[0].contains(": 1, 0 from the cache, 1 to compress"));
    let cached: Vec<PathBuf> = std::fs::read_dir(&cache)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(cached.len(), 1);
    let first = std::fs::read(&cached[0]).unwrap();

    // A second apply takes the BC7 copy from the cache: nothing is encoded.
    let lines2 = std::sync::Mutex::new(Vec::new());
    let log2 = |l: &str| lines2.lock().unwrap().push(l.to_owned());
    let temp2 = root.join("t2");
    std::fs::create_dir_all(&temp2).unwrap();
    let again = apply::stage(&mapping, &report, &baked, &temp2, &cache, &log2, &no()).unwrap();
    let got = lines2.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains(": 1, 1 from the cache, 0 to compress"));
    let list = |p: &Option<PathBuf>| std::fs::read(p.as_ref().unwrap()).unwrap();
    assert_eq!(list(&again.replacements), list(&extras.replacements));
    assert_eq!(std::fs::read(&cached[0]).unwrap(), first);
    // A cut cache copy (power loss, another program) is a miss: it is
    // encoded again and the whole copy put back.
    std::fs::write(&cached[0], &first[..120]).unwrap();
    let lines3 = std::sync::Mutex::new(Vec::new());
    let log3 = |l: &str| lines3.lock().unwrap().push(l.to_owned());
    let temp3 = root.join("t3");
    std::fs::create_dir_all(&temp3).unwrap();
    apply::stage(&mapping, &report, &baked, &temp3, &cache, &log3, &no()).unwrap();
    let got = lines3.lock().unwrap().clone();
    assert!(
        got[0].contains(": 1, 0 from the cache, 1 to compress"),
        "{got:?}"
    );
    assert_eq!(std::fs::read(&cached[0]).unwrap(), first);
    let mut mounts = stock_mounts.clone();
    mounts.extend(extras.mounts);
    write_game(&stub, &game, &mounts, extras.replacements.as_deref());
    let stock = PakStock::new(pak::find_archive(&game).unwrap());
    let read = |n: &str| {
        stock
            .archive()
            .read_entry(&format!("assets_baked/{n}"))
            .unwrap()
    };
    let big = read(BIG);
    assert_eq!(&big[12..16], &VK_BC7_SRGB.to_le_bytes());
    assert_eq!(
        read(SAME),
        same,
        "same-size replacement stays RGBA8, byte for byte"
    );
    let decoded = game_decode(&big);
    let source = chain(128, 64, smooth(128, 64));
    assert!(psnr_rgb(&source[0], &decoded[0]) >= 40.0);
    // The record keeps the pack's own payload hashes.
    assert_eq!(
        apply::applied(stock.archive()).unwrap(),
        apply::planned(&report)
    );
    // The archive names the encoder; a game with packs but no name (built
    // before BC7) or another name is rebuilt on apply.
    let made_by = apply::encoder(stock.archive());
    assert_eq!(made_by.as_deref(), Some(ENCODER));
    let want = apply::planned(&report);
    assert!(apply::up_to_date(&want, &want, made_by.as_deref()));
    assert!(!apply::up_to_date(&want, &want, None));
    assert!(!apply::up_to_date(&want, &want, Some("older")));
    assert!(apply::up_to_date(
        &Default::default(),
        &Default::default(),
        None
    ));

    // Rescan against the built game: the stock originals match, and the
    // BC7 file the launcher wrote is itself a valid replacement.
    let (packs, mut again) = discover(&lookup, true, &|_| false).unwrap();
    assert_eq!(resolve(&packs, &mut again, &stock, true).unwrap().len(), 2);
    assert_eq!(again.counts.installed, 2);
    compatible_texture(&ktx2(&stock_big).unwrap(), &ktx2(&big).unwrap()).unwrap();
    let (packs, mut survey) = discover(&lookup, true, &|_| false).unwrap();
    resolve(&packs, &mut survey, &stock, false).unwrap();
    assert!(survey.errors.is_empty() && survey.counts.installed == 2);

    // Every pack off: the stock folders and the stock archive, byte for byte.
    let unpacked = root.join("unpacked");
    let tops = apply::extract_stock(&stock, &unpacked, &no()).unwrap();
    assert_eq!(files(&unpacked.join("assets_baked")), files(&baked));
    drop(stock);
    let mounts: Vec<(String, PathBuf)> =
        tops.iter().map(|t| (t.clone(), unpacked.join(t))).collect();
    write_game(&stub, &game, &mounts, None);
    assert_eq!(std::fs::read(&pak_path).unwrap(), stock_pak);
    let _ = std::fs::remove_dir_all(&root);
}
