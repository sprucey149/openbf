//! BC KTX2 headers and levels, from synthetic files.

use super::*;
use crate::assets::load_ktx2;

/// A minimal KTX2 file: header, level index, a stub data format
/// descriptor, then the levels (level 0 first, as the index lists them).
fn ktx2(vk_format: u32, w: u32, h: u32, levels: &[Vec<u8>], supercompression: u32) -> Vec<u8> {
    const HEADER: usize = 80;
    let index_end = HEADER + 24 * levels.len();
    let dfd_len = 8u32;
    let mut data_at = index_end + dfd_len as usize;
    let mut out = Vec::new();
    out.extend_from_slice(&[
        0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A,
    ]);
    for v in [
        vk_format,
        1,
        w,
        h,
        0,
        0,
        1,
        levels.len() as u32,
        supercompression,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    // DFD offset and length, KVD offset and length (none).
    for v in [index_end as u32, dfd_len, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    // SGD offset and length (none).
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    assert_eq!(out.len(), HEADER);
    for level in levels {
        for v in [data_at as u64, level.len() as u64, level.len() as u64] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        data_at += level.len();
    }
    out.extend_from_slice(&dfd_len.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    for level in levels {
        out.extend_from_slice(level);
    }
    // The reader wants the descriptor to end before the file does.
    out.push(0);
    out
}

/// A level of `format` whose every block is `block`.
fn level(format: BcFormat, w: u32, h: u32, block: &[u8]) -> Vec<u8> {
    block.repeat(format.level_bytes(w, h) / format.block_bytes())
}

/// A BC1 block: every texel pure red.
const RED_BC1: [u8; 8] = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];

#[test]
fn bc_vk_formats_parse() {
    let cases = [
        (133, BcFormat::Bc1, false),
        (134, BcFormat::Bc1, true),
        (137, BcFormat::Bc3, false),
        (138, BcFormat::Bc3, true),
        (145, BcFormat::Bc7, false),
        (146, BcFormat::Bc7, true),
    ];
    for (vk, format, srgb) in cases {
        assert_eq!(bc_format(vk), Some((format, srgb)), "vkFormat {vk}");
        let file = ktx2(vk, 8, 4, &[vec![0; format.level_bytes(8, 4)]], 0);
        let tex = read(&file, true).unwrap().expect("a BC file");
        assert_eq!((tex.width, tex.height, tex.blocks), (8, 4, Some(format)));
        assert_eq!(tex.rgba.len(), format.level_bytes(8, 4));
    }
    // RGBA8 and BC1 without alpha are not this path's.
    for vk in [37, 43, 131, 132, 135, 136] {
        assert_eq!(bc_format(vk), None, "vkFormat {vk}");
    }
    let rgba = ktx2(43, 1, 1, &[vec![1, 2, 3, 4]], 0);
    assert!(read(&rgba, true).unwrap().is_none());
}

#[test]
fn rgba8_ktx2_loads_byte_identical() {
    // The bake's RGBA8 path is untouched: same bytes, no blocks.
    let levels = vec![(0..16u8).collect::<Vec<_>>(), vec![9, 8, 7, 6]];
    let tex = load_ktx2(&ktx2(43, 2, 2, &levels, 0)).unwrap();
    assert_eq!(tex.blocks, None);
    assert_eq!(tex.rgba, levels[0]);
    assert_eq!(tex.extra_mips, vec![levels[1].clone()]);
    // load_texture's path reads it the same.
    let kept = load_kept(&ktx2(43, 2, 2, &levels, 0)).unwrap();
    assert_eq!((kept.blocks, kept.rgba), (None, levels[0].clone()));
}

#[test]
fn bc_chain_keeps_blocks_or_decodes() {
    // 12x8: 12x8, 6x4, 3x2, 1x1 are 6, 2, 1 and 1 blocks.
    let sizes = [(12, 8), (6, 4), (3, 2), (1, 1)];
    let levels: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&(w, h)| level(BcFormat::Bc1, w, h, &RED_BC1))
        .collect();
    assert_eq!(
        levels.iter().map(Vec::len).collect::<Vec<_>>(),
        [48, 16, 8, 8]
    );
    let file = ktx2(134, 12, 8, &levels, 0);

    let kept = load_kept(&file).unwrap();
    assert_eq!(kept.blocks, Some(BcFormat::Bc1));
    assert_eq!(kept.mips().len(), 4);

    // load_ktx2 (every CPU reader) decodes to RGBA8 at each level's size.
    let decoded = load_ktx2(&file).unwrap();
    assert_eq!(decoded.blocks, None);
    for (mip, (w, h)) in decoded.mips().iter().zip(sizes) {
        assert_eq!(mip.len(), (w * h * 4) as usize, "{w}x{h}");
        assert!(mip.chunks(4).all(|p| p == [255, 0, 0, 255]));
    }
    // And decoding the kept blocks later gives the same texture.
    assert_eq!(kept.level0_rgba8().as_ref(), decoded.rgba.as_slice());
    let later = kept.into_rgba8();
    assert_eq!(later.rgba, decoded.rgba);
    assert_eq!(later.extra_mips, decoded.extra_mips);
}

#[test]
fn bc_chain_stops_at_a_wrong_sized_level() {
    // Level 1 of an 8x8 BC7 is one block; two blocks end the chain there.
    let levels = vec![vec![0u8; 64], vec![0u8; 32], vec![0u8; 16]];
    let tex = read(&ktx2(146, 8, 8, &levels, 0), true).unwrap().unwrap();
    assert!(tex.extra_mips.is_empty());
    // A short level 0 is an error, not an empty texture.
    assert!(read(&ktx2(146, 8, 8, &[vec![0u8; 48]], 0), true).is_err());
}

#[test]
fn supercompressed_bc_is_refused() {
    let file = ktx2(146, 4, 4, &[vec![0u8; 16]], 2);
    assert!(read(&file, true).is_err());
    assert!(load_ktx2(&file).is_err());
}

#[test]
fn bc_chain_past_1x1_and_huge_sides_do_not_panic() {
    // 40 one-block levels on a 1x1: only level 0 is kept.
    let tex = read(&ktx2(146, 1, 1, &vec![vec![0u8; 16]; 40], 0), true)
        .unwrap()
        .unwrap();
    assert!(tex.extra_mips.is_empty());
    // A side past the limit is refused before any size is worked out.
    assert!(read(&ktx2(146, u32::MAX, u32::MAX, &[vec![]], 0), true).is_err());
    assert!(load_ktx2(&ktx2(146, u32::MAX, u32::MAX, &[vec![]], 0)).is_err());
    let side = render::bc::MAX_SIDE * 2;
    assert!(read(&ktx2(133, side, 4, &[vec![]], 0), false).is_err());
}

#[test]
fn rgba8_chain_stops_at_1x1() {
    // An RGBA8 (vkFormat 37) 1x1 with 40 levels keeps level 0 only.
    let tex = load_ktx2(&ktx2(37, 1, 1, &vec![vec![0u8; 4]; 40], 0)).unwrap();
    assert!(tex.extra_mips.is_empty());
    let tex = load_ktx2(&ktx2(
        37,
        2,
        1,
        &[vec![0u8; 8], vec![0u8; 4], vec![0u8; 4]],
        0,
    ))
    .unwrap();
    assert_eq!(tex.extra_mips.len(), 1);
}
