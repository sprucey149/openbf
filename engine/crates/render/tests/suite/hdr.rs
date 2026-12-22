//! Headless GPU tests of High's HDR world and its tone map (`render::tonemap`,
//! issue #198): the GPU pass matches its CPU twin, the identity grade is a
//! no-op, an emissive texel keeps its value above white in the HDR target,
//! sprites and translucent draws combine as at Medium, and Medium after High
//! is byte-exact. Ignored by default: needs a real
//! adapter (`scripts/gpu_tests.sh`).

use crate::common::{capture_pixel, headless, upload_tex, view_quad, N};
use glam::{Mat4, Vec3};
use render::{Camera, DrawCmd, LightPath, Lighting, Look, ParticleDraw, ParticleShape, Renderer};

const BACK: [f64; 4] = [0.02, 0.03, 0.05, 1.0];

/// HDR inputs from 0 to 16 in grey and in colours.
fn ramp() -> Vec<[f32; 3]> {
    let mut v = Vec::new();
    for i in 0..=64 {
        let x = 16.0 * (i as f32 / 64.0).powi(3);
        v.push([x; 3]);
        v.push([x, x * 0.5, x * 0.1]);
        v.push([x * 0.05, x * 0.7, x]);
        v.push([x * 0.3, x, x * 0.2]);
    }
    v
}

