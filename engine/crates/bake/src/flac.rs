//! Pure-Rust lossless FLAC encoder (RFC 9639) for offline audio baking.
//!
//! Supports 16-bit mono and stereo PCM at arbitrary sample rates (including
//! non-standard retail disc rates such as 44101 or 48002 Hz). Uses fixed
//! linear predictors (orders 0..=4), mid-side vs independent stereo selection,
//! Rice/Rice2 residual partitioning, verbatim fallback, and full STREAMINFO
//! MD5 + frame CRC-8/CRC-16 checksums.

use anyhow::{ensure, Result};

const BLOCK_SIZE: usize = 4096;

/// Encode 16-bit interleaved PCM (1 or 2 channels) to a seekable, bit-exact
/// FLAC byte stream.
pub fn encode_s16(pcm: &[i16], rate: u32, channels: u8) -> Result<Vec<u8>> {
    ensure!(
        channels == 1 || channels == 2,
        "FLAC encoder supports 1 or 2 channels, got {channels}"
    );
    let ch = usize::from(channels);
    ensure!(
        pcm.len().is_multiple_of(ch),
        "PCM sample count {} is not a multiple of channel count {ch}",
        pcm.len()
    );
    ensure!(
        (1..=655_350).contains(&rate),
        "sample rate {rate} out of FLAC STREAMINFO range"
    );

    let total_frames = pcm.len() / ch;
    let md5 = md5_s16_le(pcm);

    let mut out = Vec::with_capacity(pcm.len() + 64);
    out.extend_from_slice(b"fLaC");

    // STREAMINFO metadata block (last = 1, type = 0, length = 34).
    out.push(0x80);
    out.extend_from_slice(&[0x00, 0x00, 0x22]);
    let block_u16 = (BLOCK_SIZE as u16).to_be_bytes();
    out.extend_from_slice(&block_u16); // min block size
    out.extend_from_slice(&block_u16); // max block size
    out.extend_from_slice(&[0, 0, 0]); // min frame size (unknown)
    out.extend_from_slice(&[0, 0, 0]); // max frame size (unknown)

    // 20-bit sample rate | 3-bit (channels - 1) | 5-bit (bps - 1 = 15) | 36-bit total_frames
    let mut packed: u64 = 0;
    packed |= (u64::from(rate) & 0xF_FFFF) << 44;
    packed |= (u64::from(channels - 1) & 0x7) << 41;
    packed |= (15u64 & 0x1F) << 36;
    packed |= (total_frames as u64) & 0xF_FFFF_FFFF;
    out.extend_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&md5);

    let mut ch0 = Vec::with_capacity(BLOCK_SIZE);
    let mut ch1 = Vec::with_capacity(BLOCK_SIZE);
    let mut mid = Vec::with_capacity(BLOCK_SIZE);
    let mut side = Vec::with_capacity(BLOCK_SIZE);

    let mut frame_index: u64 = 0;
    let mut offset = 0usize;
    while offset < total_frames {
        let bs = (total_frames - offset).min(BLOCK_SIZE);
        if ch == 1 {
            ch0.clear();
            for i in 0..bs {
                ch0.push(i32::from(pcm[offset + i]));
            }
            let frame = encode_frame(&[(&ch0, 16)], 0b0000, rate, frame_index);
            out.extend_from_slice(&frame);
        } else {
            ch0.clear();
            ch1.clear();
            mid.clear();
            side.clear();
            for i in 0..bs {
                let l = i32::from(pcm[(offset + i) * 2]);
                let r = i32::from(pcm[(offset + i) * 2 + 1]);
                ch0.push(l);
                ch1.push(r);
                mid.push((l + r) >> 1);
                side.push(l - r);
            }
            let indep = encode_frame(&[(&ch0, 16), (&ch1, 16)], 0b0001, rate, frame_index);
            let ms = encode_frame(&[(&mid, 16), (&side, 17)], 0b1010, rate, frame_index);
            if ms.len() < indep.len() {
                out.extend_from_slice(&ms);
            } else {
                out.extend_from_slice(&indep);
            }
        }
        offset += bs;
        frame_index += 1;
    }

    Ok(out)
}

