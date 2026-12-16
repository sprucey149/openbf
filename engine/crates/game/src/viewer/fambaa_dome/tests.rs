use super::*;
use core::sim::{FambaaRole, Sim};
use core::vehicle::{VehicleKind, VehicleSpec};
use core::weapon::HealthType;

fn spec_at(pos: Vec3) -> VehicleSpec {
    VehicleSpec {
        kind: VehicleKind::Turret,
        class: 0,
        home_team: Some(0),
        neutral_when_empty: true,
        spawn_pad: None,
        pos,
        yaw: 0.0,
        max_health: 10_000.0,
        health_type: HealthType::Vehicle,
        seats: Vec::new(),
    }
}

/// A sim with the shield fambaa at `centre` and its dome up.
fn domed(centre: Vec3) -> Sim {
    let mut s = Sim::empty(3);
    s.hover_params = vec![None];
    s.walker_params = vec![None];
    s.seat_setup = vec![None];
    s.blast_setup = vec![None];
    s.hull_parts = vec![None];
    s.add_fambaa(FambaaRole::Shield, spec_at(centre));
    s.fambaa_shield.on = true;
    s.fambaa_shield.points = core::sim::SHIELD_MAX;
    assert!(s.dome().is_some());
    s
}

/// The mesh as `FUN_003879a8` builds it: 10 rows by 33 columns, the first
/// row a step below the origin, the second on it, the last the crown; V from
/// about 1 at the ground (ragged) to 0 on the crown, U four wraps round.
#[test]
fn the_dome_mesh_is_the_originals_ten_rows_round_the_turn() {
    let g = dome_grid(60.0, 30.0);
    assert_eq!(g.len(), DOME_ROWS * (DOME_SEGMENTS + 1));
    assert_eq!(dome_indices().count(), 9 * 32 * 6);
    let row = DOME_SEGMENTS + 1;
    let below = (std::f32::consts::PI / 16.0).sin() * -30.0;
    assert!((g[0].pos.y - below).abs() < 1e-4);
    assert!(g[row].pos.y.abs() < 1e-4);
    assert!((g[row].pos.x - 60.0).abs() < 1e-3);
    let crown = g[(DOME_ROWS - 1) * row];
    assert!((crown.pos - Vec3::new(0.0, 30.0, 0.0)).length() < 1e-3);
    assert!((crown.normal - Vec3::Y).length() < 1e-4);
    for v in &g {
        assert!((v.normal.length() - 1.0).abs() < 1e-4);
        // The ellipsoid's own surface.
        let q = v.pos / Vec3::new(60.0, 30.0, 60.0);
        assert!((q.length() - 1.0).abs() < 1e-4);
    }
    for c in 0..=DOME_SEGMENTS {
        let a = c as f32 * std::f32::consts::TAU / 32.0;
        assert_eq!(g[(DOME_ROWS - 1) * row + c].uv[1], 0.0);
        let ground = g[row + c].uv[1];
        assert!((ground - (1.0 - 1.0 / 9.0 + 0.08 * wobble(a))).abs() < 1e-5);
        assert!((g[c].uv[0] - c as f32 / 8.0).abs() < 1e-6);
    }
    assert!((g[DOME_SEGMENTS].uv[0] - 4.0).abs() < 1e-6);
    // The wobble's weights bound it.
    assert!((0..360).all(|d| wobble((d as f32).to_radians()).abs() <= 1.0));
}

/// `FUN_0037c390`: 0 to 1 over `TurnOnTime`, 1 to 0 over `TurnOffTime`,
/// then gone.
#[test]
fn the_dome_grows_over_ten_seconds_and_shrinks_over_two() {
    assert_eq!(dome_grow(true, 0.0, 10.0, 2.0), Some(0.0));
    assert_eq!(dome_grow(true, 5.0, 10.0, 2.0), Some(0.5));
    assert_eq!(dome_grow(true, 30.0, 10.0, 2.0), Some(1.0));
    assert_eq!(dome_grow(false, 0.0, 10.0, 2.0), Some(1.0));
    assert_eq!(dome_grow(false, 1.0, 10.0, 2.0), Some(0.5));
    assert_eq!(dome_grow(false, 2.0, 10.0, 2.0), None);
}

