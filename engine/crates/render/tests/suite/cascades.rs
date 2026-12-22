//! Headless GPU tests of the sun shadow cascades (`render::Look::shadow_cascades`,
//! issue #198): a flat ground 1 km across, unlit grey, and a red panel
//! 8 m above it about 60 m from the eye. The sun throws the panel's shadow
//! 8 m to its right, past the near map's 32 m: High (2 cascades, PCF 3)
//! draws it, Medium (the near map alone) does not. FXAA is off so only the
//! shadow moves pixels. Ignored by default: needs a real adapter
//! (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3};
use render::{Aa, Camera, DrawCmd, LightPath, Look, MeshData, MeshHandle, Renderer};

const W: u32 = 256;
const H: u32 = 160;
const GROUND: [f32; 4] = [0.65, 0.65, 0.65, 1.0];
const PANEL: [f32; 4] = [0.9, 0.1, 0.1, 1.0];

fn medium() -> Look {
    Look {
        aa: Aa::Off,
        ..Look::default()
    }
}

fn cascades(count: u8, pcf: u8, msaa: u32) -> Look {
    Look {
        aa: Aa::Off,
        shadow_cascades: count,
        shadow_pcf: pcf,
        msaa,
        ..Look::default()
    }
}

struct Scene {
    r: Renderer,
    /// The ground's tilt about the view axis, radians.
    tilt: f32,
    ground: MeshHandle,
    panel: MeshHandle,
}

impl Scene {
    fn new(sun: Vec3) -> Self {
        let mut r = Renderer::new_headless(W, H).expect("headless renderer");
        let quad = |r: &mut Renderer, h: f32| {
            r.add_mesh(&MeshData {
                positions: &[[-h, 0.0, -h], [-h, 0.0, h], [h, 0.0, h], [h, 0.0, -h]],
                normals: &[[0.0, 1.0, 0.0]; 4],
                uvs: &[[0.0; 2]; 4],
                colors: None,
                indices: &[0, 1, 2, 0, 2, 3],
            })
            .expect("quad")
        };
        let ground = quad(&mut r, 500.0);
        let panel = quad(&mut r, 8.0);
        r.lighting.sun_dir = sun;
        r.set_sun_shadows(true);
        Self {
            r,
            tilt: 0.0,
            ground,
            panel,
        }
    }

    /// The frame from 20 m up, looking down at the panel `at` metres ahead.
    fn shot(&mut self, look: &Look, at: Option<f32>, eye_x: f32) -> Vec<u8> {
        self.shot_toward(look, at, at.unwrap_or(60.0), eye_x)
    }