fn encode_frame(
    channels: &[(&[i32], u32)],
    channel_assignment: u8,
    rate: u32,
    frame_index: u64,
) -> Vec<u8> {
    let bs = channels[0].0.len();
    let mut header = Vec::with_capacity(16);
    // Sync code 0xFFF8 (fixed blocksize strategy = 0).
    header.push(0xFF);
    header.push(0xF8);

    let bs_code: u8 = match bs {
        192 => 0b0001,
        576 => 0b0010,
        1152 => 0b0011,
        2304 => 0b0100,
        4608 => 0b0101,
        256 => 0b1000,
        512 => 0b1001,
        1024 => 0b1010,
        2048 => 0b1011,
        4096 => 0b1100,
        8192 => 0b1101,
        16384 => 0b1110,
        32768 => 0b1111,
        n if n <= 256 => 0b0110,
        _ => 0b0111,
    };
    let sr_code: u8 = match rate {
        88_200 => 0b0001,
        176_400 => 0b0010,
        192_000 => 0b0011,
        8_000 => 0b0100,
        16_000 => 0b0101,
        22_050 => 0b0110,
        24_000 => 0b0111,
        32_000 => 0b1000,
        44_100 => 0b1001,
        48_000 => 0b1010,
        96_000 => 0b1011,
        r if r <= 65_535 => 0b1101,
        _ => 0b0000,
    };
    header.push((bs_code << 4) | sr_code);
    // Channel assignment (4 bits) | sample size 16-bit (0b100, 3 bits) | reserved 0 (1 bit).
    header.push((channel_assignment << 4) | (0b100 << 1));

    write_utf8_u64(&mut header, frame_index);
    if bs_code == 0b0110 {
        header.push((bs - 1) as u8);
    } else if bs_code == 0b0111 {
        header.extend_from_slice(&((bs - 1) as u16).to_be_bytes());
    }
    if sr_code == 0b1101 {
        header.extend_from_slice(&(rate as u16).to_be_bytes());
    }
    let crc = crc8(&header);
    header.push(crc);

    let mut bw = BitWriter::with_capacity(header.len() + bs * channels.len() * 2 + 4);
    bw.buf.extend_from_slice(&header);
    for &(samples, bps) in channels {
        encode_subframe(&mut bw, samples, bps);
    }
    bw.align_to_byte();
    let crc16_val = crc16(&bw.buf);
    bw.buf.extend_from_slice(&crc16_val.to_be_bytes());
    bw.buf
}

fn encode_subframe(bw: &mut BitWriter, samples: &[i32], bps: u32) {
    let n = samples.len();
    if n == 0 {
        return;
    }
    // Constant subframe check.
    let first = samples[0];
    if samples.iter().all(|&s| s == first) {
        // 0 padding | 000000 CONSTANT | 0 no wasted bits
        bw.write_bits(0, 8);
        bw.write_signed(i64::from(first), bps);
        return;
    }

    // Evaluate fixed linear predictors of order 0..=4 and pick the lowest residual energy.
    let max_order = 4.min(n.saturating_sub(1));
    let mut best_order = 0usize;
    let mut best_sum = u64::MAX;
    let mut best_res: Vec<i64> = Vec::new();
    let mut cand_res: Vec<i64> = Vec::with_capacity(n);

    for order in 0..=max_order {
        cand_res.clear();
        let mut sum: u64 = 0;
        for i in order..n {
            let s0 = i64::from(samples[i]);
            let pred = match order {
                0 => 0,
                1 => i64::from(samples[i - 1]),
                2 => 2 * i64::from(samples[i - 1]) - i64::from(samples[i - 2]),
                3 => {
                    3 * i64::from(samples[i - 1]) - 3 * i64::from(samples[i - 2])
                        + i64::from(samples[i - 3])
                }
                4 => {
                    4 * i64::from(samples[i - 1]) - 6 * i64::from(samples[i - 2])
                        + 4 * i64::from(samples[i - 3])
                        - i64::from(samples[i - 4])
                }
                _ => unreachable!(),
            };
            let r = s0 - pred;
            sum = sum.saturating_add(r.unsigned_abs());
            cand_res.push(r);
        }
        if sum < best_sum {
            best_sum = sum;
            best_order = order;
            std::mem::swap(&mut best_res, &mut cand_res);
        }
    }

    // Find best Rice partition order and compare against verbatim size.
    let verbatim_bits = 8 + (n as u64) * u64::from(bps);
    if let Some(plan) = plan_rice(&best_res, n, best_order) {
        let fixed_bits = 8 + (best_order as u64) * u64::from(bps) + plan.total_bits;
        if fixed_bits < verbatim_bits {
            // Subframe header: 0 | 001xxx FIXED (8 + order) | 0 no wasted bits
            let stype = (0b001000u64) | (best_order as u64);
            bw.write_bits(stype << 1, 8);
            for &s in &samples[..best_order] {
                bw.write_signed(i64::from(s), bps);
            }
            write_rice(bw, &best_res, &plan);
            return;
        }
    }

    // Verbatim fallback: 0 | 000001 VERBATIM | 0 no wasted bits
    bw.write_bits(0b0000_0010, 8);
    for &s in samples {
        bw.write_signed(i64::from(s), bps);
    }
}

