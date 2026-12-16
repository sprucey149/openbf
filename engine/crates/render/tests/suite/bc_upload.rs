//! Headless GPU test for BC textures (HD packs): a synthetic block chain
//! drawn on a quad, uploaded as blocks and again through the forced CPU
//! decode (`Renderer::set_bc_cpu_decode`, the path an adapter without
//! TEXTURE_COMPRESSION_BC takes). The two frames must agree within one
//! 8-bit step. Ignored by default - needs a real adapter. It fails on an
//! adapter without BC unless OPENBF_BC_SKIP_OK=1 is set.
//!   scripts/gpu_tests.sh --render bc_upload

use glam::Mat4;
use render::{BcFormat, Camera, DrawCmd, Renderer, TextureDesc};

use crate::common::{tex_desc, view_quad};

/// Frame and texture side: one texel a pixel, near enough.
const SIDE: u32 = 128;

/// BC1 colour (also the colour half of BC3) is a 1/3, 2/3 mix whose rounding
/// the format leaves to the hardware. The decoder takes the exact mix; the
/// NVIDIA RTX 4000 Ada mixes on the 5- and 6-bit ends its own way and lands
/// up to 6 steps off in this frame (card ISSUE-198). BC3 alpha matched exactly.
const BC1_ROUNDING: u8 = 8;

/// A small fixed generator, so the blocks are the same every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    fn bits128(&mut self) -> u128 {
        u128::from(self.next()) << 64 | u128::from(self.next())
    }
}

/// One BC7 block of mode `i % 8` with partition `i / 8 % 64` and random
/// everything else, so a level covers every mode and partition.
fn bc7_block(rng: &mut Lcg, i: usize) -> [u8; 16] {
    let m = (i % 8) as u32;
    let pb = [4, 6, 6, 6, 0, 0, 0, 6][m as usize];
    let p = (i / 8 % 64) as u128 & ((1 << pb) - 1);
    let head = m + 1 + pb;
    let v = rng.bits128() << head | p << (m + 1) | 1 << m;
    v.to_le_bytes()
}

/// A full chain of `format` blocks for a `SIDE x SIDE` texture, down to 1x1.
fn chain(format: BcFormat, seed: u64) -> Vec<Vec<u8>> {
    let mut rng = Lcg(seed);
    let mut levels = Vec::new();
    let mut side = SIDE;
    loop {
        let blocks = format.level_bytes(side, side) / format.block_bytes();
        let mut level = Vec::with_capacity(format.level_bytes(side, side));
        for i in 0..blocks {
            match format {
                BcFormat::Bc7 => level.extend(bc7_block(&mut rng, i)),
                _ => level.extend(rng.bits128().to_le_bytes()[..format.block_bytes()].iter()),
            }
        }
        levels.push(level);
        if side == 1 {
            return levels;
        }
        side /= 2;
    }
}

/// Draw the chain on the view quad; returns the frame and whether it went
/// up as blocks.
fn frame(format: BcFormat, levels: &[Vec<u8>], cpu_decode: bool) -> (Vec<u8>, bool) {
    let mut r = Renderer::new_headless(SIDE, SIDE).expect("headless renderer");
    crate::common::no_fxaa(&mut r);
    r.set_bc_cpu_decode(cpu_decode);
    let mips: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
    let desc = TextureDesc {
        blocks: Some(format),
        display_bytes: false,
        ..tex_desc(SIDE, SIDE, &mips, "bc")
    };
    let tex = r.add_texture(&desc).expect("bc upload");
    let mesh = view_quad(&mut r, -5.0);
    let mut draw = DrawCmd::flat(mesh, [1.0, 1.0, 1.0, 1.0], Mat4::IDENTITY);
    draw.texture = Some(tex);
    r.render(&Camera::default(), &[draw], [0.0, 0.0, 0.0, 1.0])
        .expect("frame");
    let (rgba, _, _) = r.capture_rgba().expect("capture");
    (rgba, r.bc_upload())
}

fn compare(format: BcFormat, seed: u64, tolerance: u8) {
    let levels = chain(format, seed);
    let (blocks, gpu) = frame(format, &levels, false);
    let (decoded, cpu_gpu) = frame(format, &levels, true);
    assert!(!cpu_gpu, "the forced decode must not upload blocks");
    let adapter = Renderer::new_headless(4, 4)
        .expect("adapter")
        .adapter_info()
        .clone();
    eprintln!(
        "{format:?} on {} ({:?}): {}",
        adapter.name,
        adapter.backend,
        if gpu {
            "blocks uploaded as BC"
        } else {
            "SKIPPED block path: no TEXTURE_COMPRESSION_BC, both frames CPU-decoded"
        }
    );
    assert!(
        gpu || std::env::var_os("OPENBF_BC_SKIP_OK").is_some_and(|v| v == "1"),
        "no TEXTURE_COMPRESSION_BC: the block path did not run (set OPENBF_BC_SKIP_OK=1 to allow)"
    );
    let worst = blocks
        .iter()
        .zip(&decoded)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    let moved = blocks.iter().zip(&decoded).filter(|(a, b)| a != b).count();
    eprintln!(
        "{format:?}: worst channel step {worst}, {moved} of {} bytes differ",
        blocks.len()
    );
    // The frame must carry the texture, not a flat colour.
    let distinct: std::collections::HashSet<_> = blocks
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    assert!(
        distinct.len() > 256,
        "{format:?}: only {} colours drawn",
        distinct.len()
    );
    assert!(
        worst <= tolerance,
        "{format:?}: block upload and CPU decode differ by {worst} (allowed {tolerance})"
    );
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn bc7_blocks_match_cpu_decode() {
    // BC7 weights are exact in the format: one step for filtering only.
    compare(BcFormat::Bc7, 7, 1);
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn bc3_blocks_match_cpu_decode() {
    compare(BcFormat::Bc3, 3, BC1_ROUNDING);
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn bc1_blocks_match_cpu_decode() {
    compare(BcFormat::Bc1, 1, BC1_ROUNDING);
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn bc_texture_off_block_size_is_decoded() {
    // 6x6 is not whole blocks at level 0: wgpu refuses a block texture, so
    // the renderer decodes it whatever the adapter.
    let mut r = Renderer::new_headless(8, 8).expect("headless renderer");
    let levels = [
        vec![0xFFu8; BcFormat::Bc7.level_bytes(6, 6)],
        vec![0xFF; 16],
        vec![0xFF; 16],
    ];
    let mips: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
    r.add_texture(&bc7(tex_desc(6, 6, &mips, "odd")))
        .expect("odd-size bc upload");
    // A short level is refused, not uploaded.
    let short = [&levels[0][..16]];
    assert!(r
        .add_texture(&bc7(tex_desc(6, 6, &short, "short")))
        .is_err());
}

fn bc7(desc: TextureDesc<'_>) -> TextureDesc<'_> {
    TextureDesc {
        blocks: Some(BcFormat::Bc7),
        ..desc
    }
}
