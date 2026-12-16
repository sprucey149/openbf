//! BC1, BC3 and BC7 texture blocks for HD packs: level sizes, the wgpu
//! formats, and a CPU decoder to RGBA8 for adapters without
//! TEXTURE_COMPRESSION_BC (some GL drivers, ARM).
//!
//! Written from the published block rules: BC1 and BC3 as in S3TC
//! (DXT1, DXT5), BC7 as in BPTC. Every block is 4x4 texels, row by row.

/// A block-compressed layout the renderer can upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BcFormat {
    /// 8 bytes a block: two RGB565 ends, 2-bit indices, punch-through alpha.
    Bc1,
    /// 16 bytes a block: an 8-bit alpha ramp, then a four-colour BC1 block.
    Bc3,
    /// 16 bytes a block: eight modes, up to three subsets.
    Bc7,
}

/// Texels on one side of a block.
pub const BLOCK: u32 = 4;

/// The widest side a BC texture may have (the wgpu default 2D limit).
/// Larger files are refused, so sizes cannot overflow.
pub const MAX_SIDE: u32 = 16384;

impl BcFormat {
    pub const fn block_bytes(self) -> usize {
        match self {
            Self::Bc1 => 8,
            Self::Bc3 | Self::Bc7 => 16,
        }
    }

    /// Bytes of one `w x h` level: whole blocks, rounded up. usize::MAX
    /// when that overflows, so no real level matches it.
    pub fn level_bytes(self, w: u32, h: u32) -> usize {
        (w.div_ceil(BLOCK) as usize)
            .checked_mul(h.div_ceil(BLOCK) as usize)
            .and_then(|n| n.checked_mul(self.block_bytes()))
            .unwrap_or(usize::MAX)
    }

    pub fn wgpu(self, srgb: bool) -> wgpu::TextureFormat {
        use wgpu::TextureFormat as F;
        match (self, srgb) {
            (Self::Bc1, false) => F::Bc1RgbaUnorm,
            (Self::Bc1, true) => F::Bc1RgbaUnormSrgb,
            (Self::Bc3, false) => F::Bc3RgbaUnorm,
            (Self::Bc3, true) => F::Bc3RgbaUnormSrgb,
            (Self::Bc7, false) => F::Bc7RgbaUnorm,
            (Self::Bc7, true) => F::Bc7RgbaUnormSrgb,
        }
    }
}

/// The size a level occupies on the GPU: rounded up to whole blocks. A
/// copy into a block texture covers this, not the visible size.
pub fn physical_extent(w: u32, h: u32) -> (u32, u32) {
    (w.div_ceil(BLOCK) * BLOCK, h.div_ceil(BLOCK) * BLOCK)
}

/// wgpu creates a block texture only when level 0 is whole blocks; the
/// smaller levels may be any size. Otherwise the texture is decoded.
pub fn gpu_size_ok(w: u32, h: u32) -> bool {
    w > 0 && h > 0 && w.is_multiple_of(BLOCK) && h.is_multiple_of(BLOCK)
}

