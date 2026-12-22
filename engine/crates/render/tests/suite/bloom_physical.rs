//! Headless GPU tests of High's physical bloom (`render::bloom_physical`,
//! issue #198): light above 1.0 spreads and falls off with distance, light
//! below it adds nothing, a weight of 0 is the same as no bloom, and Medium
//! after High is byte-exact. Ignored by default: needs a real adapter
//! (`scripts/gpu_tests.sh`).

use crate::common::{headless, upload_tex, view_quad};
use glam::{Mat4, Vec3};
use render::{BloomStyle, Camera, DrawCmd, LightPath, Look, Renderer};

const SIDE: u32 = 128;
const SQUARE: u32 = 8;

/// A black SIDE x SIDE image with one SQUARE-wide square of `value` in the middle.
fn square(value: f32) -> Vec<[f32; 3]> {
    let lo = (SIDE - SQUARE) / 2;
    (0..SIDE * SIDE)
        .map(|i| {
            let (x, y) = (i % SIDE, i / SIDE);
            let inside = (lo..lo + SQUARE).contains(&x) && (lo..lo + SQUARE).contains(&y);
            [if inside { value } else { 0.0 }; 3]
        })
        .collect()
}

fn image(r: &mut Renderer, value: f32, weight: Option<f32>) -> Vec<[u8; 4]> {
    r.bloom_image(&square(value), [SIDE, SIDE], 1.0, weight, 6)
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn physical_bloom_spreads_and_falls_off() {
    // Physical bloom needs the HDR world, which OpenGL refuses.
    if crate::common::skipped_without("HDR", |r| {
        r.set_look(&Look {
            hdr: true,
            ..r.current_look()
        });
        r.hdr()
    }) {
        return;
    }
    let mut r = headless();
    let plain = image(&mut r, 4.0, None);
    let bloom = image(&mut r, 4.0, Some(1.0));
    let mid = SIDE / 2;
    let edge = (SIDE + SQUARE) / 2;
    // Out from the square's right edge and from its bottom edge.
    let right: Vec<u8> = (edge..SIDE)
        .map(|x| bloom[(mid * SIDE + x) as usize][1])
        .collect();
    let down: Vec<u8> = (edge..SIDE)
        .map(|y| bloom[(y * SIDE + mid) as usize][1])
        .collect();
    println!("physical bloom, right of the square: {:?}", &right[..24]);
    for x in edge..SIDE {
        assert_eq!(
            plain[(mid * SIDE + x) as usize][..3],
            [0; 3],
            "no bloom is black"
        );
    }
    for line in [&right, &down] {
        assert!(line[0] >= 20, "too little spread: {:?}", &line[..8]);
        assert!(line[8] > 0, "spread under 8 pixels: {:?}", &line[..12]);
        for w in line.windows(2) {
            assert!(w[1] <= w[0], "not monotonic: {line:?}");
        }
    }
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn below_the_threshold_adds_no_bloom() {
    let mut r = headless();
    // White itself: nothing Medium shows unclipped may bloom.
    let plain = image(&mut r, 1.0, None);
    let bloom = image(&mut r, 1.0, Some(1.2));
    let worst = plain
        .iter()
        .zip(&bloom)
        .flat_map(|(a, b)| (0..3).map(move |k| (i32::from(a[k]) - i32::from(b[k])).abs()))
        .max()
        .unwrap_or(0);
    println!("below threshold: worst step {worst}");
    assert_eq!(worst, 0, "a white square bloomed by {worst} steps");
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn weight_zero_is_no_bloom() {
    let mut r = headless();
    assert_eq!(image(&mut r, 4.0, Some(0.0)), image(&mut r, 4.0, None));
}

/// A small white quad on the unscaled path (above white in HDR) on black,
/// at Medium, High with physical bloom, High with the authored bloom, and
/// Medium again.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn medium_after_physical_high_is_exact() {
    let mut r = headless();
    let tex = upload_tex(&mut r, 1, 1, &[255, 255, 255, 255], "white");
    let quad = view_quad(&mut r, -3.0);
    let small = Mat4::from_scale(Vec3::new(0.15, 0.15, 1.0));
    let d = DrawCmd::textured(quad, tex, small).with_light(LightPath::Unscaled);
    let frame = |r: &mut Renderer, look: Look| {
        r.set_look(&look);
        r.render(&Camera::default(), &[d], [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        r.capture_rgba().expect("capture").0
    };
    let medium = Look::default();
    let high = Look {
        hdr: true,
        bloom: BloomStyle::Physical(6),
        ..medium
    };
    let before = frame(&mut r, medium);
    let physical = frame(&mut r, high);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    assert_eq!(r.bloom_style(), BloomStyle::Physical(6), "HDR refused?");
    let authored = frame(
        &mut r,
        Look {
            bloom: BloomStyle::Authored,
            ..high
        },
    );
    let after = frame(&mut r, medium);
    // A corner pixel well away from the quad: the bloom reaches it only
    // at Physical (the map authors no bloom, so the default weight).
    let at = |f: &[u8], x: u32, y: u32| f[((y * crate::common::N + x) * 4) as usize];
    let n = crate::common::N;
    println!(
        "row through the quad, physical: {:?}",
        (0..n).map(|x| at(&physical, x, n / 2)).collect::<Vec<_>>()
    );
    assert_ne!(physical, authored, "physical bloom changed nothing");
    assert!(at(&physical, n / 2 + 12, n / 2) > at(&authored, n / 2 + 12, n / 2));
    assert_eq!(before, after, "Medium after High");
}
