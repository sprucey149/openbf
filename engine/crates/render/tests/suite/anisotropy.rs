//! Headless GPU test of anisotropic filtering (issue #198, `Look::anisotropy`):
//! a checkerboard ground plane seen at a grazing angle keeps more contrast in
//! its far rows at 16x than at 1x, switching back to 1x draws the same bytes
//! as never switching, and a switch makes new samplers and bind groups but
//! uploads no texture again. Ignored by default (needs a real adapter).
//!   scripts/gpu_tests.sh --render

use glam::Mat4;
use render::{Camera, DrawCmd, LightPath, Look, MeshData, Renderer, SamplerMode};

use crate::common::tex_desc;

/// The frame's side: big enough for a band of far rows.
const S: u32 = 256;
/// The checkerboard's side and its square's side, in texels.
const TEX: u32 = 64;
const SQUARE: u32 = 4;

/// The checkerboard with its box-filtered mip chain, level 0 first.
fn checker_mips() -> Vec<Vec<u8>> {
    let mut level: Vec<u8> = (0..TEX * TEX)
        .flat_map(|i| {
            let (x, y) = (i % TEX, i / TEX);
            let v = if (x / SQUARE + y / SQUARE).is_multiple_of(2) {
                255
            } else {
                0
            };
            [v, v, v, 255]
        })
        .collect();
    let mut side = TEX;
    let mut mips = vec![level.clone()];
    while side > 1 {
        let half = side / 2;
        let at = |l: &[u8], x: u32, y: u32, c: u32| u32::from(l[((y * side + x) * 4 + c) as usize]);
        level = (0..half * half)
            .flat_map(|i| {
                let (x, y) = (i % half * 2, i / half * 2);
                let l = &level;
                [0, 1, 2, 3].map(|c| {
                    let sum = at(l, x, y, c)
                        + at(l, x + 1, y, c)
                        + at(l, x, y + 1, c)
                        + at(l, x + 1, y + 1, c);
                    ((sum + 2) / 4) as u8
                })
            })
            .collect();
        side = half;
        mips.push(level.clone());
    }
    mips
}

/// A renderer at 1x with the tiled checkerboard plane under the camera.
fn scene() -> (Renderer, DrawCmd) {
    let mut r = Renderer::new_headless(S, S).expect("headless renderer");
    r.set_look(&Look {
        anisotropy: 1,
        ..Look::default()
    });
    let mips = checker_mips();
    let levels: Vec<&[u8]> = mips.iter().map(Vec::as_slice).collect();
    let mut desc = tex_desc(TEX, TEX, &levels, "checker");
    desc.sampler = SamplerMode::Linear;
    desc.srgb = false;
    let tex = r.add_texture(&desc).expect("texture upload");
    // 100 m wide, from 1 m to 400 m ahead, 1 m below the eye; one tile a
    // metre.
    let mesh = r
        .add_mesh(&MeshData {
            positions: &[
                [-50.0, -1.0, -1.0],
                [50.0, -1.0, -1.0],
                [50.0, -1.0, -400.0],
                [-50.0, -1.0, -400.0],
            ],
            normals: &[[0.0, 1.0, 0.0]; 4],
            uvs: &[[0.0, 0.0], [100.0, 0.0], [100.0, 399.0], [0.0, 399.0]],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .expect("mesh upload");
    let mut draw = DrawCmd::flat(mesh, [1.0; 4], Mat4::IDENTITY).with_light(LightPath::Unlit);
    draw.texture = Some(tex);
    (r, draw)
}

fn frame(r: &mut Renderer, draw: DrawCmd, anisotropy: u8) -> Vec<u8> {
    r.set_look(&Look {
        anisotropy,
        ..Look::default()
    });
    r.render(&Camera::default(), &[draw], [0.0, 0.0, 0.0, 1.0])
        .expect("frame");
    r.capture_rgba().expect("capture").0
}

/// The mean over rows `rows` of each row's standard deviation of red.
fn row_contrast(rgba: &[u8], rows: std::ops::Range<u32>) -> f64 {
    let n = rows.len() as f64;
    rows.map(|y| {
        let v: Vec<f64> = (0..S)
            .map(|x| f64::from(rgba[((y * S + x) * 4) as usize]))
            .collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (v.iter().map(|a| (a - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
    })
    .sum::<f64>()
        / n
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn anisotropy_sharpens_far_rows_and_switches_back_exactly() {
    let (mut r, draw) = scene();
    let never = frame(&mut r, draw, 1);
    // What the switch alone makes (the frame after it makes its own
    // per-frame buffers).
    render::made::enable(true);
    render::made::take();
    r.set_look(&Look {
        anisotropy: 16,
        ..Look::default()
    });
    let made = render::made::take();
    render::made::enable(false);
    let drawn_at = r.anisotropy();
    let sharp = frame(&mut r, draw, 16);
    let back = frame(&mut r, draw, 1);
    assert!(
        never == back,
        "1x after 16x is byte-identical to never switching"
    );

    let kinds: Vec<&str> = made.iter().map(|m| m.kind).collect();
    assert!(
        !kinds.iter().any(|k| *k == "texture" || *k == "buffer"),
        "a switch uploads nothing again: {kinds:?}"
    );
    if drawn_at == 1 {
        // An adapter without anisotropic filtering (some OpenGL drivers)
        // holds every look at 1x.
        eprintln!("adapter has no anisotropic filtering: 16x draws as 1x");
        assert!(never == sharp);
        return;
    }
    assert!(
        kinds.contains(&"sampler") && kinds.contains(&"bind group"),
        "the switch remakes the sampler and bind group: {kinds:?}"
    );

    // The horizon is the middle row; the far plane is the band just below.
    let far = S / 2 + 3..S / 2 + 40;
    let (c1, c16) = (row_contrast(&never, far.clone()), row_contrast(&sharp, far));
    let near = S - 30..S;
    let (n1, n16) = (
        row_contrast(&never, near.clone()),
        row_contrast(&sharp, near),
    );
    eprintln!("far rows: sd {c1:.2} at 1x, {c16:.2} at 16x; near rows: {n1:.2} / {n16:.2}");
    assert!(
        c16 > c1 * 1.5 + 2.0,
        "far rows: sd {c1:.2} at 1x, {c16:.2} at 16x"
    );
}