/// Decode one `w x h` level to tightly packed RGBA8, cropping the blocks
/// that run past the edge. None when `data` is not exactly the level or a
/// side is over MAX_SIDE.
pub fn decode_level(format: BcFormat, w: u32, h: u32, data: &[u8]) -> Option<Vec<u8>> {
    if w > MAX_SIDE || h > MAX_SIDE || data.len() != format.level_bytes(w, h) {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let bw = w.div_ceil(4);
    let mut out = vec![0u8; w * h * 4];
    for (b, block) in data.chunks_exact(format.block_bytes()).enumerate() {
        let texels = decode_block(format, block);
        let (x0, y0) = (b % bw * 4, b / bw * 4);
        for (i, texel) in texels.iter().enumerate() {
            let (x, y) = (x0 + i % 4, y0 + i / 4);
            if x < w && y < h {
                let at = (y * w + x) * 4;
                out[at..at + 4].copy_from_slice(texel);
            }
        }
    }
    Some(out)
}

/// Decode one block (`format.block_bytes()` long) to its 16 texels.
pub fn decode_block(format: BcFormat, block: &[u8]) -> [[u8; 4]; 16] {
    match format {
        BcFormat::Bc1 => bc1(block, false),
        BcFormat::Bc3 => {
            let mut out = bc1(&block[8..16], true);
            for (texel, a) in out.iter_mut().zip(bc3_alpha(&block[0..8])) {
                texel[3] = a;
            }
            out
        }
        BcFormat::Bc7 => bc7(block.try_into().expect("16-byte block")),
    }
}

fn rgb565(c: u16) -> [u32; 3] {
    let (r, g, b) = (
        u32::from(c >> 11),
        u32::from(c >> 5 & 63),
        u32::from(c & 31),
    );
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}

/// A BC1 colour block. `four` forces the four-colour ramp (the colour half
/// of BC3); plain BC1 switches to three colours plus transparent black when
/// the first end is not greater than the second.
fn bc1(block: &[u8], four: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (e0, e1) = (rgb565(c0), rgb565(c1));
    let mix = |f: fn(u32, u32) -> u32| {
        [
            f(e0[0], e1[0]) as u8,
            f(e0[1], e1[1]) as u8,
            f(e0[2], e1[2]) as u8,
            255,
        ]
    };
    let end = |e: [u32; 3]| [e[0] as u8, e[1] as u8, e[2] as u8, 255];
    let palette = if four || c0 > c1 {
        [
            end(e0),
            end(e1),
            mix(|a, b| (2 * a + b) / 3),
            mix(|a, b| (a + 2 * b) / 3),
        ]
    } else {
        [end(e0), end(e1), mix(|a, b| (a + b) / 2), [0, 0, 0, 0]]
    };
    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    std::array::from_fn(|i| palette[(bits >> (2 * i) & 3) as usize])
}

/// The alpha half of a BC3 block: two 8-bit ends, then 3-bit indices.
fn bc3_alpha(block: &[u8]) -> [u8; 16] {
    let (a0, a1) = (u32::from(block[0]), u32::from(block[1]));
    let mut ramp = [0u32; 8];
    ramp[0] = a0;
    ramp[1] = a1;
    if a0 > a1 {
        for (i, v) in ramp.iter_mut().enumerate().skip(2) {
            let i = i as u32;
            *v = ((8 - i) * a0 + (i - 1) * a1) / 7;
        }
    } else {
        for (i, v) in ramp.iter_mut().enumerate().take(6).skip(2) {
            let i = i as u32;
            *v = ((6 - i) * a0 + (i - 1) * a1) / 5;
        }
        ramp[6] = 0;
        ramp[7] = 255;
    }
    let mut bits = 0u64;
    for (i, b) in block[2..8].iter().enumerate() {
        bits |= u64::from(*b) << (8 * i);
    }
    std::array::from_fn(|i| ramp[(bits >> (3 * i) & 7) as usize] as u8)
}

/// One BC7 mode's field widths.
#[derive(Clone, Copy)]
pub(crate) struct Mode {
    /// Subsets.
    pub ns: usize,
    /// Partition bits.
    pub pb: u32,
    /// Rotation bits.
    pub rb: u32,
    /// Index selection bits.
    pub isb: u32,
    /// Colour bits per channel per end, before p-bits.
    pub cb: u32,
    /// Alpha bits per end, before p-bits (0: opaque).
    pub ab: u32,
    /// One p-bit per end.
    pub epb: bool,
    /// One p-bit per subset, shared by its two ends.
    pub spb: bool,
    /// Primary index bits.
    pub ib: u32,
    /// Secondary index bits (0: none).
    pub ib2: u32,
}

const fn mode(f: (usize, u32, u32, u32, u32, u32, bool, bool, u32, u32)) -> Mode {
    let (ns, pb, rb, isb, cb, ab, epb, spb, ib, ib2) = f;
    Mode {
        ns,
        pb,
        rb,
        isb,
        cb,
        ab,
        epb,
        spb,
        ib,
        ib2,
    }
}

pub(crate) const MODES: [Mode; 8] = [
    mode((3, 4, 0, 0, 4, 0, true, false, 3, 0)),
    mode((2, 6, 0, 0, 6, 0, false, true, 3, 0)),
    mode((3, 6, 0, 0, 5, 0, false, false, 2, 0)),
    mode((2, 6, 0, 0, 7, 0, true, false, 2, 0)),
    mode((1, 0, 2, 1, 5, 6, false, false, 2, 3)),
    mode((1, 0, 2, 0, 7, 8, false, false, 2, 2)),
    mode((1, 0, 0, 0, 7, 7, true, false, 4, 0)),
    mode((2, 6, 0, 0, 5, 5, true, false, 2, 0)),
];

/// Two-subset partitions: bit i is texel i's subset.
pub(crate) const P2: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800,
    0xFFE8, 0xFF00, 0xFFF0, 0xF000, 0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE,
    0x088C, 0x3110, 0x6666, 0x366C, 0x17E8, 0x0FF0, 0x718E, 0x399C, 0xAAAA, 0xF0F0, 0x5A5A, 0x33CC,
    0x3C3C, 0x55AA, 0x9696, 0xA55A, 0x73CE, 0x13C8, 0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660,
    0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C, 0x9336, 0x9CC6, 0x817E, 0xE718,
    0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];