/// The viewer follows the sim's dome: grown from tick 1, a feed lost
/// shrinks it over 2 s, the shield fambaa's death takes it at once, and the
/// sim is never written.
#[test]
fn the_dome_follows_the_sims_dome_and_never_writes_it() {
    let mut s = domed(Vec3::new(5.0, 1.0, -7.0));
    let mut v = DomeVisual::default();
    s.tick = 1;
    let p = v.follow(&s, 10.0, 2.0).unwrap();
    assert_eq!(p.grow, 0.0);
    assert_eq!(p.centre, Vec3::new(5.0, 1.0, -7.0));
    s.tick = 151;
    let p = v.follow(&s, 10.0, 2.0).unwrap();
    assert!((p.grow - 0.5).abs() < 1e-4, "{}", p.grow);
    s.tick = 1000;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 1.0);
    // A viewer that first sees the dome late sees it fully grown.
    assert_eq!(
        DomeVisual::default().follow(&s, 10.0, 2.0).unwrap().grow,
        1.0
    );
    let before = s.fambaa_shield;
    s.fambaa_shield.on = false;
    s.tick = 1030;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 1.0);
    s.tick = 1060;
    assert!((v.follow(&s, 10.0, 2.0).unwrap().grow - 0.5).abs() < 1e-4);
    s.tick = 1090;
    assert!(v.follow(&s, 10.0, 2.0).is_none());
    assert!(!s.fambaa_shield.on);
    assert_eq!(s.fambaa_shield.points, before.points);
    // No dome ever seen: nothing.
    assert!(DomeVisual::default().follow(&s, 10.0, 2.0).is_none());
    // The shield fambaa dead: gone at once, as the sim's dome is.
    let mut s = domed(Vec3::ZERO);
    let mut v = DomeVisual::default();
    s.tick = 900;
    assert!(v.follow(&s, 10.0, 2.0).is_some());
    s.fambaa_shield.on = false;
    s.fambaas[0].died = Some(900);
    s.tick = 901;
    assert!(v.follow(&s, 10.0, 2.0).is_none());
}

/// A lost feed that comes back: the sim's dome turns on again at full
/// strength, and the viewer restarts the grow from 0 over `TurnOnTime`, the
/// crown first (PROVISIONAL, see [`DomeVisual::follow`]).
#[test]
fn a_dome_turned_back_on_grows_again_from_the_crown() {
    let mut s = domed(Vec3::ZERO);
    let mut v = DomeVisual::default();
    s.tick = 900;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 1.0);
    // The feed lost: off, shrinking.
    s.fambaa_shield.on = false;
    s.tick = 930;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 1.0);
    s.tick = 945;
    assert!((v.follow(&s, 10.0, 2.0).unwrap().grow - 0.75).abs() < 1e-4);
    // Back on before it shrank away: the grow restarts from 0.
    s.fambaa_shield.on = true;
    s.tick = 960;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 0.0);
    assert!(s.dome().is_some(), "the sim's dome is fully up meanwhile");
    s.tick = 1110;
    assert!((v.follow(&s, 10.0, 2.0).unwrap().grow - 0.5).abs() < 1e-4);
    s.tick = 1260;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 1.0);
    // Back on after it shrank away: the same.
    s.fambaa_shield.on = false;
    s.tick = 1300;
    assert!(v.follow(&s, 10.0, 2.0).is_some());
    s.tick = 1400;
    assert!(v.follow(&s, 10.0, 2.0).is_none());
    s.fambaa_shield.on = true;
    s.tick = 1401;
    assert_eq!(v.follow(&s, 10.0, 2.0).unwrap().grow, 0.0);
    s.tick = 1551;
    assert!((v.follow(&s, 10.0, 2.0).unwrap().grow - 0.5).abs() < 1e-4);
}

/// The game draws the dome from inside too (the maintainer's call), at the
/// same look as from outside.
#[test]
fn the_dome_is_drawn_from_inside_as_from_outside() {
    const { assert!(DOME_DRAW_INSIDE) };
    let mut s = domed(Vec3::ZERO);
    s.tick = 900;
    let pose = DomeVisual::default().follow(&s, 10.0, 2.0).unwrap();
    let inside = Vec3::new(0.0, 2.0, 30.0);
    let outside = Vec3::new(0.0, 2.0, 110.0);
    assert!(dome_drawn_from(&pose, inside, DOME_DRAW_INSIDE));
    assert!(!dome_drawn_from(&pose, inside, false));
    assert!(dome_drawn_from(&pose, outside, DOME_DRAW_INSIDE));
    let flat = DomePose { grow: 0.0, ..pose };
    assert!(!dome_drawn_from(&flat, outside, true));
    let mesh = Arc::new(shell_mesh(&dome_grid(60.0, 30.0), 60.0, 30.0));
    let at = |p: Vec3| {
        let cam = Camera {
            position: p,
            ..Camera::default()
        };
        dome_draw(&mesh, &pose, &record_look(), &cam, Vec3::Y).unwrap()
    };
    let (a, b) = (at(inside), at(outside));
    assert_eq!(a.look, b.look, "one look inside and out");
    assert!(a.contains(inside) && !b.contains(outside));
}