fn set_hdr(r: &mut Renderer, on: bool) {
    r.set_look(&Look {
        hdr: on,
        ..r.current_look()
    });
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn tonemap_twin() {
    let mut r = headless();
    let texels = ramp();
    let mut worst = 0;
    for exposure in [0.5_f32, 1.0, 2.3] {
        let gpu = r.tonemap_row(&texels, exposure, true);
        for (t, g) in texels.iter().zip(&gpu) {
            let c = render::tonemap::frame_byte(*t, exposure);
            for k in 0..3 {
                let d = (i32::from(g[k]) - i32::from(c[k])).abs();
                worst = worst.max(d);
                assert!(d <= 1, "{t:?} at {exposure}: gpu {g:?} cpu {c:?}");
            }
        }
    }
    println!(
        "tonemap_twin: worst step {worst} over {} texels",
        texels.len()
    );
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn identity_grade_is_a_no_op() {
    let mut r = headless();
    let texels = ramp();
    assert_eq!(
        r.tonemap_row(&texels, 1.0, true),
        r.tonemap_row(&texels, 1.0, false),
        "row"
    );
    // A whole frame with and without the grade stage.
    let (_, d) = lit_scene(&mut r);
    set_hdr(&mut r, true);
    // The row above left a tone map behind; a refused HDR still reports off.
    let gl = r.adapter_info().backend == wgpu::Backend::Gl;
    assert!(!(gl && r.hdr()), "HDR reported on after OpenGL refused it");
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let frame = |r: &mut Renderer| {
        r.render(&Camera::default(), &[d], BACK).expect("frame");
        r.capture_rgba().expect("capture").0
    };
    let graded = frame(&mut r);
    r.frame_ab = render::FrameAb::parse("no:grade").unwrap();
    let plain = frame(&mut r);
    assert_eq!(graded, plain, "frame");
}

/// A sunlit textured quad, with a white texel lit above white.
fn lit_scene(r: &mut Renderer) -> (render::MeshHandle, DrawCmd) {
    r.lighting = Lighting {
        sun_dir: Vec3::new(0.0, 0.0, -1.0),
        sun_color: [0.9, 0.85, 0.8],
        ..Lighting::default()
    };
    let tex = upload_tex(r, 2, 2, &[255, 200, 120, 255].repeat(4), "lit");
    let quad = view_quad(r, -3.0);
    (quad, DrawCmd::textured(quad, tex, Mat4::IDENTITY))
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn hdr_unclamped() {
    let mut r = headless();
    let tex = upload_tex(&mut r, 1, 1, &[255, 255, 255, 255], "white");
    let quad = view_quad(&mut r, -3.0);
    let d = DrawCmd::textured(quad, tex, Mat4::IDENTITY).with_light(LightPath::Unscaled);
    set_hdr(&mut r, true);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    r.render(&Camera::default(), &[d], BACK).expect("frame");
    let (px, w, h) = r.read_hdr_world().expect("an HDR world target");
    let c = px[((h / 2) * w + w / 2) as usize];
    println!("hdr_unclamped: centre {c:?}");
    assert!(c[0] > 1.0 && c[1] > 1.0 && c[2] > 1.0, "clamped: {c:?}");
    // Medium writes the same texel at display white.
    set_hdr(&mut r, false);
    r.render(&Camera::default(), &[d], BACK).expect("frame");
    assert_eq!(capture_pixel(&mut r, N / 2, N / 2)[..3], [255; 3]);
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn medium_after_high_is_exact() {
    let mut r = headless();
    let (_, d) = lit_scene(&mut r);
    let frame = |r: &mut Renderer| {
        r.render(&Camera::default(), &[d], BACK).expect("frame");
        r.capture_rgba().expect("capture").0
    };
    let before = frame(&mut r);
    println!(
        "pc water at Medium: {:?}",
        crate::common::pixel(&before, N, N / 2, N * 3 / 4)
    );
    set_hdr(&mut r, true);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    // Below the tone map's knee High draws as Medium, and this lit texel
    // is past white in both, so the frames may match: check the HDR world.
    frame(&mut r);
    assert!(r.read_hdr_world().is_some(), "High drew no HDR world");
    set_hdr(&mut r, false);
    let after = frame(&mut r);
    assert_eq!(before, after, "Medium after High");
}

/// The look-calls bug of 2026-12-17: High crushed Medium's darks to black
/// and pressed white to grey. A sunlit quad of dark to light texels, grey
/// and coloured: wherever Medium draws a channel below the tone map's knee,
/// High draws it within one step.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn high_shows_medium_below_the_knee() {
    let mut r = headless();
    r.lighting = Lighting {
        sun_dir: Vec3::new(0.0, 0.0, -1.0),
        sun_color: [0.9, 0.85, 0.8],
        ..Lighting::default()
    };
    let mut texels = Vec::new();
    for i in 0..64u32 {
        let v = (4 + i * 4) as u8;
        let px = match i % 3 {
            0 => [v, v, v],
            1 => [v, v / 2, v / 5],
            _ => [v / 7, v / 3, v],
        };
        texels.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    let tex = upload_tex(&mut r, 8, 8, &texels, "ramp");
    let quad = view_quad(&mut r, -3.0);
    let d = DrawCmd::textured(quad, tex, Mat4::IDENTITY);
    // FXAA judges edges on another luma in the tone map: leave it out.
    r.set_look(&Look {
        aa: render::Aa::Off,
        ..r.current_look()
    });
    let frame = |r: &mut Renderer| {
        r.render(&Camera::default(), &[d], BACK).expect("frame");
        r.capture_rgba().expect("capture").0
    };
    let medium = frame(&mut r);
    set_hdr(&mut r, true);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let high = frame(&mut r);
    // render::tonemap::KNEE in bytes, written out so the test also runs on
    // a tone map without it.
    let knee = 229;
    let (mut checked, mut worst) = (0, 0);
    for (m, h) in medium
        .as_chunks::<4>()
        .0
        .iter()
        .zip(high.as_chunks::<4>().0)
    {
        for k in 0..3 {
            if m[k] < knee {
                let d = (i32::from(m[k]) - i32::from(h[k])).abs();
                worst = worst.max(d);
                checked += 1;
                assert!(d <= 1, "medium {m:?} high {h:?}");
            }
        }
    }
    assert!(checked > 1000, "only {checked} channels below the knee");
    println!("high_shows_medium_below_the_knee: {checked} channels, worst step {worst}");
}

/// The look bugs of 2026-12 (the Death Star reactor, the Hoth post beam, the
/// Geonosis dust): High blended in linear light what Medium blends as display
/// values. Two stacked sprites over dark to light scenes: High shows Medium's
/// value wherever that is below the tone map's knee. A translucent world draw
/// blends in linear light at Medium, and High's line through that blend stays
/// within 20 steps of it.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn high_blends_as_medium() {
    if crate::common::skipped_without_display_blends("sprites in display values") {
        return;
    }
    let mut r = headless();
    crate::common::no_fxaa(&mut r);
    set_hdr(&mut r, true);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let tex = upload_tex(&mut r, 1, 1, &[230, 180, 120, 255], "sprite");
    let ghost = upload_tex(&mut r, 1, 1, &[150, 170, 200, 90], "ghost");
    let quad = view_quad(&mut r, -4.0);
    let sprite = |additive, z: f32| ParticleDraw {
        shape: ParticleShape::Sprite {
            pos: Vec3::new(0.0, 0.0, z),
            half: 20.0,
            angle: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
        },
        key: Vec3::new(0.0, 0.0, z),
        color: [100, 110, 120, 60],
        texture: Some(tex),
        additive,
    };
    let mut shot = |hdr: bool, sprites: Option<bool>, additive_draw: bool, back: f64| {
        set_hdr(&mut r, hdr);
        let mut draws = Vec::new();
        match sprites {
            Some(add) => r.set_particles(vec![sprite(add, -3.5), sprite(add, -3.0)]),
            None => {
                r.set_particles(Vec::new());
                let mut d = DrawCmd::textured_blended(quad, ghost, Mat4::IDENTITY)
                    .with_light(LightPath::Unlit);
                d.additive = additive_draw;
                draws.push(d);
            }
        }
        r.render(&Camera::default(), &draws, [back, back, back, 1.0])
            .expect("frame");
        capture_pixel(&mut r, N / 2, N / 2)
    };
    let (mut below, mut worst) = (0, 0);
    for back in [0.0, 0.01, 0.05, 0.2, 0.45] {
        for add in [false, true] {
            let (m, h) = (
                shot(false, Some(add), false, back),
                shot(true, Some(add), false, back),
            );
            println!("sprites additive {add} over {back}: medium {m:?} high {h:?}");
            for k in (0..3).filter(|&k| m[k] < 229) {
                below += 1;
                assert!(m[k].abs_diff(h[k]) <= 2, "medium {m:?} high {h:?}");
            }
            let (m, h) = (shot(false, None, add, back), shot(true, None, add, back));
            println!("draw additive {add} over {back}: medium {m:?} high {h:?}");
            for k in (0..3).filter(|&k| m[k] < 229) {
                worst = worst.max(m[k].abs_diff(h[k]));
            }
        }
    }
    assert!(below >= 20, "only {below} channels below the knee");
    println!("high_blends_as_medium: translucent draws' worst step {worst}");
    assert!(worst <= 20, "a translucent draw strays {worst} steps");
}

/// A sky of stacked translucent shells shows as at Medium, which blends them
/// in linear light, with and without MSAA; the clear shows through too. The
/// Yavin clouds and the planet at space map 8 changed colour in patches.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn high_stacks_the_sky_as_medium() {
    let mut r = headless();
    crate::common::no_fxaa(&mut r);
    set_hdr(&mut r, true);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let layers = [
        [90, 40, 160, 120],
        [180, 190, 170, 128],
        [40, 120, 200, 200],
    ];
    let shells: Vec<_> = layers
        .iter()
        .map(|rgba| render::SkyShell {
            mesh: view_quad(&mut r, -3.0),
            texture: Some(upload_tex(&mut r, 1, 1, rgba, "layer")),
            color: [1.0; 4],
            scale: 1.0,
            placement: render::Placement::Object { offset: Vec3::ZERO },
            yaw: 0.0,
            mode: render::SkyMode::Blend,
            lit: false,
            depth: false,
            emission: None,
        })
        .collect();
    let mut shot = |hdr: bool, msaa: u32, n: usize, back: f64| {
        r.set_look(&Look {
            hdr,
            msaa,
            ..r.current_look()
        });
        r.set_sky(shells[..n].to_vec());
        r.render(&Camera::default(), &[], [back, back, back, 1.0])
            .expect("frame");
        capture_pixel(&mut r, N / 2, N / 2)
    };
    for n in 1..=layers.len() {
        for back in [0.0, 0.05, 0.6] {
            let medium = shot(false, 1, n, back);
            for msaa in [1, 4] {
                let high = shot(true, msaa, n, back);
                println!("{n} shells over {back}, {msaa}x: medium {medium:?} high {high:?}");
                for k in 0..3 {
                    assert!(medium[k].abs_diff(high[k]) <= 1, "{medium:?} {high:?}");
                }
            }
        }
    }
}

/// A horizontal quad at height `y` from z = -20 to `z_near`, or an upright
/// one at z = -6 when `y` is None.
fn plane(r: &mut Renderer, y: Option<f32>) -> render::MeshHandle {
    let positions = match y {
        Some(y) => [
            [-20.0, y, -20.0],
            [20.0, y, -20.0],
            [20.0, y, -1.0],
            [-20.0, y, -1.0],
        ],
        None => [
            [-12.0, 0.1, -6.0],
            [12.0, 0.1, -6.0],
            [12.0, 8.0, -6.0],
            [-12.0, 8.0, -6.0],
        ],
    };
    let up = y.is_some();
    r.add_mesh(&render::MeshData {
        positions: &positions,
        normals: &[if up { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] }; 4],
        uvs: &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        colors: None,
        indices: if up {
            &[0, 2, 1, 0, 3, 2]
        } else {
            &[0, 1, 2, 0, 2, 3]
        },
    })
    .expect("mesh upload")
}

/// The PC water path (scene copy and planar reflection) in the HDR target:
/// it still mixes the refracted floor with the reflected tower, and Medium
/// after High draws the same bytes (its targets are kept per format).
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn pc_water_draws_in_hdr_and_medium_after_is_exact() {
    let mut r = headless();
    r.lighting = Lighting {
        sun_color: [0.0; 3],
        ambient_sky: [1.0; 3],
        ambient_ground: [1.0; 3],
        ..Lighting::default()
    };
    r.lighting.water.specular = [1.0; 4];
    r.lighting.water.speckle_axis = Vec3::new(0.25, 0.85, 0.0);
    let cam = Camera {
        position: Vec3::new(0.0, 2.0, 0.0),
        pitch: -0.35,
        ..Camera::default()
    };
    let normal = upload_tex(&mut r, 1, 1, &[128, 128, 255, 255], "normal flat");
    let water = plane(&mut r, Some(0.0));
    let floor = plane(&mut r, Some(-2.0));
    let tower = plane(&mut r, None);
    let draws = [
        DrawCmd::flat(floor, [1.0; 4], Mat4::IDENTITY),
        DrawCmd::flat(tower, [1.0, 0.0, 0.0, 1.0], Mat4::IDENTITY),
        DrawCmd::water(water, normal, [0.0, 1.0, 0.0, 1.0], Mat4::IDENTITY)
            .with_light(LightPath::WaterNormal),
    ];
    let frame = |r: &mut Renderer| {
        r.render(&cam, &draws, [0.0; 4]).expect("frame");
        r.capture_rgba().expect("capture").0
    };
    let before = frame(&mut r);
    println!(
        "pc water at Medium: {:?}",
        crate::common::pixel(&before, N, N / 2, N * 3 / 4)
    );
    set_hdr(&mut r, true);
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let high = frame(&mut r);
    let px = crate::common::pixel(&high, N, N / 2, N * 3 / 4);
    println!("pc water in HDR: {px:?}");
    assert!(
        px[0] > 60 && px[1] > 60 && px[2] < 30,
        "reflected red and refracted green, got {px:?}"
    );
    set_hdr(&mut r, false);
    assert_eq!(before, frame(&mut r), "Medium after High");
}