/// Three-subset partitions, one row of four texels per string.
pub(crate) const P3: [&str; 64] = [
    "0011 0011 0221 2222",
    "0001 0011 2211 2221",
    "0000 2001 2211 2211",
    "0222 0022 0011 0111",
    "0000 0000 1122 1122",
    "0011 0011 0022 0022",
    "0022 0022 1111 1111",
    "0011 0011 2211 2211",
    "0000 0000 1111 2222",
    "0000 1111 1111 2222",
    "0000 1111 2222 2222",
    "0012 0012 0012 0012",
    "0112 0112 0112 0112",
    "0122 0122 0122 0122",
    "0011 0112 1122 1222",
    "0011 2001 2200 2220",
    "0001 0011 0112 1122",
    "0111 0011 2001 2200",
    "0000 1122 1122 1122",
    "0022 0022 0022 1111",
    "0111 0111 0222 0222",
    "0001 0001 2221 2221",
    "0000 0011 0122 0122",
    "0000 1100 2210 2210",
    "0122 0122 0011 0000",
    "0012 0012 1122 2222",
    "0110 1221 1221 0110",
    "0000 0110 1221 1221",
    "0022 1102 1102 0022",
    "0110 0110 2002 2222",
    "0011 0122 0122 0011",
    "0000 2000 2211 2221",
    "0000 0002 1122 1222",
    "0222 0022 0012 0011",
    "0011 0012 0022 0222",
    "0120 0120 0120 0120",
    "0000 1111 2222 0000",
    "0120 1201 2012 0120",
    "0120 2012 1201 0120",
    "0011 2200 1122 0011",
    "0011 1122 2200 0011",
    "0101 0101 2222 2222",
    "0000 0000 2121 2121",
    "0022 1122 0022 1122",
    "0022 0011 0022 0011",
    "0220 1221 0220 1221",
    "0101 2222 2222 0101",
    "0000 2121 2121 2121",
    "0101 0101 0101 2222",
    "0222 0111 0222 0111",
    "0002 1112 0002 1112",
    "0000 2112 2112 2112",
    "0222 0111 0111 0222",
    "0002 1112 1112 0002",
    "0110 0110 0110 2222",
    "0000 0000 2112 2112",
    "0110 0110 2222 2222",
    "0022 0011 0011 0022",
    "0022 1122 1122 0022",
    "0000 0000 0000 2112",
    "0002 0001 0002 0001",
    "0222 1222 0222 1222",
    "0101 2222 2222 2222",
    "0111 2011 2201 2220",
];

/// [`P3`] packed two bits a texel, texel i at bit 2i.
const P3_BITS: [u32; 64] = {
    let mut out = [0u32; 64];
    let mut p = 0;
    while p < 64 {
        let row = P3[p].as_bytes();
        let (mut i, mut t) = (0, 0);
        while i < row.len() {
            if row[i] != b' ' {
                out[p] |= ((row[i] - b'0') as u32) << (2 * t);
                t += 1;
            }
            i += 1;
        }
        p += 1;
    }
    out
};

/// The second subset's anchor texel in a two-subset partition.
pub(crate) const A2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// The second subset's anchor in a three-subset partition.
pub(crate) const A3B: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];

/// The third subset's anchor in a three-subset partition.
pub(crate) const A3C: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

/// Interpolation weights out of 64, by index width.
const W2: [u32; 4] = [0, 21, 43, 64];
const W3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn weight(bits: u32, index: u32) -> u32 {
    match bits {
        2 => W2[index as usize],
        3 => W3[index as usize],
        _ => W4[index as usize],
    }
}

/// Texel `i`'s subset in partition `p` of a mode with `ns` subsets.
pub(crate) fn subset(ns: usize, p: usize, i: usize) -> usize {
    match ns {
        2 => usize::from(P2[p] >> i & 1 == 1),
        3 => (P3_BITS[p] >> (2 * i) & 3) as usize,
        _ => 0,
    }
}

