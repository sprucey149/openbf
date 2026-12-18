//! Headless GPU tests of ambient occlusion (`render::Look::ao`, issue #198).
//! A floor (y = 0) and, for the corner, a wall (z = -1) meeting it, seen
//! from 2 m up and 3 m back, looking at the crease. The occlusion a frame
//! finds is read by the next one (`ssao.rs`), so every AO shot is the second
//! of two identical frames. FXAA is off so only the light moves pixels.
//! Ignored by default: needs a real adapter (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3};
use render::{Aa, Ao, BumpDesc, Camera, DrawCmd, LightPath, Lighting, Look, MeshData, Renderer};

use crate::common::{pixel, tex_desc, upload_tex};

const N: u32 = 128;
/// COL0 of the floor and of the wall: different, so the crease shows.
const FLOOR: u8 = 255;
const WALL: u8 = 160;

fn camera() -> Camera {
    Camera {
        position: Vec3::new(0.0, 2.0, 3.0),
        // Straight at the crease (0, 0, -1).
        pitch: -(2.0f32 / 4.0).atan(),
        ..Camera::default()
    }
}

fn look(ao: Ao, msaa: u32) -> Look {
    Look {
        aa: Aa::Off,
        msaa,
        ao,
        ..Look::default()
    }
}

struct Scene {
    r: Renderer,
    draws: Vec<DrawCmd>,
}

impl Scene {
    /// The floor, and the wall when `wall`, drawn on light path `path`.
    /// `sun`: the default sun, else only the ambient lights (0.5 grey).
    fn new(path: LightPath, wall: bool, sun: bool) -> Self {
        Self::build(path, wall, sun, false)
    }

    /// [`Scene::new`], with a flat PC normal map on both quads when `bump`.
    fn build(path: LightPath, wall: bool, sun: bool, bump: bool) -> Self {
        let mut r = Renderer::new_headless(N, N).expect("headless renderer");
        r.lighting = Lighting {
            sun_color: if sun { [1.0, 1.0, 0.95] } else { [0.0; 3] },
            ambient_sky: [0.5; 3],
            ambient_ground: [0.5; 3],
            ..Lighting::default()
        };
        let white = if bump {
            let texel: &[u8] = &[255; 4];
            let normal: &[u8] = &[128, 128, 255, 255];
            let (base, mips) = ([texel], [normal]);
            let mut desc = tex_desc(1, 1, &base, "white bump");
            desc.bump = Some(BumpDesc {
                width: 1,
                height: 1,
                mips: &mips,
            });
            r.add_texture(&desc).expect("bump texture")
        } else {
            upload_tex(&mut r, 1, 1, &[255; 4], "white")
        };
        let h = 10.0;
        let mut quad = |positions: [[f32; 3]; 4], normal: [f32; 3], c: u8| {
            let mesh = r
                .add_mesh(&MeshData {
                    positions: &positions,
                    normals: &[normal; 4],
                    uvs: &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                    colors: Some(&[[c, c, c, 255]; 4]),
                    indices: &[0, 1, 2, 0, 2, 3],
                })
                .expect("quad");
            DrawCmd::textured(mesh, white, Mat4::IDENTITY).with_light(path)
        };
        let mut draws = vec![quad(
            [[-h, 0.0, -1.0], [h, 0.0, -1.0], [h, 0.0, h], [-h, 0.0, h]],
            [0.0, 1.0, 0.0],
            FLOOR,
        )];
        if wall {
            draws.push(quad(
                [[-h, 0.0, -1.0], [h, 0.0, -1.0], [h, h, -1.0], [-h, h, -1.0]],
                [0.0, 0.0, 1.0],
                WALL,
            ));
        }
        Self { r, draws }
    }

    /// The second of two frames at `look`.
    fn shot(&mut self, look: &Look) -> Vec<u8> {
        self.r.set_look(look);
        for _ in 0..2 {
            self.r
                .render(&camera(), &self.draws, [0.0, 0.0, 0.0, 1.0])
                .expect("frame");
        }
        self.r.capture_rgba().expect("capture").0
    }
}

/// Whether the adapter turned AO off. Only OpenGL may (`ssao.rs`).
fn refused(r: &Renderer) -> bool {
    if r.current_look().ao != Ao::Off {
        return false;
    }
    let backend = r.adapter_info().backend;
    assert_eq!(
        backend,
        wgpu::Backend::Gl,
        "ambient occlusion was refused on {backend:?}"
    );
    eprintln!("OpenGL refused ambient occlusion: not checked");
    true
}

/// A flat lit floor is occluded nowhere: AO on draws it byte for byte as
/// AO off, at Half and Full, at 1 and 4 samples. Ambient light only: with
/// the sun the floor clamps at white and would hide any darkening.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn ssao_flat_is_one() {
    let mut s = Scene::new(LightPath::Lit, false, false);
    for msaa in [1, 4] {
        let off = s.shot(&look(Ao::Off, msaa));
        for ao in [Ao::Half, Ao::Full] {
            let on = s.shot(&look(ao, msaa));
            if refused(&s.r) {
                return;
            }
            let lit = (0..N * N).filter(|&i| on[i as usize * 4] > 0).count();
            eprintln!("{ao:?} at {msaa} samples: {lit} floor pixels");
            assert!(lit > (N * N / 3) as usize, "the floor fills the view");
            assert!(on == off, "{ao:?} at {msaa} samples moved a flat floor");
        }
    }
}

