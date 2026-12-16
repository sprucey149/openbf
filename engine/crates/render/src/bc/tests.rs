//! Known blocks, built field by field from the published rules, and the
//! texels those rules give for them.

use super::*;

/// Least-significant-bit-first writer: the inverse of `Bits`.
#[derive(Default)]
struct Writer {
    v: u128,
    n: u32,
}

impl Writer {
    fn put(&mut self, value: u32, bits: u32) -> &mut Self {
        assert!(
            bits == 32 || value < 1 << bits,
            "{value} does not fit {bits} bits"
        );
        self.v |= u128::from(value) << self.n;
        self.n += bits;
        self
    }

    fn block(&self) -> [u8; 16] {
        assert_eq!(self.n, 128, "a BC7 block is 128 bits");
        self.v.to_le_bytes()
    }
}

/// The mode prefix: `m` zero bits then a one.
fn start(m: u32) -> Writer {
    let mut w = Writer::default();
    w.put(1 << m, m + 1);
    w
}

fn bc7_block(b: &[u8; 16]) -> [[u8; 4]; 16] {
    decode_block(BcFormat::Bc7, b)
}

#[test]
fn every_bc7_mode_fills_128_bits() {
    for (m, mode) in MODES.iter().enumerate() {
        let ends = 2 * mode.ns as u32;
        let channels = 3 + u32::from(mode.ab > 0);
        let pbits = if mode.epb {
            ends
        } else if mode.spb {
            mode.ns as u32
        } else {
            0
        };
        let colour = ends * (3 * mode.cb + mode.ab);
        let index =
            16 * mode.ib - mode.ns as u32 + if mode.ib2 > 0 { 16 * mode.ib2 - 1 } else { 0 };
        let total = m as u32 + 1 + mode.pb + mode.rb + mode.isb + colour + pbits + index;
        assert_eq!(total, 128, "mode {m} ({channels} channels)");
    }
}

#[test]
fn partition_tables_are_well_formed() {
    for p in 0..64 {
        assert_eq!(
            P3[p].bytes().filter(|b| *b != b' ').count(),
            16,
            "P3 row {p}"
        );
        // Texel 0 is always subset 0's anchor.
        assert_eq!(subset(2, p, 0), 0, "P2 {p}");
        assert_eq!(subset(3, p, 0), 0, "P3 {p}");
        // Each anchor is a texel of the subset it anchors.
        assert_eq!(subset(2, p, usize::from(A2[p])), 1, "A2 {p}");
        assert_eq!(subset(3, p, usize::from(A3B[p])), 1, "A3 second {p}");
        assert_eq!(subset(3, p, usize::from(A3C[p])), 2, "A3 third {p}");
        for s in 0..3 {
            assert!(
                (0..16).any(|i| subset(3, p, i) == s),
                "P3 {p} lacks subset {s}"
            );
        }
        assert!(
            (0..16).any(|i| subset(2, p, i) == 1),
            "P2 {p} lacks subset 1"
        );
    }
    // Spot rows: partition 0 splits the columns, 13 the rows.
    assert_eq!(
        (0..16).map(|i| subset(2, 0, i)).collect::<Vec<_>>(),
        [0, 0, 1, 1].repeat(4)
    );
    assert_eq!(
        (0..16).map(|i| subset(2, 13, i)).collect::<Vec<_>>(),
        [[0; 8], [1; 8]].concat()
    );
}