/// The record's look: white `Color`, the real sheet's mean, its
/// `SpecularColor`.
fn record_look() -> DomeLook {
    DomeLook {
        color: [255; 4],
        specular_color: [240, 160, 255, 255],
        scroll_rate: 0.1,
        sheet_tint: DOME_SHEET_FALLBACK,
        inside: true,
    }
}

/// The tints are lavender in the body and cyan-leaning on the rim, neither
/// white; every opacity is bounded well below 1 (the shell tints, it never
/// blows out).
#[test]
fn the_shell_is_lavender_with_a_cyan_rim_and_bounded() {
    let l = shell_look(&record_look());
    let [r, g, b] = l.body;
    assert!(b > r && r > g, "lavender body {:?}", l.body);
    let [rr, rg, rb] = l.rim;
    assert!(rb >= rg && rg > rr, "cyan-leaning rim {:?}", l.rim);
    assert!(l.body.iter().chain(&l.rim).all(|&c| c < 0.9));
    assert!(l.base_alpha < 0.1 && l.max_alpha < 0.5);
    assert!(l.base_alpha + l.rim_alpha >= l.max_alpha * 0.8);
    assert!(l.emissive_max <= 0.06);
    assert!(l.back_weight < 1.0);
    // A sheet's mean is weighted by its alpha; a clear sheet has none.
    let px = [[100, 40, 200, 255], [255, 255, 255, 0]].concat();
    assert_eq!(mean_colour(&px), Some([100, 40, 200]));
    assert_eq!(mean_colour(&[9, 9, 9, 0]), None);
}

/// The original's mesh goes over as it is: one vertex per grid point with V
/// as the grow coordinate, the same triangles.
#[test]
fn the_shell_mesh_is_the_dome_grid() {
    let g = dome_grid(60.0, 30.0);
    let m = shell_mesh(&g, 60.0, 30.0);
    assert_eq!(m.vertices.len(), g.len());
    assert_eq!(m.vertices.len(), 330);
    assert!(m
        .indices
        .iter()
        .copied()
        .map(usize::from)
        .eq(dome_indices()));
    for (v, d) in m.vertices.iter().zip(&g) {
        assert_eq!(v.pos, d.pos.to_array());
        assert_eq!(v.grow_v, d.uv[1]);
    }
}

/// The pattern's chart keeps the cells regular: from the crown to the
/// ground ring of the 60 x 30 m dome a cell's size stays within 15 % of one
/// size and its width over its height within 15 % of 1 (the chart's growth
/// along a meridian against its growth along a parallel, per metre of
/// shell); the crown is the origin and the azimuth is kept.
#[test]
fn the_chart_keeps_cells_one_size_and_shape() {
    let (r, h) = (60.0f32, 30.0f32);
    let (mut small, mut big, mut worst) = (f32::MAX, 0.0f32, 1.0f32);
    for step in 1..=180 {
        let t = (step as f32 * 0.5).to_radians();
        let e = 1e-3;
        let (s0, s1) = (t - e, t + e);
        let arc = |a: f32| {
            let (sn, cs) = a.sin_cos();
            (r * r * cs * cs + h * h * sn * sn).sqrt()
        };
        let along = (chart_radius(r, h, s1) - chart_radius(r, h, s0)) / (2.0 * e * arc(t));
        let across = chart_radius(r, h, t) / (r * t.sin());
        let size = (along * across).sqrt();
        small = small.fmin(size);
        big = big.fmax(size);
        worst = worst.fmax((along / across).fmax(across / along));
    }
    assert!(big / small <= 1.15, "size {small}..{big}");
    assert!(worst <= 1.15, "shape {worst}");
    let m = shell_mesh(&dome_grid(r, h), r, h);
    for v in &m.vertices {
        let p = Vec3::from_array(v.pos);
        let [x, z] = v.pattern;
        if p.x.hypot(p.z) > 1.0 {
            assert!((z.atan2(x) - p.z.atan2(p.x)).sin().abs() < 1e-4);
        } else {
            assert!(v.pattern[0].hypot(v.pattern[1]) < 1e-2);
        }
    }
}

