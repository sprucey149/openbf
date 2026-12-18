//! Headless GPU test of a visual pack's look data (`render::PackLook`,
//! issue #198 step 9): a synthetic grade that swaps red and
//! blue turns a red patch blue at High, a pack exposure and bloom
//! scale move High, and Medium is byte-identical with or without any of it.
//! Ignored by default: needs a real adapter (`scripts/gpu_tests.sh`).

use crate::common::{headless, pixel, upload_tex, view_quad, N};
use glam::{Mat4, Vec3};
use render::{BloomStyle, Camera, DrawCmd, LightPath, Lighting, Look, PackLook, Renderer};
use std::sync::Arc;

const BACK: [f64; 4] = [0.02, 0.03, 0.05, 1.0];

/// The pack grade: a LUT that swaps red and blue, given as display colours
/// over the 32 cube, as the game hands over a resampled .cube file
/// (game::pack_look; its unit tests read a .cube to this table).
fn swap_grade() -> Arc<Vec<[f32; 3]>> {
    let side = render::tonemap::LUT_SIZE as usize;
    let step = |i: usize| i as f32 / (side - 1) as f32;
    let display: Vec<[f32; 3]> = (0..side * side * side)
        .map(|i| [i / (side * side), (i / side) % side, i % side].map(step))
        .collect();
    Arc::new(render::grade_residuals(&display).expect("32 side"))
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn pack_grade_turns_red_blue_at_high_and_leaves_medium_alone() {
    let mut r = headless();
    r.lighting = Lighting {
        sun_dir: Vec3::new(0.0, 0.0, -1.0),
        sun_color: [0.9, 0.85, 0.8],
        ..Lighting::default()
    };
    let red = upload_tex(&mut r, 1, 1, &[230, 20, 10, 255], "red");
    let white = upload_tex(&mut r, 1, 1, &[255, 255, 255, 255], "white");
    let quad = view_quad(&mut r, -3.0);
    let patch = DrawCmd::textured(quad, red, Mat4::IDENTITY);
    // A small light above white, for the bloom scale.
    let small = Mat4::from_scale(Vec3::new(0.15, 0.15, 1.0));
    let glow = DrawCmd::textured(quad, white, small).with_light(LightPath::Unscaled);
    let frame = |r: &mut Renderer, look: Look, pack: PackLook, draw: DrawCmd| {
        r.set_look(&look);
        r.set_pack_look(pack);
        r.render(&Camera::default(), &[draw], BACK).expect("frame");
        r.capture_rgba().expect("capture").0
    };
    let medium = Look::default();
    let high = Look {
        hdr: true,
        bloom: BloomStyle::Physical(6),
        ..medium
    };
    let pack = PackLook {
        grade: Some(swap_grade()),
        exposure_stops: 1.0,
        bloom_scale: 3.0,
    };
    let grade_only = PackLook {
        grade: Some(swap_grade()),
        ..PackLook::default()
    };
    let none = PackLook::default;

    // Medium: the same bytes with and without the pack, before and after High.
    let medium_plain = frame(&mut r, medium, none(), patch);
    let medium_pack = frame(&mut r, medium, pack.clone(), patch);
    assert_eq!(medium_plain, medium_pack, "Medium read the pack look");
    let medium_glow = frame(&mut r, medium, none(), glow);
    assert_eq!(
        medium_glow,
        frame(&mut r, medium, pack.clone(), glow),
        "Medium read the pack bloom scale"
    );

    let high_plain = frame(&mut r, high, none(), patch);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let high_swap = frame(&mut r, high, grade_only.clone(), patch);
    let c = (N / 2, N / 2);
    let plain = pixel(&high_plain, N, c.0, c.1);
    let swapped = pixel(&high_swap, N, c.0, c.1);
    println!("pack_look: High red patch {plain:?}, with the swap grade {swapped:?}");
    assert!(plain[0] > plain[2] + 100, "not a red patch: {plain:?}");
    let want = [plain[2], plain[1], plain[0]];
    let mut worst = 0;
    for (a, b) in high_plain
        .as_chunks::<4>()
        .0
        .iter()
        .zip(high_swap.as_chunks::<4>().0)
    {
        for (k, j) in [(0, 2), (1, 1), (2, 0)] {
            worst = worst.max((i32::from(b[k]) - i32::from(a[j])).abs());
        }
    }
    println!("pack_look: worst step against the swapped plain frame {worst}");
    for k in 0..3 {
        let d = (i32::from(swapped[k]) - i32::from(want[k])).abs();
        assert!(d <= 1, "swap grade: {swapped:?}, want {want:?}");
    }
    assert!(
        worst <= 1,
        "swap grade off by {worst} somewhere in the frame"
    );

    // The exposure offset brightens High; the bloom scale widens the halo.
    let brighter = pixel(
        &frame(
            &mut r,
            high,
            PackLook {
                exposure_stops: 1.0,
                ..none()
            },
            patch,
        ),
        N,
        c.0,
        c.1,
    );
    println!("pack_look: +1 stop {brighter:?}");
    // Summed over the channels: the tone curve can already hold red at 255.
    let sum = |p: [u8; 4]| p[..3].iter().map(|&v| u32::from(v)).sum::<u32>();
    assert!(
        sum(brighter) > sum(plain),
        "exposure: {brighter:?} vs {plain:?}"
    );
    let halo = |f: &[u8]| pixel(f, N, N / 2 + 12, N / 2)[1];
    let glow_plain = frame(&mut r, high, none(), glow);
    let glow_more = frame(
        &mut r,
        high,
        PackLook {
            bloom_scale: 3.0,
            ..none()
        },
        glow,
    );
    println!(
        "pack_look: halo 12 px out {} -> {} at bloom_scale 3",
        halo(&glow_plain),
        halo(&glow_more)
    );
    assert!(
        halo(&glow_more) > halo(&glow_plain),
        "bloom_scale changed nothing"
    );

    // Back to Medium with the pack still set: unchanged bytes.
    assert_eq!(
        frame(&mut r, medium, pack, patch),
        medium_plain,
        "Medium after High"
    );
}