struct RicePlan {
    use_rice2: bool,
    porder: u32,
    params: Vec<u32>,
    part_lens: Vec<usize>,
    total_bits: u64,
}

fn zigzag(r: i64) -> u64 {
    if r >= 0 {
        (r as u64) << 1
    } else {
        ((-r) as u64 * 2) - 1
    }
}

fn plan_rice(residuals: &[i64], block_size: usize, pred_order: usize) -> Option<RicePlan> {
    // Choose RICE (4-bit param, max 14) or RICE2 (5-bit param, max 30).
    let max_u = residuals.iter().map(|&r| zigzag(r)).max().unwrap_or(0);
    let use_rice2 = max_u > (1u64 << 22);
    let max_k: u32 = if use_rice2 { 30 } else { 14 };
    let param_bits: u64 = if use_rice2 { 5 } else { 4 };

    let mut best: Option<RicePlan> = None;
    for porder in 0..=4u32 {
        let partitions = 1usize << porder;
        if !block_size.is_multiple_of(partitions) {
            continue;
        }
        let part_size = block_size / partitions;
        if part_size <= pred_order {
            continue;
        }
        let mut params = Vec::with_capacity(partitions);
        let mut part_lens = Vec::with_capacity(partitions);
        // 2-bit coding method + 4-bit partition order
        let mut total_bits: u64 = 6;
        let mut idx = 0usize;
        let mut valid = true;

        for p in 0..partitions {
            let len = if p == 0 {
                part_size - pred_order
            } else {
                part_size
            };
            let slice = &residuals[idx..idx + len];
            idx += len;
            part_lens.push(len);

            let mut best_k = 0u32;
            let mut best_pbits = u64::MAX;
            // Quick estimate for starting k, then search neighbors plus full range if small.
            let sum_u: u64 = slice.iter().map(|&r| zigzag(r)).sum();
            let mean = sum_u / (len.max(1) as u64);
            let est_k = if mean == 0 {
                0
            } else {
                (63 - mean.leading_zeros()).min(max_k)
            };
            let lo = est_k.saturating_sub(2);
            let hi = (est_k + 2).min(max_k);
            for k in lo..=hi {
                let mut bits: u64 = param_bits;
                let mut ok = true;
                for &r in slice {
                    let q = zigzag(r) >> k;
                    if q > 65_535 {
                        ok = false;
                        break;
                    }
                    bits = bits.saturating_add(q + 1 + u64::from(k));
                }
                if ok && bits < best_pbits {
                    best_pbits = bits;
                    best_k = k;
                }
            }
            if best_pbits == u64::MAX {
                valid = false;
                break;
            }
            params.push(best_k);
            total_bits = total_bits.saturating_add(best_pbits);
        }

        if valid && best.as_ref().is_none_or(|b| total_bits < b.total_bits) {
            best = Some(RicePlan {
                use_rice2,
                porder,
                params,
                part_lens,
                total_bits,
            });
        }
    }
    best
}