/// Column `x` of `img` from the bottom: the rows of the floor, nearest the
/// camera first, up to the crease (the first wall pixel).
fn floor_rows(img: &[u8], x: u32) -> Vec<(u32, u8)> {
    let wall_g = pixel(img, N, x, 0)[1];
    (0..N)
        .rev()
        .map(|y| (y, pixel(img, N, x, y)[1]))
        .take_while(|&(_, g)| g != wall_g)
        .collect()
}

/// An inside corner: the floor darkens toward the crease and is untouched
/// a radius away; the AO-off floor is flat within one step.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn ssao_darkens_an_inside_corner_toward_the_crease() {
    let mut s = Scene::new(LightPath::Lit, true, false);
    let off = s.shot(&look(Ao::Off, 1));
    for (ao, msaa) in [(Ao::Half, 1), (Ao::Full, 1), (Ao::Half, 4)] {
        let on = s.shot(&look(ao, msaa));
        if refused(&s.r) {
            return;
        }
        let x = N / 2;
        let floor_off = floor_rows(&off, x);
        // The same rows of the AO frame (the crease is found without AO).
        let floor_on: Vec<(u32, u8)> = floor_off
            .iter()
            .map(|&(y, _)| (y, pixel(&on, N, x, y)[1]))
            .collect();
        let flat = floor_off[0].1;
        assert!(
            floor_off.iter().all(|r| r.1.abs_diff(flat) <= 1),
            "AO off: a flat floor {:?}",
            floor_off.iter().map(|r| r.1).collect::<Vec<_>>()
        );
        let n = floor_off.len();
        assert!(
            n > 20 && n < N as usize,
            "the crease is in view: {n} floor rows"
        );
        let ratio: Vec<f32> = (0..n)
            .map(|i| f32::from(floor_on[i].1) / f32::from(floor_off[i].1))
            .collect();
        eprintln!(
            "{ao:?} at {msaa}: floor rows {n}, ratio from the camera to the crease {:?}",
            ratio
                .iter()
                .map(|r| (r * 100.0).round() / 100.0)
                .collect::<Vec<_>>()
        );
        // The near floor (the bottom quarter, about 2 m from the wall) is
        // exactly as without AO.
        assert!(
            floor_on[..n / 4] == floor_off[..n / 4],
            "{ao:?}: far from the crease is untouched"
        );
        // The last rows before the crease are darker, by more than a step.
        let near = &ratio[n.saturating_sub(3)..n];
        assert!(
            near.iter().all(|&r| r < 0.97),
            "{ao:?}: darker at the crease {near:?}"
        );
        // And it rises away from it: the crease's row is the darkest third.
        let mid = ratio[n / 2];
        assert!(ratio[n - 1] < mid, "{ao:?}: darkest at the crease");
    }
}

/// A PC bump corner with the sun straight down: the floor's ambient plus
/// sun is 1.5, clamped at 1, so taking the occluded ambient off before the
/// clamp leaves the floor exact. The wall takes no sun and darkens.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn ssao_takes_a_bump_draws_ambient_before_its_clamp() {
    let mut s = Scene::build(LightPath::Lit, true, true, true);
    s.r.lighting.sun_dir = Vec3::new(0.0, -1.0, 0.0);
    let off = s.shot(&look(Ao::Off, 1));
    for ao in [Ao::Half, Ao::Full] {
        let on = s.shot(&look(ao, 1));
        if refused(&s.r) {
            return;
        }
        let x = N / 2;
        let floor = floor_rows(&off, x);
        let n = floor.len();
        assert!(n > 20 && n < N as usize, "the crease is in view: {n}");
        let floor_on: Vec<(u32, u8)> = floor
            .iter()
            .map(|&(y, _)| (y, pixel(&on, N, x, y)[1]))
            .collect();
        assert!(
            floor_on == floor,
            "{ao:?}: a sunlit bump floor darkened {:?}",
            floor_on.iter().map(|r| r.1).collect::<Vec<_>>()
        );
        // The wall just above the crease is darker, so the AO ran.
        let y = floor[n - 1].0 - 1;
        let (w_off, w_on) = (pixel(&off, N, x, y)[1], pixel(&on, N, x, y)[1]);
        assert!(w_on < w_off, "{ao:?}: the wall darkens {w_on} < {w_off}");
    }
}

/// Baked light is never darkened: a prelit corner (COL0, no dynamic light
/// but the sun Prelit takes) is byte-identical with AO on and off.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn ssao_leaves_prelit_light_alone() {
    let mut s = Scene::new(LightPath::Prelit, true, true);
    let off = s.shot(&look(Ao::Off, 1));
    let on = s.shot(&look(Ao::Half, 1));
    if refused(&s.r) {
        return;
    }
    assert!(on == off, "AO moved a prelit corner");
    // The same scene lit Lit does move, so the AO ran.
    let mut lit = Scene::new(LightPath::Lit, true, true);
    let lit_off = lit.shot(&look(Ao::Off, 1));
    let lit_on = lit.shot(&look(Ao::Half, 1));
    assert!(lit_on != lit_off, "AO darkens the Lit corner");
}

/// Medium after a High look with AO (and the rest of High) is byte-exact.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn medium_after_high_with_ao_is_exact() {
    let mut s = Scene::new(LightPath::Lit, true, true);
    let medium = s.shot(&Look::default());
    let high = Look {
        msaa: 4,
        pixel_lights: true,
        hdr: true,
        ao: Ao::Half,
        ..Look::default()
    };
    let h = s.shot(&high);
    if refused(&s.r) {
        return;
    }
    let back = s.shot(&Look::default());
    assert!(h != medium, "High differs");
    assert!(back == medium, "Medium is exact after High with AO");
}