/// The sheet's shift follows the grow and scrolls round; the lattice drifts
/// a quarter turn per scroll unit; nothing is drawn at grow 0.
#[test]
fn the_sheet_follows_the_grow_and_scrolls_round() {
    let mut pose = DomePose {
        centre: Vec3::ZERO,
        rot: Quat::IDENTITY,
        half: Vec3::new(60.0, 30.0, 60.0),
        grow: 0.0,
        age: 0.0,
    };
    assert_eq!(sheet_shift(&pose, 0.1), [0.0, 1.0]);
    pose.grow = 0.25;
    pose.age = 12.5;
    let [u, v] = sheet_shift(&pose, 0.1);
    assert!((u - 0.25).abs() < 1e-5 && (v - 0.75).abs() < 1e-6);
    pose.age = 10.0;
    let quarter = std::f32::consts::FRAC_PI_2;
    assert!((lattice_drift(&pose, 0.1) - quarter).abs() < 1e-5);
    pose.grow = 0.0;
    let mesh = Arc::new(shell_mesh(&dome_grid(60.0, 30.0), 60.0, 30.0));
    assert!(dome_draw(&mesh, &pose, &record_look(), &Camera::default(), Vec3::Y).is_none());
}

/// The game's shell for a sim at `tick` seen from `cam`.
fn shell_at(tick: u64, on: bool, cam: &Camera) -> Option<EnergyDome> {
    let mut s = domed(Vec3::ZERO);
    s.tick = tick;
    s.fambaa_shield.on = on;
    let pose = DomeVisual::default().follow(&s, 10.0, 2.0)?;
    let mesh = Arc::new(shell_mesh(&dome_grid(60.0, 30.0), 60.0, 30.0));
    dome_draw(&mesh, &pose, &record_look(), cam, Vec3::new(0.6, 0.7, 0.1))
}

fn render_frame(r: &mut Renderer, cam: &Camera, bg: [f64; 4], dome: Option<EnergyDome>) -> Vec<u8> {
    r.set_energy_dome(dome);
    r.set_particles(Vec::new());
    r.render(cam, &[], bg).unwrap();
    r.capture_rgba().unwrap().0
}

fn px(rgba: &[u8], w: usize, x: usize, y: usize) -> [i32; 3] {
    let i = (y * w + x) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2]].map(i32::from)
}

/// FAMB-4 acceptance: the dome tints a known background lavender seen from
/// 110 m, its rim stronger than its face, and with the shield down (or not
/// yet grown) the frame is the background alone.
#[test]
#[ignore = "requires a headless GPU adapter"]
fn the_dome_draws_lavender_over_the_background_and_nothing_when_down() {
    const BG: [f64; 4] = [0.05, 0.08, 0.04, 1.0];
    let mut r = Renderer::new_headless(320, 240).expect("headless GPU");
    let cam = Camera {
        position: Vec3::new(0.0, 10.0, 110.0),
        ..Camera::default()
    };
    let up = render_frame(&mut r, &cam, BG, shell_at(900, true, &cam));
    let down = render_frame(&mut r, &cam, BG, None);
    let start = render_frame(&mut r, &cam, BG, shell_at(1, true, &cam));
    let (face, bg) = (px(&up, 320, 160, 120), px(&down, 320, 160, 120));
    eprintln!("dome {face:?}, shield down {bg:?}");
    assert_eq!(
        px(&up, 320, 4, 4),
        px(&down, 320, 4, 4),
        "the sky corner is untouched"
    );
    let add = [0, 1, 2].map(|c| face[c] - bg[c]);
    assert!(add[2] > 8, "blue added {add:?}");
    assert!(add[2] > add[0] && add[0] > add[1], "lavender, not {add:?}");
    assert_eq!(
        px(&start, 320, 160, 120),
        bg,
        "not grown at the round's start"
    );
    // The rim, along the row through the centre: the brightest blue is near
    // the silhouette, and bounded.
    let row: Vec<i32> = (0..320).map(|x| px(&up, 320, x, 120)[2]).collect();
    let peak = (0..320).max_by_key(|&x| row[x]).unwrap();
    assert!(
        !(110..210).contains(&peak),
        "rim brighter than the face: peak at {peak}"
    );
    assert!(row[peak] < 200, "the rim stays soft: {}", row[peak]);
}