fn write_rice(bw: &mut BitWriter, residuals: &[i64], plan: &RicePlan) {
    bw.write_bits(u64::from(plan.use_rice2), 2);
    bw.write_bits(u64::from(plan.porder), 4);
    let param_bits = if plan.use_rice2 { 5 } else { 4 };
    let mut idx = 0usize;
    for (&k, &len) in plan.params.iter().zip(plan.part_lens.iter()) {
        bw.write_bits(u64::from(k), param_bits);
        let mask = if k == 0 { 0 } else { (1u64 << k) - 1 };
        for &r in &residuals[idx..idx + len] {
            let u = zigzag(r);
            let q = u >> k;
            bw.write_unary(q as usize);
            if k > 0 {
                bw.write_bits(u & mask, k);
            }
        }
        idx += len;
    }
}

struct BitWriter {
    buf: Vec<u8>,
    acc: u64,
    bits: u32,
}

impl BitWriter {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
            acc: 0,
            bits: 0,
        }
    }

    fn write_bits(&mut self, val: u64, n: u32) {
        if n == 0 {
            return;
        }
        let mask = if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
        self.acc = (self.acc << n) | (val & mask);
        self.bits += n;
        while self.bits >= 8 {
            self.bits -= 8;
            self.buf.push((self.acc >> self.bits) as u8);
        }
    }

    fn write_signed(&mut self, val: i64, n: u32) {
        let mask = (1u64 << n) - 1;
        self.write_bits((val as u64) & mask, n);
    }

    fn write_unary(&mut self, mut zeros: usize) {
        while zeros >= 32 {
            self.write_bits(0, 32);
            zeros -= 32;
        }
        if zeros > 0 {
            self.write_bits(0, zeros as u32);
        }
        self.write_bits(1, 1);
    }

    fn align_to_byte(&mut self) {
        if self.bits > 0 {
            let pad = 8 - self.bits;
            self.write_bits(0, pad);
        }
    }
}

