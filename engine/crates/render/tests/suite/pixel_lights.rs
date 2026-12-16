//! Headless GPU test of point lights per pixel (`render::Look::pixel_lights`,
//! issue #198): one large floor quad (two triangles, vertices 20 m apart)
//! seen from 10 m above, one point light 1 m above its centre. Per vertex
//! (Medium) the light reaches only the far corners, so the centre is as dim
//! as they are; per pixel (High) the centre takes the light's full law and
//! every pixel matches the CPU twin (`render::point_sum`) at the floor point
//! it shows. FXAA is off so only the light moves pixels. Ignored by default:
//! needs a real adapter (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3};
use render::{
    point_sum, srgb_encode, Aa, Camera, DrawCmd, LightPath, Lighting, LitSphere, Look, MeshData,
    PointLight, Renderer,
};

use crate::common::{pixel, upload_tex};

const N: u32 = 96;
/// The floor's half size (vertices 20 m apart) and the eye's height.
const HALF: f32 = 10.0;
const EYE: f32 = 10.0;
/// The light: 1 m above the centre, range 16 m (so the corners, 14.2 m
/// away, take a little), colour 0.5 in GS units.
const RANGE: f32 = 16.0;
const C: f32 = 0.5;
/// The vertex colour of the prelit floor (linear 0..255).
const COL0: u8 = 128;

fn light() -> PointLight {
    PointLight {
        pos: Vec3::new(0.0, 1.0, 0.0),
        color: [C; 3],
        lum: C,
        range: RANGE,
        is_static: false,
        spot: false,
        cone: None,
    }
}

fn look(pixel_lights: bool, msaa: u32) -> Look {
    Look {
        aa: Aa::Off,
        msaa,
        pixel_lights,
        ..Look::default()
    }
}

fn camera() -> Camera {
    Camera {
        position: Vec3::new(0.0, EYE, 0.0),
        pitch: -std::f32::consts::FRAC_PI_2,
        ..Camera::default()
    }
}

/// The floor point (y = 0) pixel (x, y)'s centre shows.
fn floor_at(x: u32, y: u32) -> Vec3 {
    let inv = camera().view_proj(1.0).inverse();
    let nx = 2.0 * (x as f32 + 0.5) / N as f32 - 1.0;
    let ny = 1.0 - 2.0 * (y as f32 + 0.5) / N as f32;
    // Reverse Z: 1 at the near plane.
    let a = inv.project_point3(Vec3::new(nx, ny, 1.0));
    let b = inv.project_point3(Vec3::new(nx, ny, 0.5));
    a + (b - a) * (a.y / (a.y - b.y))
}

/// The byte the target stores for a display-unit value.
fn byte(d: f32) -> u8 {
    (d.clamp(0.0, 1.0) * 255.0).round() as u8
}

struct Scene {
    r: Renderer,
    draw: DrawCmd,
}

impl Scene {
    fn new(path: LightPath, col0: u8) -> Self {
        let mut r = Renderer::new_headless(N, N).expect("headless renderer");
        // A static sun: a prelit draw skips it, so only the point light lights it.
        r.lighting = Lighting {
            sun_static: true,
            ..Lighting::default()
        };
        let white = upload_tex(&mut r, 1, 1, &[255; 4], "white");
        let h = HALF;
        let mesh = r
            .add_mesh(&MeshData {
                positions: &[[-h, 0.0, -h], [h, 0.0, -h], [h, 0.0, h], [-h, 0.0, h]],
                normals: &[[0.0, 1.0, 0.0]; 4],
                uvs: &[[0.0; 2]; 4],
                colors: Some(&[[col0, col0, col0, 255]; 4]),
                indices: &[0, 1, 2, 0, 2, 3],
            })
            .expect("floor");
        r.set_point_lights(vec![light()]);
        let draw = DrawCmd::textured(mesh, white, Mat4::IDENTITY)
            .with_light(path)
            .with_lit(Some(LitSphere {
                centre: Vec3::ZERO,
                radius: HALF * 1.5,
            }));
        Self { r, draw }
    }