fn is_anchor(ns: usize, p: usize, i: usize) -> bool {
    i == 0
        || (ns == 2 && i == usize::from(A2[p]))
        || (ns == 3 && (i == usize::from(A3B[p]) || i == usize::from(A3C[p])))
}

/// Least-significant-bit-first reader over one block.
struct Bits(u128);

impl Bits {
    fn take(&mut self, n: u32) -> u32 {
        let v = (self.0 & ((1u128 << n) - 1)) as u32;
        self.0 >>= n;
        v
    }
}

/// Widen a `bits`-bit end to 8 bits by repeating its high bits.
fn expand(v: u32, bits: u32) -> u32 {
    let v = v << (8 - bits);
    v | v >> bits
}

fn bc7(block: [u8; 16]) -> [[u8; 4]; 16] {
    let raw = u128::from_le_bytes(block);
    // The mode is the count of zero bits before the first set bit; a
    // block with none of the first eight set is reserved and decodes to 0.
    let Some(m) = (0..8).find(|&m| raw >> m & 1 == 1) else {
        return [[0; 4]; 16];
    };
    let mut bits = Bits(raw >> (m + 1));
    let mode = MODES[m];
    let p = bits.take(mode.pb) as usize;
    let rotation = bits.take(mode.rb);
    let isb = bits.take(mode.isb);
    let ends = 2 * mode.ns;
    let mut ep = [[0u32; 4]; 6];
    for c in 0..3 {
        for e in ep.iter_mut().take(ends) {
            e[c] = bits.take(mode.cb);
        }
    }
    for e in ep.iter_mut().take(ends) {
        e[3] = if mode.ab > 0 { bits.take(mode.ab) } else { 255 };
    }
    let (mut cb, mut ab) = (mode.cb, mode.ab);
    if mode.epb || mode.spb {
        let mut pbit = [0u32; 6];
        if mode.epb {
            for v in pbit.iter_mut().take(ends) {
                *v = bits.take(1);
            }
        } else {
            for s in 0..mode.ns {
                let v = bits.take(1);
                pbit[2 * s] = v;
                pbit[2 * s + 1] = v;
            }
        }
        for (e, pb) in ep.iter_mut().zip(pbit).take(ends) {
            for v in &mut e[..3] {
                *v = *v << 1 | pb;
            }
            if ab > 0 {
                e[3] = e[3] << 1 | pb;
            }
        }
        cb += 1;
        if ab > 0 {
            ab += 1;
        }
    }
    for e in ep.iter_mut().take(ends) {
        for v in &mut e[..3] {
            *v = expand(*v, cb);
        }
        if ab > 0 {
            e[3] = expand(e[3], ab);
        }
    }
    let mut idx = [0u32; 16];
    for (i, v) in idx.iter_mut().enumerate() {
        *v = bits.take(mode.ib - u32::from(is_anchor(mode.ns, p, i)));
    }
    let mut idx2 = [0u32; 16];
    if mode.ib2 > 0 {
        for (i, v) in idx2.iter_mut().enumerate() {
            *v = bits.take(mode.ib2 - u32::from(i == 0));
        }
    }
    std::array::from_fn(|i| {
        let s = subset(mode.ns, p, i);
        let (e0, e1) = (ep[2 * s], ep[2 * s + 1]);
        let ((ci, cbits), (ai, abits)) = if mode.ib2 == 0 {
            ((idx[i], mode.ib), (idx[i], mode.ib))
        } else if isb == 0 {
            ((idx[i], mode.ib), (idx2[i], mode.ib2))
        } else {
            ((idx2[i], mode.ib2), (idx[i], mode.ib))
        };
        let lerp = |c: usize, w: u32| ((64 - w) * e0[c] + w * e1[c] + 32) >> 6;
        let (wc, wa) = (weight(cbits, ci), weight(abits, ai));
        let mut t = [
            lerp(0, wc) as u8,
            lerp(1, wc) as u8,
            lerp(2, wc) as u8,
            lerp(3, wa) as u8,
        ];
        match rotation {
            1 => t.swap(0, 3),
            2 => t.swap(1, 3),
            3 => t.swap(2, 3),
            _ => {}
        }
        t
    })
}

#[cfg(test)]
mod tests;
