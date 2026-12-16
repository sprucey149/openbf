//! Headless GPU tests of 4x MSAA (`render::Look::msaa`, issue #198): a hard
//! edge gains coverage levels, flat colour does not move, and the passes that
//! read the scene inside the 4-sample part of the frame (water refraction,
//! the sun shadow composite, the stencil shadow volumes) give the 1-sample
//! picture away from edges. FXAA is off in all of them so only MSAA moves
//! pixels. Ignored by default: needs a real adapter (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3};
use render::{Aa, Camera, DrawCmd, LightPath, Look, MeshData, Renderer, ShadowMesh};

/// The look at `msaa` samples, FXAA off.
fn set_msaa(r: &mut Renderer, msaa: u32) {
    r.set_look(&Look {
        aa: Aa::Off,
        msaa,
        ..Look::default()
    });
}

/// Whether the adapter draws 4 samples; prints why a test stops if not.
fn draws_four(r: &mut Renderer, test: &str) -> bool {
    set_msaa(r, 4);
    let ok = r.msaa() == 4;
    if !ok {
        eprintln!("{test}: SKIPPED, this adapter draws 1 sample (see the log above)");
    }
    ok
}

fn px(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// Whether every pixel within `reach` of (x, y) matches it.
fn flat(buf: &[u8], w: u32, h: u32, x: u32, y: u32, reach: u32) -> bool {
    let c = px(buf, w, x, y);
    let lo = |v: u32| v.saturating_sub(reach);
    (lo(y)..=(y + reach).min(h - 1))
        .all(|yy| (lo(x)..=(x + reach).min(w - 1)).all(|xx| px(buf, w, xx, yy) == c))
}

/// Compare `ms` with `one` on every pixel `reach` px from any edge of
/// `one`: (pixels compared, worst channel step). Fails past one step.
fn same_away_from_edges(name: &str, one: &[u8], ms: &[u8], w: u32, h: u32) -> (usize, u8) {
    let (mut n, mut worst) = (0, 0u8);
    for y in 0..h {
        for x in 0..w {
            if !flat(one, w, h, x, y, 2) {
                continue;
            }
            n += 1;
            let (a, b) = (px(one, w, x, y), px(ms, w, x, y));
            let d = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
            worst = worst.max(d);
            assert!(d <= 1, "{name}: ({x}, {y}) {a:?} at 1 sample, {b:?} at 4");
        }
    }
    let moved = one.iter().zip(ms).filter(|(a, b)| a != b).count() / 4;
    eprintln!("{name}: {n} pixels away from edges compared, worst step {worst}, {moved} moved");
    assert!(
        n > (w * h / 4) as usize,
        "{name}: the scene has flat areas ({n})"
    );
    (n, worst)
}

const S: u32 = 128;

/// A white triangle with one hard edge at slope 0.4 over a blue clear.
#[test]
#[ignore = "requires a GPU adapter"]
fn msaa_adds_edge_levels_and_keeps_flat_colour() {
    let mut r = Renderer::new_headless(S, S).expect("headless renderer");
    let mesh = r
        .add_mesh(&MeshData {
            positions: &[[-20.0, -8.0, -5.0], [20.0, 8.0, -5.0], [20.0, -20.0, -5.0]],
            normals: &[[0.0, 0.0, 1.0]; 3],
            uvs: &[[0.0; 2]; 3],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 1],
        })
        .expect("mesh upload");
    let d = DrawCmd::flat(mesh, [1.0; 4], Mat4::IDENTITY).with_light(LightPath::Unlit);
    let back = [0.02, 0.02, 0.1, 1.0];
    let frame = |r: &mut Renderer| {
        r.render(&Camera::default(), &[d], back).expect("frame");
        r.capture_rgba().expect("capture").0
    };
    set_msaa(&mut r, 1);
    let one = frame(&mut r);
    if !draws_four(&mut r, "msaa edge") {
        return;
    }
    let four = frame(&mut r);
    assert_eq!(r.current_look().msaa, 4);
    set_msaa(&mut r, 1);
    let again = frame(&mut r);

    let levels = |buf: &[u8]| {
        let mut c: Vec<[u8; 4]> = buf.as_chunks::<4>().0.to_vec();
        c.sort_unstable();
        c.dedup();
        c.len()
    };
    let (l1, l4) = (levels(&one), levels(&four));
    let mut interior = 0;
    for y in 0..S {
        for x in 0..S {
            if flat(&one, S, S, x, y, 1) {
                interior += 1;
                assert_eq!(
                    px(&four, S, x, y),
                    px(&one, S, x, y),
                    "({x}, {y}) is flat, MSAA moved it"
                );
            }
        }
    }
    let moved = one.iter().zip(&four).filter(|(a, b)| a != b).count() / 4;
    eprintln!("edge: {l1} colours at 1 sample, {l4} at 4; {moved} moved; {interior} flat held");
    assert!(l4 >= l1 + 2, "4 samples add coverage levels: {l1} -> {l4}");
    assert!(moved >= 32, "MSAA moved {moved} pixels");
    assert_eq!(again, one, "1 sample after 4 is the plain frame");
}