fn write_utf8_u64(out: &mut Vec<u8>, v: u64) {
    if v < 0x80 {
        out.push(v as u8);
    } else if v < 0x800 {
        out.push(0xC0 | ((v >> 6) as u8));
        out.push(0x80 | ((v & 0x3F) as u8));
    } else if v < 0x10000 {
        out.push(0xE0 | ((v >> 12) as u8));
        out.push(0x80 | (((v >> 6) & 0x3F) as u8));
        out.push(0x80 | ((v & 0x3F) as u8));
    } else if v < 0x20_0000 {
        out.push(0xF0 | ((v >> 18) as u8));
        out.push(0x80 | (((v >> 12) & 0x3F) as u8));
        out.push(0x80 | (((v >> 6) & 0x3F) as u8));
        out.push(0x80 | ((v & 0x3F) as u8));
    } else if v < 0x400_0000 {
        out.push(0xF8 | ((v >> 24) as u8));
        out.push(0x80 | (((v >> 18) & 0x3F) as u8));
        out.push(0x80 | (((v >> 12) & 0x3F) as u8));
        out.push(0x80 | (((v >> 6) & 0x3F) as u8));
        out.push(0x80 | ((v & 0x3F) as u8));
    } else {
        out.push(0xFC | ((v >> 30) as u8));
        out.push(0x80 | (((v >> 24) & 0x3F) as u8));
        out.push(0x80 | (((v >> 18) & 0x3F) as u8));
        out.push(0x80 | (((v >> 12) & 0x3F) as u8));
        out.push(0x80 | (((v >> 6) & 0x3F) as u8));
        out.push(0x80 | ((v & 0x3F) as u8));
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc: u8 = 0;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// RFC 1321 MD5 over interleaved little-endian 16-bit PCM bytes.
fn md5_s16_le(pcm: &[i16]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let byte_len = (pcm.len() as u64) * 2;
    let mut block = [0u8; 64];
    let mut bpos = 0usize;

    let process = |st: &mut [u32; 4], blk: &[u8; 64]| {
        let mut m = [0u32; 16];
        for (word, chunk) in m.iter_mut().zip(blk.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*chunk);
        }
        let [mut a, mut b, mut c, mut d] = *st;
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        st[0] = st[0].wrapping_add(a);
        st[1] = st[1].wrapping_add(b);
        st[2] = st[2].wrapping_add(c);
        st[3] = st[3].wrapping_add(d);
    };

    for &sample in pcm {
        for byte in sample.to_le_bytes() {
            block[bpos] = byte;
            bpos += 1;
            if bpos == 64 {
                process(&mut state, &block);
                bpos = 0;
            }
        }
    }
    block[bpos] = 0x80;
    bpos += 1;
    if bpos > 56 {
        block[bpos..64].fill(0);
        process(&mut state, &block);
        bpos = 0;
    }
    block[bpos..56].fill(0);
    block[56..64].copy_from_slice(&(byte_len * 8).to_le_bytes());
    process(&mut state, &block);

    let mut digest = [0u8; 16];
    for (i, w) in state.iter().enumerate() {
        digest[i * 4..(i + 1) * 4].copy_from_slice(&w.to_le_bytes());
    }
    digest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_via_ffmpeg(flac_bytes: &[u8], channels: u8) -> Vec<i16> {
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};
        let mut child = Command::new(crate::ogg::ffmpeg_bin())
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "flac",
                "-i",
                "pipe:0",
                "-ac",
            ])
            .arg(channels.to_string())
            .args(["-f", "s16le", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn ffmpeg");
        let mut stdin = child.stdin.take().unwrap();
        let data = flac_bytes.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&data));
        let mut raw = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut raw).unwrap();
        writer.join().unwrap().unwrap();
        let mut err = String::new();
        let _ = child.stderr.take().unwrap().read_to_string(&mut err);
        let status = child.wait().unwrap();
        assert!(status.success(), "ffmpeg decode failed: {err}");
        raw.as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect()
    }

    /// Parse sample_rate, channels, bps, total_frames from a FLAC STREAMINFO header.
    fn parse_streaminfo(buf: &[u8]) -> (u32, u8, u8, usize) {
        assert!(buf.len() >= 42 && &buf[..4] == b"fLaC");
        assert_eq!(buf[4] & 0x7F, 0, "first metadata block must be STREAMINFO");
        let packed = u64::from_be_bytes(buf[18..26].try_into().unwrap());
        let rate = ((packed >> 44) & 0xF_FFFF) as u32;
        let channels = (((packed >> 41) & 0x7) + 1) as u8;
        let bps = (((packed >> 36) & 0x1F) + 1) as u8;
        let frames = (packed & 0xF_FFFF_FFFF) as usize;
        (rate, channels, bps, frames)
    }

    #[test]
    fn stereo_roundtrip_matches_original_samples_including_extremes_and_odd_rate() {
        if !crate::ogg::have_ffmpeg() {
            eprintln!("SKIP: no ffmpeg");
            return;
        }
        // Mix of silence, ramps, stereo sine waves, noise-like spikes, and i16 extremes.
        let frames = 9000usize; // > 2 full 4096-frame blocks + short tail block
        let mut pcm = Vec::with_capacity(frames * 2);
        let mut rng: u32 = 0x1234_5678;
        for i in 0..frames {
            let (l, r) = if i < 512 {
                (0i16, 0i16)
            } else if i < 600 {
                (i16::MIN, i16::MAX)
            } else if i < 5000 {
                let t = i as f64 / 48002.0;
                let a = (20000.0 * (t * 440.0 * std::f64::consts::TAU).sin()) as i16;
                let b = (18000.0 * (t * 660.0 * std::f64::consts::TAU).cos()) as i16;
                (a, b)
            } else {
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let a = (rng >> 16) as i16;
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let b = (rng >> 16) as i16;
                (a, b)
            };
            pcm.push(l);
            pcm.push(r);
        }

        // Test non-standard retail disc rate (48002 Hz) as well as 44100 Hz.
        for rate in [44_100u32, 48_002u32] {
            let encoded = encode_s16(&pcm, rate, 2).expect("encode_s16");
            assert_eq!(parse_streaminfo(&encoded), (rate, 2, 16, frames));
            let decoded = decode_via_ffmpeg(&encoded, 2);
            assert_eq!(decoded, pcm, "sample mismatch at rate {rate}");
            if audio::Audio::backend_compiled() {
                let tmp = std::env::temp_dir().join(format!(
                    "openbf-flac-kira-{}-{rate}.flac",
                    std::process::id()
                ));
                std::fs::write(&tmp, &encoded).unwrap();
                let clip = audio::decode(&tmp);
                let _ = std::fs::remove_file(&tmp);
                let clip = clip.expect("runtime audio::decode must accept pure-Rust FLAC");
                assert_eq!(clip.frames(), frames);
                assert_eq!(clip.sample_rate(), rate);
                assert!(clip.has_signal());
            }
        }
    }

    #[test]
    fn mono_roundtrip_is_deterministic_and_exact() {
        if !crate::ogg::have_ffmpeg() {
            eprintln!("SKIP: no ffmpeg");
            return;
        }
        let pcm: Vec<i16> = (0..5000)
            .map(|i| (12000.0 * (i as f64 * 0.05).sin()) as i16)
            .collect();
        let a = encode_s16(&pcm, 22_050, 1).unwrap();
        let b = encode_s16(&pcm, 22_050, 1).unwrap();
        assert_eq!(a, b);
        assert_eq!(parse_streaminfo(&a), (22_050, 1, 16, 5000));
        let dec = decode_via_ffmpeg(&a, 1);
        assert_eq!(dec, pcm);
    }

    #[test]
    fn md5_matches_rfc1321_empty_vector() {
        assert_eq!(
            md5_s16_le(&[]),
            [
                0xd4, 0x1d, 0x8c, 0xd9, 0x8f, 0x00, 0xb2, 0x04, 0xe9, 0x80, 0x09, 0x98, 0xec, 0xf8,
                0x42, 0x7e
            ]
        );
    }

    #[test]
    fn real_music_files_roundtrip_bit_exact_when_env_set() {
        let Ok(root) = std::env::var("OPENBF_REAL_FLAC_DIR") else {
            return;
        };
        if !crate::ogg::have_ffmpeg() {
            return;
        }
        let mut files = Vec::new();
        fn collect(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            let mut entries: Vec<_> = rd.filter_map(Result::ok).map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                if p.is_dir() {
                    collect(&p, out);
                } else if p.extension().and_then(|e| e.to_str()) == Some("flac") {
                    out.push(p);
                }
            }
        }
        collect(std::path::Path::new(&root), &mut files);
        assert!(!files.is_empty(), "no .flac files found under {root}");

        let mut total_ffmpeg: u64 = 0;
        let mut total_rust: u64 = 0;
        let mut checked = 0usize;
        // Sample 10 files spread across the whole music library.
        let step = (files.len() / 10).max(1);
        for path in files.iter().step_by(step).take(10) {
            let orig_bytes = std::fs::read(path).unwrap();
            let (rate, channels, bps, frames) = parse_streaminfo(&orig_bytes);
            assert_eq!(channels, 2);
            assert_eq!(bps, 16);
            let pcm = decode_via_ffmpeg(&orig_bytes, 2);
            assert_eq!(pcm.len(), frames * 2);

            let reencoded = encode_s16(&pcm, rate, 2).unwrap();
            assert_eq!(parse_streaminfo(&reencoded), (rate, 2, 16, frames));
            let redecoded = decode_via_ffmpeg(&reencoded, 2);
            assert_eq!(redecoded, pcm, "sample mismatch on {}", path.display());

            total_ffmpeg += orig_bytes.len() as u64;
            total_rust += reencoded.len() as u64;
            checked += 1;
        }
        eprintln!(
            "real FLAC roundtrip: {checked} files bit-exact; ffmpeg={} B, rust={} B ({:.3}x)",
            total_ffmpeg,
            total_rust,
            total_rust as f64 / total_ffmpeg as f64
        );
    }
}