    fn shot(&mut self, look: &Look) -> Vec<u8> {
        self.r.set_look(look);
        self.r
            .render(&camera(), &[self.draw], [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        self.r.capture_rgba().expect("capture").0
    }
}

/// Whether the adapter turned pixel lights off. Only OpenGL may (its
/// varying limit, module docs of `pixel_lights.rs`); anywhere else it fails.
fn refused(r: &Renderer) -> bool {
    if r.current_look().pixel_lights {
        return false;
    }
    let backend = r.adapter_info().backend;
    assert_eq!(
        backend,
        wgpu::Backend::Gl,
        "point lights per pixel were refused on {backend:?}"
    );
    eprintln!("OpenGL refused point lights per pixel: not checked");
    true
}

/// The light term at a floor point, display units.
fn twin(p: Vec3) -> f32 {
    point_sum(p, Vec3::Y, &[light()])[0]
}

/// Every 8th pixel against `want(floor point)`; the worst step.
fn worst(img: &[u8], want: impl Fn(Vec3) -> f32) -> u8 {
    let mut worst = 0;
    for y in (0..N).step_by(8) {
        for x in (0..N).step_by(8) {
            let got = pixel(img, N, x, y);
            let w = byte(want(floor_at(x, y)));
            for c in &got[..3] {
                worst = worst.max(c.abs_diff(w));
            }
        }
    }
    worst
}

/// A vertex-lit floor with black COL0: the pixel is the light term alone.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn point_light_per_pixel_lights_the_middle_of_a_big_floor() {
    let mut s = Scene::new(LightPath::VertexLit, 0);
    let medium = s.shot(&Look {
        aa: Aa::Off,
        ..Look::default()
    });
    let high = s.shot(&look(true, 1));
    if refused(&s.r) {
        return;
    }
    let back = s.shot(&Look {
        aa: Aa::Off,
        ..Look::default()
    });
    let c = N / 2;
    let corner = twin(Vec3::new(HALF, 0.0, HALF));
    let mid = twin(floor_at(c, c));
    let m = pixel(&medium, N, c, c);
    let h = pixel(&high, N, c, c);
    let hc = pixel(&high, N, 0, 0);
    eprintln!(
        "centre: medium {m:?} (corners' term {corner:.4} -> {}), high {h:?} (twin {mid:.4} -> {}), high image corner {hc:?}",
        byte(corner),
        byte(mid)
    );
    // Medium: the four corners take the same term, so every pixel is it.
    assert!(
        m[0].abs_diff(byte(corner)) <= 1,
        "Medium is the per-vertex value"
    );
    assert!(m[0] < 8, "Medium's centre is dim");
    // High: the twin at that pixel's floor point, and brighter than the corners.
    assert!(
        h[0].abs_diff(byte(mid)) <= 1,
        "High is the twin at the pixel"
    );
    assert!(h[0] > hc[0] + 50, "the centre is brighter than the corners");
    let w = worst(&high, twin);
    eprintln!("High against the twin, every 8th pixel: worst step {w}");
    assert!(w <= 1);
    assert!(medium == back, "Medium is exact after High");
    // The same per pixel at 4 samples, where the adapter draws them.
    let ms = s.shot(&look(true, 4));
    if s.r.msaa() == 4 {
        let w4 = worst(&ms, twin);
        eprintln!("High at 4 samples against the twin: worst step {w4}");
        assert!(w4 <= 1);
        let back4 = s.shot(&Look {
            aa: Aa::Off,
            ..Look::default()
        });
        assert!(medium == back4, "Medium is exact after High at 4 samples");
    } else {
        eprintln!("this adapter draws 1 sample: the 4-sample half is not checked");
    }
}

/// A prelit floor (COL0 128, a Static sun it must not take): per pixel the
/// light is COL0 x the point term and no sun term appears; with the light
/// off High is byte-identical to Medium.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn prelit_floor_takes_the_point_light_per_pixel_and_no_sun() {
    let mut s = Scene::new(LightPath::Prelit, COL0);
    let high = s.shot(&look(true, 1));
    if refused(&s.r) {
        return;
    }
    let vcol = srgb_encode(f32::from(COL0) / 255.0);
    let w = worst(&high, |p| vcol * twin(p));
    eprintln!("prelit High against COL0 x twin: worst step {w}");
    assert!(w <= 1);
    s.r.set_point_lights(Vec::new());
    let dark_high = s.shot(&look(true, 1));
    let dark_medium = s.shot(&Look {
        aa: Aa::Off,
        ..Look::default()
    });
    assert!(
        dark_high == dark_medium,
        "without a point light High draws the prelit floor as Medium"
    );
    assert!(
        dark_high.chunks(4).all(|p| p[..3] == [0, 0, 0]),
        "the Static sun is not added"
    );
}

/// A 4-sample look builds the 1-sample pixel-light set too, so the quality
/// governor's first step (MSAA off) builds nothing mid-game.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn a_four_sample_look_also_builds_the_one_sample_set() {
    let mut s = Scene::new(LightPath::VertexLit, 0);
    s.r.set_look(&look(true, 4));
    if refused(&s.r) {
        return;
    }
    if s.r.msaa() != 4 {
        eprintln!("this adapter draws 1 sample: not checked");
        return;
    }
    let one = s.r.pass_key().with_samples(1).with_pixel_lights(true);
    assert!(s.r.pass_is_built(one), "the 1-sample set is built ahead");
    assert!(s.r.pass_is_built(one.with_samples(4)));
}