/// The water normal scene (`water_pass.rs`): refraction copies the opaque
/// colour mid-frame, so under MSAA it is resolved first.
#[test]
#[ignore = "requires a GPU adapter"]
fn water_refraction_at_msaa_4_matches_one_sample_away_from_edges() {
    let mut r = crate::common::headless();
    let n = crate::common::N;
    r.lighting = render::Lighting {
        sun_color: [0.0; 3],
        ambient_sky: [1.0; 3],
        ambient_ground: [1.0; 3],
        ..render::Lighting::default()
    };
    r.lighting.water.specular = [1.0, 1.0, 1.0, 1.0];
    r.lighting.water.speckle_axis = Vec3::new(0.25, 0.85, 0.0);
    let cam = Camera {
        position: Vec3::new(0.0, 2.0, 0.0),
        pitch: -0.35,
        ..Camera::default()
    };
    let normal = crate::common::upload_tex(&mut r, 1, 1, &[128, 128, 255, 255], "normal");
    let quad = |r: &mut Renderer, positions: &[[f32; 3]; 4], up: bool| {
        r.add_mesh(&MeshData {
            positions,
            normals: &[if up { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] }; 4],
            uvs: &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            colors: None,
            indices: &[0, 2, 1, 0, 3, 2, 0, 1, 2, 0, 2, 3],
        })
        .unwrap()
    };
    let plane = |y: f32| {
        [
            [-20.0, y, -20.0],
            [20.0, y, -20.0],
            [20.0, y, -1.0],
            [-20.0, y, -1.0],
        ]
    };
    let water = quad(&mut r, &plane(0.0), true);
    let floor = quad(&mut r, &plane(-2.0), true);
    let tower = quad(
        &mut r,
        &[
            [-12.0, 0.1, -6.0],
            [12.0, 0.1, -6.0],
            [12.0, 8.0, -6.0],
            [-12.0, 8.0, -6.0],
        ],
        false,
    );
    let draws = [
        DrawCmd::flat(floor, [1.0, 1.0, 1.0, 1.0], Mat4::IDENTITY),
        DrawCmd::flat(tower, [1.0, 0.0, 0.0, 1.0], Mat4::IDENTITY),
        DrawCmd::water(water, normal, [0.0, 1.0, 0.0, 1.0], Mat4::IDENTITY)
            .with_light(LightPath::WaterNormal),
    ];
    let frame = |r: &mut Renderer| {
        r.render(&cam, &draws, [0.0; 4]).unwrap();
        r.capture_rgba().unwrap().0
    };
    set_msaa(&mut r, 1);
    let one = frame(&mut r);
    if !draws_four(&mut r, "msaa water") {
        return;
    }
    let four = frame(&mut r);
    let p = px(&four, n, n / 2, n * 3 / 4);
    assert!(
        p[0] > 80 && p[1] > 80 && p[2] < 20,
        "reflected red and refracted green at 4 samples, got {p:?}"
    );
    same_away_from_edges("water", &one, &four, n, n);
    assert_eq!(r.msaa_targets(), 1, "4 samples hold one target");
    // Off, the targets stay a while, so a bench switching every frame
    // does not remake them; then they go.
    set_msaa(&mut r, 1);
    frame(&mut r);
    assert_eq!(
        r.msaa_targets(),
        1,
        "MSAA just turned off keeps its targets"
    );
    for _ in 1..r.msaa_free_after() {
        r.render(&cam, &draws, [0.0; 4]).unwrap();
    }
    assert_eq!(r.msaa_targets(), 0, "MSAA off a while frees its targets");
    draws_four(&mut r, "msaa water");
    frame(&mut r);
    assert_eq!(r.msaa_targets(), 1, "MSAA back on makes its targets again");
    set_msaa(&mut r, 1);
    assert_eq!(frame(&mut r), one, "1 sample after 4 is the plain frame");
}