/// Over a white sky (the sun) the shell tints, never adds: no channel goes
/// up, and blue stays highest.
#[test]
#[ignore = "requires a headless GPU adapter"]
fn over_white_the_dome_tints_and_never_adds() {
    const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
    let mut r = Renderer::new_headless(320, 240).expect("headless GPU");
    for cam in [
        Camera {
            position: Vec3::new(0.0, 10.0, 110.0),
            ..Camera::default()
        },
        Camera {
            position: Vec3::new(0.0, 2.0, 30.0),
            pitch: 0.3,
            ..Camera::default()
        },
        Camera {
            position: Vec3::new(0.0, 2.0, 61.0),
            yaw: 1.4,
            ..Camera::default()
        },
    ] {
        let shot = render_frame(&mut r, &cam, WHITE, shell_at(900, true, &cam));
        let mut tinted = 0;
        for p in shot.chunks(4) {
            if p[0] < 250 || p[1] < 250 {
                tinted += 1;
                assert!(p[2] >= p[0] && p[2] >= p[1], "tinted toward blue: {p:?}");
            }
        }
        assert!(tinted > 1000, "the shell shows over white: {tinted}");
    }
}

/// FAMB-4 acceptance, the inside view with a droideka: from 30 m inside the
/// dome, a raised droideka bubble 12 m ahead adds over the dome's tint.
/// `OPENBF_DOME_CAPTURE=<dir>` keeps the two frames (dome alone, dome and
/// bubble) as PNGs.
#[test]
#[ignore = "requires a headless GPU adapter"]
fn a_droideka_bubble_inside_the_dome_stacks_on_it() {
    const BG: [f64; 4] = [0.2, 0.3, 0.5, 1.0];
    let mut r = Renderer::new_headless(320, 240).expect("headless GPU");
    let cam = Camera {
        position: Vec3::new(0.0, 2.0, 30.0),
        ..Camera::default()
    };
    let white = super::super::upload_cpu_texture(
        &mut r,
        &crate::assets::CpuTexture {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            extra_mips: Vec::new(),
            blocks: None,
            detail: None,
            bump: None,
            env: None,
        },
        "bubble",
    )
    .ok();
    let shot = |r: &mut Renderer, bubble: bool, name: &str| {
        let mut out = Vec::new();
        if bubble {
            let deka = crate::viewer::droidekas::ShellLook {
                color: crate::viewer::droidekas::bubble_color("bf1"),
                specular_color: crate::viewer::droidekas::BUBBLE_SPEC_COLOR,
                texture: white,
                table: None,
            };
            crate::viewer::droidekas::shell_draws(
                Vec3::new(0.0, 2.0, 18.0),
                1.5,
                1.0,
                &cam,
                Vec3::NEG_Y,
                &deka,
                &mut out,
            );
        }
        r.set_energy_dome(shell_at(900, true, &cam));
        r.set_particles(out);
        r.render(&cam, &[], BG).unwrap();
        let (rgba, w, h) = r.capture_rgba().unwrap();
        if let Some(dir) = std::env::var_os("OPENBF_DOME_CAPTURE") {
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).unwrap();
        }
        rgba
    };
    let alone = shot(&mut r, false, "dome_in30_alone");
    let both = shot(&mut r, true, "dome_in30_droideka");
    let sum = |px: &[u8]| px.chunks(4).map(|p| u64::from(p[1])).sum::<u64>();
    eprintln!(
        "green sum alone {} with the bubble {}",
        sum(&alone),
        sum(&both)
    );
    assert!(sum(&both) > sum(&alone), "the bubble adds over the dome");
    // With the inside draw on, the dome is drawn from inside: the shell over
    // the sky moves it toward its lavender (red up against the blue sky).
    let empty = render_frame(&mut r, &cam, BG, None);
    let (top, sky) = (px(&alone, 320, 160, 10), px(&empty, 320, 160, 10));
    assert!(
        top != sky && top[0] > sky[0],
        "the shell over the sky from inside: {top:?} on {sky:?}"
    );
}