#[test]
fn bc1_four_colour_block() {
    // c0 pure red, c1 pure blue (c0 > c1): red, blue, 2/3 red, 1/3 red.
    let mut b = [0u8; 8];
    b[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
    b[2..4].copy_from_slice(&0x001Fu16.to_le_bytes());
    // Texel i takes index i % 4.
    b[4..8].copy_from_slice(&0xE4E4_E4E4u32.to_le_bytes());
    let t = decode_block(BcFormat::Bc1, &b);
    assert_eq!(t[0], [255, 0, 0, 255]);
    assert_eq!(t[1], [0, 0, 255, 255]);
    assert_eq!(t[2], [170, 0, 85, 255]);
    assert_eq!(t[3], [85, 0, 170, 255]);
    assert_eq!(t[15], t[3]);
}

#[test]
fn bc1_three_colour_block_has_transparent_black() {
    // c0 <= c1: midpoint and transparent black. 565 green 0x07E0 and white.
    let mut b = [0u8; 8];
    b[0..2].copy_from_slice(&0x07E0u16.to_le_bytes());
    b[2..4].copy_from_slice(&0xFFFFu16.to_le_bytes());
    b[4..8].copy_from_slice(&0xE4E4_E4E4u32.to_le_bytes());
    let t = decode_block(BcFormat::Bc1, &b);
    assert_eq!(t[0], [0, 255, 0, 255]);
    assert_eq!(t[1], [255, 255, 255, 255]);
    assert_eq!(t[2], [127, 255, 127, 255]);
    assert_eq!(t[3], [0, 0, 0, 0]);
}

#[test]
fn bc1_565_widening_repeats_high_bits() {
    // r5 = 0b10000 -> 0b10000100 = 132; g6 = 0b100000 -> 0b10000010 = 130.
    assert_eq!(
        rgb565((0b10000 << 11) | (0b10_0000 << 5) | 0b10000),
        [132, 130, 132]
    );
}

fn bc3(a0: u8, a1: u8, alpha_index: impl Fn(usize) -> u64) -> [[u8; 4]; 16] {
    let mut b = [0u8; 16];
    b[0] = a0;
    b[1] = a1;
    let bits = (0..16).fold(0u64, |acc, i| acc | alpha_index(i) << (3 * i));
    b[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    // Colour half with c0 <= c1: BC3 still uses the four-colour ramp.
    b[8..10].copy_from_slice(&0x0000u16.to_le_bytes());
    b[10..12].copy_from_slice(&0xFFFFu16.to_le_bytes());
    b[12..16].copy_from_slice(&0xE4E4_E4E4u32.to_le_bytes());
    decode_block(BcFormat::Bc3, &b)
}

#[test]
fn bc3_eight_alpha_ramp() {
    let t = bc3(255, 0, |i| (i % 8) as u64);
    let alpha: Vec<u8> = t.iter().take(8).map(|p| p[3]).collect();
    // ((8 - i) * 255 + (i - 1) * 0) / 7 for i = 2..7.
    assert_eq!(alpha, [255, 0, 218, 182, 145, 109, 72, 36]);
    // Four-colour ramp even though c0 < c1 (unlike plain BC1).
    assert_eq!(t[2][..3], [85, 85, 85]);
    assert_eq!(t[3][..3], [170, 170, 170]);
}

#[test]
fn bc3_six_alpha_ramp_has_zero_and_full() {
    let t = bc3(0, 255, |i| (i % 8) as u64);
    let alpha: Vec<u8> = t.iter().take(8).map(|p| p[3]).collect();
    // ((6 - i) * 0 + (i - 1) * 255) / 5 for i = 2..5, then 0 and 255.
    assert_eq!(alpha, [0, 255, 51, 102, 153, 204, 0, 255]);
}

#[test]
fn bc7_mode6_sixteen_step_ramp() {
    // Mode 6: one subset, 7-bit ends plus a p-bit each, 4-bit indices.
    let mut w = start(6);
    for _ in 0..4 {
        w.put(0, 7).put(127, 7);
    }
    w.put(0, 1).put(1, 1);
    // Texel 0 is the anchor (3 bits), then texel i takes index i.
    w.put(0, 3);
    for i in 1..16 {
        w.put(i, 4);
    }
    let t = bc7_block(&w.block());
    // (64 - w) * 0 + w * 255 + 32 >> 6 for each 4-bit weight.
    let expect = [
        0, 16, 36, 52, 68, 84, 104, 120, 135, 151, 171, 187, 203, 219, 239, 255,
    ];
    for (i, e) in expect.into_iter().enumerate() {
        assert_eq!(t[i], [e, e, e, e], "texel {i}");
    }
}

#[test]
fn bc7_mode5_rotation_swaps_alpha_into_red() {
    // Mode 5, rotation 1: the decoded alpha and red trade places.
    let mut w = start(5);
    w.put(1, 2);
    // R ends 0, 127; G 64, 64; B 0, 0; A ends 255, 255.
    w.put(0, 7)
        .put(127, 7)
        .put(64, 7)
        .put(64, 7)
        .put(0, 7)
        .put(0, 7);
    w.put(255, 8).put(255, 8);
    // Colour indices: all 3 (anchor 0 has one bit fewer).
    w.put(1, 1);
    for _ in 1..16 {
        w.put(3, 2);
    }
    // Alpha indices: all 0.
    w.put(0, 1);
    for _ in 1..16 {
        w.put(0, 2);
    }
    let t = bc7_block(&w.block());
    // Index 1 of a 1-bit anchor is 1 -> weight 21 -> (21 * 255 + 32) >> 6 = 84.
    // 7-bit 64 widens to 129. After the swap: R = alpha 255, A = red.
    assert_eq!(t[0], [255, 129, 0, 84]);
    assert_eq!(t[1], [255, 129, 0, 255]);
}

#[test]
fn bc7_mode4_index_selection_bit() {
    // Mode 4, rotation 0, isb 1: colour reads the 3-bit set, alpha the 2-bit.
    let mut w = start(4);
    w.put(0, 2).put(1, 1);
    // RGB ends 0 and 31 (5 bits), alpha ends 0 and 63 (6 bits).
    for _ in 0..3 {
        w.put(0, 5).put(31, 5);
    }
    w.put(0, 6).put(63, 6);
    // 2-bit set: anchor 1 bit, then all 2 (alpha weight 43).
    w.put(1, 1);
    for _ in 1..16 {
        w.put(2, 2);
    }
    // 3-bit set: anchor 2 bits (3), then all 5 (colour weight 46).
    w.put(3, 2);
    for _ in 1..16 {
        w.put(5, 3);
    }
    let t = bc7_block(&w.block());
    // Anchor: colour weight 27 -> 108, alpha weight 21 -> 84.
    assert_eq!(t[0], [108, 108, 108, 84]);
    // Others: colour (46 * 255 + 32) >> 6 = 183, alpha (43 * 255 + 32) >> 6 = 171.
    assert_eq!(t[5], [183, 183, 183, 171]);
}

#[test]
fn bc7_mode1_two_subsets_share_pbits() {
    // Mode 1, partition 13 (top half subset 0, bottom half subset 1).
    let mut w = start(1);
    w.put(13, 6);
    // Subset 0: black to black; subset 1: ends 63 and 63 (6 bits).
    for _ in 0..3 {
        w.put(0, 6).put(0, 6).put(63, 6).put(63, 6);
    }
    // Shared p-bits: subset 0 gets 0, subset 1 gets 1.
    w.put(0, 1).put(1, 1);
    // Indices: 3 bits, anchors 0 and A2[13] = 15 have 2.
    for i in 0..16 {
        w.put(0, if i == 0 || i == 15 { 2 } else { 3 });
    }
    let t = bc7_block(&w.block());
    assert_eq!(A2[13], 15);
    assert_eq!(t[0], [0, 0, 0, 255]);
    assert_eq!(t[7], [0, 0, 0, 255]);
    assert_eq!(t[8], [255, 255, 255, 255]);
    assert_eq!(t[15], [255, 255, 255, 255]);
}

#[test]
fn bc7_mode0_three_subsets() {
    // Mode 0, partition 0: subsets by the table, each a flat colour.
    let mut w = start(0);
    w.put(0, 4);
    // 4-bit ends: subset s flat at red-only, green-only, blue-only.
    let flat = [[15, 0, 0], [0, 15, 0], [0, 0, 15]];
    for c in 0..3 {
        for end in &flat {
            w.put(end[c], 4).put(end[c], 4);
        }
    }
    // Six p-bits: all 1 so 15 -> 31 -> 255 and 0 -> 1 -> 8.
    for _ in 0..6 {
        w.put(1, 1);
    }
    for i in 0..16usize {
        let anchor = i == 0 || i == usize::from(A3B[0]) || i == usize::from(A3C[0]);
        w.put(0, if anchor { 2 } else { 3 });
    }
    let t = bc7_block(&w.block());
    for i in 0..16 {
        let mut e = [8u8, 8, 8, 255];
        e[subset(3, 0, i)] = 255;
        assert_eq!(t[i], e, "texel {i}");
    }
}

#[test]
fn bc7_reserved_mode_is_transparent_black() {
    assert_eq!(bc7_block(&[0; 16]), [[0; 4]; 16]);
}

#[test]
fn odd_mip_sizes_round_up_to_whole_blocks() {
    // A 20x12 chain: 20x12, 10x6, 5x3, 2x1, 1x1.
    let sizes = [(20, 12), (10, 6), (5, 3), (2, 1), (1, 1)];
    let blocks = [15, 6, 2, 1, 1];
    for ((w, h), n) in sizes.into_iter().zip(blocks) {
        assert_eq!(BcFormat::Bc7.level_bytes(w, h), n * 16, "{w}x{h}");
        assert_eq!(BcFormat::Bc1.level_bytes(w, h), n * 8, "{w}x{h}");
    }
    assert_eq!(physical_extent(5, 3), (8, 4));
    assert_eq!(physical_extent(1, 1), (4, 4));
    assert_eq!(physical_extent(16, 8), (16, 8));
    // Only level 0 has to be whole blocks.
    assert!(gpu_size_ok(20, 12));
    assert!(!gpu_size_ok(6, 4));
    assert!(!gpu_size_ok(4, 2));
    assert!(!gpu_size_ok(0, 4));
}

#[test]
fn decode_level_crops_partial_blocks() {
    // A 5x3 BC1 level: two blocks, the second red, cropped to one column.
    let mut data = vec![0u8; 16];
    data[8..10].copy_from_slice(&0xF800u16.to_le_bytes());
    data[10..12].copy_from_slice(&0xF800u16.to_le_bytes());
    let rgba = decode_level(BcFormat::Bc1, 5, 3, &data).unwrap();
    assert_eq!(rgba.len(), 5 * 3 * 4);
    for y in 0..3 {
        assert_eq!(rgba[(y * 5 + 4) * 4..][..4], [255, 0, 0, 255], "row {y}");
        assert_eq!(rgba[(y * 5) * 4..][..4], [0, 0, 0, 255], "row {y}");
    }
    assert!(decode_level(BcFormat::Bc1, 5, 3, &data[..8]).is_none());
}

#[test]
fn huge_sizes_do_not_overflow() {
    assert_eq!(BcFormat::Bc7.level_bytes(u32::MAX, u32::MAX), usize::MAX);
    assert!(decode_level(BcFormat::Bc7, u32::MAX, u32::MAX, &[]).is_none());
    assert!(decode_level(BcFormat::Bc1, MAX_SIDE * 2, 4, &[]).is_none());
}