/// Stencil shadow volumes counted per sample, and the sun shadow composite
/// sampling the resolved depth: both scenes match 1 sample off the edges.
#[test]
#[ignore = "requires a GPU adapter"]
fn stencil_and_sun_shadows_at_msaa_4_match_one_sample_away_from_edges() {
    let n = 256;
    let mut r = Renderer::new_headless(n, n).unwrap();
    let plane = r
        .add_mesh(&MeshData {
            positions: &[
                [-100., 0., -100.],
                [100., 0., -100.],
                [100., 0., 100.],
                [-100., 0., 100.],
            ],
            normals: &[[0., 1., 0.]; 4],
            uvs: &[[0.; 2]; 4],
            colors: None,
            indices: &[0, 2, 1, 0, 3, 2],
        })
        .unwrap();
    let panel = r
        .add_mesh(&MeshData {
            positions: &[
                [-0.7, 1., -0.7],
                [-0.7, 1., 0.7],
                [0.7, 1., 0.7],
                [0.7, 1., -0.7],
            ],
            normals: &[[0., 1., 0.]; 4],
            uvs: &[[0.; 2]; 4],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3],
        })
        .unwrap();
    let ground =
        DrawCmd::flat(plane, [0.65, 0.65, 0.65, 1.], Mat4::IDENTITY).with_light(LightPath::Unlit);
    let block =
        DrawCmd::flat(panel, [0.9, 0.2, 0.2, 1.], Mat4::IDENTITY).with_light(LightPath::Unlit);
    let mut box_volume = ShadowMesh::new(
        &[
            [-1., 1., -1.],
            [1., 1., -1.],
            [1., 3., -1.],
            [-1., 3., -1.],
            [-1., 1., 1.],
            [1., 1., 1.],
            [1., 3., 1.],
            [-1., 3., 1.],
        ],
        &[
            vec![0, 3, 2, 1],
            vec![4, 5, 6, 7],
            vec![0, 1, 5, 4],
            vec![3, 7, 6, 2],
            vec![0, 4, 7, 3],
            vec![1, 2, 6, 5],
        ],
    )
    .unwrap();
    let mut triangles = Vec::new();
    box_volume.append_volume(
        Mat4::from_translation(Vec3::new(3., 0., 0.)),
        Vec3::new(125., -500., 0.),
        &mut triangles,
    );
    let camera = Camera {
        position: Vec3::new(5., 6., 8.),
        yaw: 5.0_f32.atan2(8.),
        pitch: -0.57,
        far: 40.,
        ..Default::default()
    };
    r.lighting.sun_dir = Vec3::new(0.45, -1., 0.25);
    let frame = |r: &mut Renderer, sun: bool| {
        r.set_sun_shadows(sun);
        r.set_shadow_triangles(&triangles);
        r.render(&camera, &[ground, block], [0.; 4]).unwrap();
        r.capture_rgba().unwrap().0
    };
    // Sun first: a stencil frame at 4 samples would leave its resolved depth
    // in the world depth, and the sun composite would read that even with
    // its own mid-frame resolve gone.
    for sun in [true, false] {
        let name = if sun {
            "sun shadows"
        } else {
            "stencil volumes"
        };
        set_msaa(&mut r, 1);
        let one = frame(&mut r, sun);
        if !draws_four(&mut r, name) {
            return;
        }
        let four = frame(&mut r, sun);
        let dark = one
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 20 && p[0] < 180 && p[0] == p[1])
            .count();
        assert!(dark > 200, "{name}: the scene has a shadow ({dark} px)");
        same_away_from_edges(name, &one, &four, n, n);
    }
}