/// 4x MSAA (issue #198): the shell draws after the resolve and samples the
/// resolved depth for its soft contact with the ground. Away from geometry
/// edges the frame matches 1 sample within one 8-bit step (a nearest-sample
/// resolve failed this along the contact line, up to 23 steps). FXAA is off
/// so only MSAA can move pixels. `OPENBF_DOME_CAPTURE=<dir>` keeps the frames.
#[test]
#[ignore = "requires a headless GPU adapter"]
fn the_dome_at_msaa_4_matches_one_sample_away_from_edges() {
    const BG: [f64; 4] = [0.05, 0.08, 0.04, 1.0];
    let (w, h) = (320u32, 240u32);
    let mut r = Renderer::new_headless(w, h).expect("headless GPU");
    let quad = |r: &mut Renderer, p: [[f32; 3]; 4]| {
        r.add_mesh(&render::MeshData {
            positions: &p,
            normals: &[[0.0, 1.0, 0.0]; 4],
            uvs: &[[0.0; 2]; 4],
            colors: None,
            indices: &[0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2],
        })
        .unwrap()
    };
    let ground = quad(
        &mut r,
        [
            [-300.0, 0.0, -300.0],
            [300.0, 0.0, -300.0],
            [300.0, 0.0, 300.0],
            [-300.0, 0.0, 300.0],
        ],
    );
    // A slanted wall through the dome's side: diagonal edges for MSAA.
    let wall = quad(
        &mut r,
        [
            [-50.0, -5.0, 10.0],
            [-20.0, -5.0, 10.0],
            [-35.0, 40.0, 10.0],
            [-60.0, 30.0, 10.0],
        ],
    );
    let draws = [
        render::DrawCmd::flat(ground, [0.4, 0.35, 0.3, 1.0], glam::Mat4::IDENTITY)
            .with_light(render::LightPath::Unlit),
        render::DrawCmd::flat(wall, [0.7, 0.7, 0.75, 1.0], glam::Mat4::IDENTITY)
            .with_light(render::LightPath::Unlit),
    ];
    let cam = Camera {
        position: Vec3::new(0.0, 10.0, 110.0),
        ..Camera::default()
    };
    let shot = |r: &mut Renderer, msaa: u32, dome: bool| {
        r.set_look(&render::Look {
            aa: render::Aa::Off,
            msaa,
            ..render::Look::default()
        });
        r.set_energy_dome(dome.then(|| shell_at(900, true, &cam)).flatten());
        r.set_particles(Vec::new());
        r.render(&cam, &draws, BG).unwrap();
        r.capture_rgba().unwrap().0
    };
    let plain = shot(&mut r, 1, false);
    let one = shot(&mut r, 1, true);
    let four = shot(&mut r, 4, true);
    if r.msaa() != 4 {
        eprintln!("SKIPPED: this adapter draws 1 sample");
        return;
    }
    let plain_four = shot(&mut r, 4, false);
    if let Some(dir) = std::env::var_os("OPENBF_DOME_CAPTURE") {
        for (name, img) in [("plain", &plain), ("one", &one), ("four", &four)] {
            let path = std::path::Path::new(&dir).join(format!("dome_msaa_{name}.png"));
            image::save_buffer(path, img, w, h, image::ColorType::Rgba8).unwrap();
        }
    }
    let at = |b: &[u8], x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [b[i], b[i + 1], b[i + 2]]
    };
    // Pixels 2 px or more from any geometry edge of the frame without dome.
    let flat = |x: u32, y: u32| {
        let c = at(&plain, x, y);
        (y.saturating_sub(2)..=(y + 2).min(h - 1))
            .all(|yy| (x.saturating_sub(2)..=(x + 2).min(w - 1)).all(|xx| at(&plain, xx, yy) == c))
    };
    let (mut n, mut worst, mut tinted) = (0, 0u8, 0);
    for y in 0..h {
        for x in 0..w {
            if !flat(x, y) {
                continue;
            }
            n += 1;
            tinted += usize::from(at(&one, x, y) != at(&plain, x, y));
            let (a, b) = (at(&one, x, y), at(&four, x, y));
            let d = (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
            worst = worst.max(d);
            assert!(d <= 1, "({x}, {y}): {a:?} at 1 sample, {b:?} at 4");
        }
    }
    let edges = plain
        .iter()
        .zip(&plain_four)
        .filter(|(a, b)| a != b)
        .count()
        / 4;
    eprintln!(
        "dome at msaa 4: {n} pixels off the edges compared ({tinted} under the shell), \
         worst step {worst}; {edges} edge pixels moved without the dome"
    );
    assert!(
        tinted > 5000,
        "the shell covers the compared area ({tinted})"
    );
    assert!(edges > 50, "MSAA smoothed the wall's edges ({edges})");
}