    /// As [`Scene::shot`], looking down toward a point `ahead` metres out.
    fn shot_toward(&mut self, look: &Look, at: Option<f32>, ahead: f32, eye_x: f32) -> Vec<u8> {
        let ground = DrawCmd::flat(self.ground, GROUND, Mat4::from_rotation_z(self.tilt))
            .with_light(LightPath::Unlit);
        let mut draws = vec![ground];
        if let Some(z) = at {
            draws.push(
                DrawCmd::flat(
                    self.panel,
                    PANEL,
                    Mat4::from_translation(Vec3::new(0.0, 8.0, -z)),
                )
                .with_light(LightPath::Unlit),
            );
        }
        let camera = Camera {
            position: Vec3::new(eye_x, 20.0, 0.0),
            pitch: -(20.0f32 / ahead).atan(),
            far: 600.0,
            ..Camera::default()
        };
        self.r.set_look(look);
        self.r
            .render(&camera, &draws, [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        self.r.capture_rgba().expect("capture").0
    }
}

fn is_panel(p: &[u8; 4]) -> bool {
    p[0] > p[1] + 40
}

/// Ground pixels (not the panel's) darker in `img` than in `bare` by more
/// than 20 levels.
fn shadowed(img: &[u8], bare: &[u8]) -> usize {
    img.as_chunks::<4>()
        .0
        .iter()
        .zip(bare.as_chunks::<4>().0)
        .filter(|(p, b)| !is_panel(p) && p[0] + 20 < b[0])
        .count()
}

/// Ground pixels (not the panel's) that differ at all.
fn ground_moved(img: &[u8], bare: &[u8]) -> usize {
    img.as_chunks::<4>()
        .0
        .iter()
        .zip(bare.as_chunks::<4>().0)
        .filter(|(p, b)| !is_panel(p) && p != b)
        .count()
}

fn hash(img: &[u8]) -> u64 {
    // FNV-1a, for comparing a frame with another tree's.
    img.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A caster 60 m out: High shadows the ground behind it, Medium leaves
/// that ground exactly as without the caster, and Medium after High is
/// the Medium frame again.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn a_caster_60_m_out_shadows_at_high_and_not_at_medium() {
    if crate::common::skipped_without("a_caster_60_m_out_shadows_at_high_and_not_at_medium", |r| {
        r.set_sun_shadows(true);
        r.current_look().sun_shadows
    }) {
        return;
    }
    let mut s = Scene::new(Vec3::new(1.0, -1.0, 0.3));
    let bare_medium = s.shot(&medium(), None, 0.0);
    let med = s.shot(&medium(), Some(60.0), 0.0);
    println!("medium frame hash {:016x}", hash(&med));
    assert!(
        med.as_chunks::<4>().0.iter().any(is_panel),
        "the panel shows"
    );
    assert_eq!(
        ground_moved(&med, &bare_medium),
        0,
        "Medium draws no shadow past 32 m"
    );
    for msaa in [1, 4] {
        // Twice: a far map kept from the frame before may still hold its caster.
        s.shot(&cascades(2, 3, msaa), None, 0.0);
        let bare = s.shot(&cascades(2, 3, msaa), None, 0.0);
        // Twice too: a far map is redrawn every other frame, so a new caster
        // shows there from the next frame at the latest.
        s.shot(&cascades(2, 3, msaa), Some(60.0), 0.0);
        let high = s.shot(&cascades(2, 3, msaa), Some(60.0), 0.0);
        let n = shadowed(&high, &bare);
        println!("High (msaa {msaa}): {n} ground pixels in the panel's shadow");
        assert!(n > 200, "High shadows the ground behind the panel: {n}");
        // The shadow lies right of the panel, as the sun throws it.
        let right = high
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bare.as_chunks::<4>().0)
            .enumerate()
            .filter(|(i, (p, b))| !is_panel(p) && p[0] + 20 < b[0] && *i as u32 % W > W / 2)
            .count();
        assert!(right * 10 > n * 9, "{right} of {n} right of centre");
        // A second frame (the far map kept, not redrawn) is the same.
        let again = s.shot(&cascades(2, 3, msaa), Some(60.0), 0.0);
        assert!(again == high, "a kept far map draws the same frame");
        assert!(
            s.shot(&medium(), Some(60.0), 0.0) == med,
            "Medium is exact after High"
        );
    }
    // Ultra: the same caster in the middle cascade, and one 150 m out in
    // the far one (seen looking 100 m out). Each look drawn twice, so both
    // far maps are redrawn for it.
    for (at, ahead, least) in [(60.0, 60.0, 200), (150.0, 100.0, 15)] {
        let ultra = cascades(3, 5, 1);
        s.shot_toward(&ultra, None, ahead, 0.0);
        let bare = s.shot_toward(&ultra, None, ahead, 0.0);
        s.shot_toward(&ultra, Some(at), ahead, 0.0);
        let ultra = s.shot_toward(&ultra, Some(at), ahead, 0.0);
        let n = shadowed(&ultra, &bare);
        println!("Ultra, panel {at} m out: {n} shadowed ground pixels");
        assert!(n > least, "Ultra shadows the ground {at} m out: {n}");
        // High reaches 120 m only.
        let high = cascades(2, 3, 1);
        s.shot_toward(&high, Some(at), ahead, 0.0);
        let h = s.shot_toward(&high, Some(at), ahead, 0.0);
        let past = shadowed(&h, &bare);
        assert_eq!(past == 0, at > 120.0, "High, panel {at} m out: {past}");
    }
    assert!(
        s.shot(&medium(), Some(60.0), 0.0) == med,
        "Medium is exact after Ultra"
    );
}

/// No acne: a lit flat ground with no other caster is no darker at High
/// or Ultra than at Medium anywhere, by more than one 8-bit step, at a
/// high and a low sun, and as the eye moves.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn a_flat_lit_plane_has_no_acne() {
    let suns = [Vec3::new(0.45, -1.0, 0.25), Vec3::new(1.0, -0.35, 0.4)];
    // Flat, and tilted 0.3 rad either way: one side toward a low sun, one
    // side near grazing.
    for (sun, tilt) in [
        (suns[0], 0.0),
        (suns[1], 0.0),
        (suns[1], 0.3),
        (suns[1], -0.3),
    ] {
        let mut s = Scene::new(sun);
        s.tilt = tilt;
        for eye_x in [0.0, 0.37, 13.1] {
            for look in [cascades(2, 3, 1), cascades(3, 5, 1), cascades(2, 3, 4)] {
                // Medium at the same samples: MSAA alone moves the horizon.
                let med = s.shot(&cascades(1, 1, look.msaa), None, eye_x);
                let img = s.shot(&look, None, eye_x);
                let worst = img
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(med.as_chunks::<4>().0)
                    .map(|(p, m)| m[0].saturating_sub(p[0]))
                    .max()
                    .unwrap_or(0);
                println!(
                    "sun {sun:?} tilt {tilt} eye x {eye_x}: {} cascades pcf {} msaa {}: darkest step {worst}",
                    look.shadow_cascades, look.shadow_pcf, look.msaa
                );
                assert!(worst <= 1, "acne: {worst} levels darker than Medium");
            }
        }
    }
}

/// A frame the window gave no image for draws no far map, so the next frame
/// draws them all: it is the frame after a drawn one.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn a_skipped_frame_leaves_no_undrawn_far_map() {
    let sun = Vec3::new(1.0, -1.0, 0.3);
    for (count, at, ahead) in [(2, 60.0, 60.0), (3, 60.0, 60.0), (3, 150.0, 100.0)] {
        let look = cascades(count, 3, 1);
        // Both parities of the every-other-frame redraw.
        for drawn in [0, 1] {
            let shot = |skip: bool| {
                let mut s = Scene::new(sun);
                for _ in 0..drawn {
                    s.shot_toward(&look, None, ahead, 0.0);
                }
                s.r.skip_frames = skip;
                s.shot_toward(&look, Some(at), ahead, 40.0);
                s.r.skip_frames = false;
                s.shot_toward(&look, Some(at), ahead, 40.0)
            };
            let (want, got) = (shot(false), shot(true));
            let off = ground_moved(&got, &want);
            assert_eq!(off, 0, "{count} cascades, {at} m, {drawn} drawn before");
        }
    }
}

/// Frames skipped for a long time (a hidden window) do not pile up uploads.
#[test]
#[cfg(target_os = "linux")]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn skipped_frames_do_not_queue_uploads() {
    let mut s = Scene::new(Vec3::new(1.0, -1.0, 0.3));
    let draws =
        vec![DrawCmd::flat(s.ground, GROUND, Mat4::IDENTITY).with_light(LightPath::Unlit); 4_000];
    s.r.cull = false;
    let mut frames = |n: usize, skip: bool| {
        s.r.skip_frames = skip;
        for _ in 0..n {
            s.r.render(&Camera::default(), &draws, [0.0; 4])
                .expect("frame");
        }
        // The process's address space, MB: mapped staging buffers count here.
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
        let pages: usize = statm.split(' ').next().unwrap().parse().unwrap();
        pages * 4 / 1024
    };
    frames(5, false);
    let before = frames(20, true);
    let after = frames(300, true);
    println!("{before} MB, then {after} MB after 300 more skipped frames");
    assert!(after < before + 40, "{before} MB -> {after} MB");
}
