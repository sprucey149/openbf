//! Headless GPU test of soft particles (`render::Look::soft_particles`,
//! issue #198): one large sprite at a fixed depth crosses a vertical wall
//! that recedes from left to right. Without soft particles the sprite shows
//! a hard cut where it meets the wall; with them its share rises over the
//! fade depth in front of the wall. FXAA is off so only the fade moves
//! pixels. Ignored by default: needs a real adapter (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3};
use render::{
    Aa, Camera, DrawCmd, LightPath, Look, MeshData, ParticleDraw, ParticleShape, Renderer,
};

use crate::common::{pixel, upload_tex};

const W: u32 = 256;
const H: u32 = 128;
/// The sprite's view depth (m) and the wall's slope: z = -DEPTH - SLOPE x.
const DEPTH: f32 = 5.0;
const SLOPE: f32 = 0.5;
/// `soft_particles::FADE_M`.
const FADE_M: f32 = 0.5;

fn look(soft_particles: bool, msaa: u32) -> Look {
    Look {
        aa: Aa::Off,
        msaa,
        soft_particles,
        ..Look::default()
    }
}

/// The wall's depth past the sprite (m) on the ray through column `x`.
fn behind(x: u32) -> f32 {
    let cam = Camera::default();
    let ndc = 2.0 * (x as f32 + 0.5) / W as f32 - 1.0;
    let a = ndc * (cam.fov_y * 0.5).tan() * (W as f32 / H as f32);
    DEPTH / (1.0 - SLOPE * a) - DEPTH
}

struct Scene {
    r: Renderer,
    wall: DrawCmd,
    sprite: ParticleDraw,
}

impl Scene {
    fn new(additive: bool) -> Self {
        let mut r = Renderer::new_headless(W, H).expect("headless renderer");
        let wall = |x: f32| [x, 0.0, -DEPTH - SLOPE * x];
        let p = [wall(-8.0), wall(30.0)];
        let mesh = r
            .add_mesh(&MeshData {
                positions: &[
                    [p[0][0], -30.0, p[0][2]],
                    [p[1][0], -30.0, p[1][2]],
                    [p[1][0], 30.0, p[1][2]],
                    [p[0][0], 30.0, p[0][2]],
                ],
                normals: &[[0.0, 0.0, 1.0]; 4],
                uvs: &[[0.0; 2]; 4],
                colors: None,
                indices: &[0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2],
            })
            .expect("wall upload");
        let wall =
            DrawCmd::flat(mesh, [0.1, 0.1, 0.1, 1.0], Mat4::IDENTITY).with_light(LightPath::Unlit);
        let tex = upload_tex(&mut r, 1, 1, &[255, 255, 255, 255], "sprite");
        let pos = Vec3::new(0.0, 0.0, -DEPTH);
        let sprite = ParticleDraw {
            shape: ParticleShape::Sprite {
                pos,
                half: 12.0,
                angle: 0.0,
                uv: [0.0, 0.0, 1.0, 1.0],
            },
            key: pos,
            color: if additive {
                [100, 100, 100, 255]
            } else {
                [255, 255, 255, 160]
            },
            texture: Some(tex),
            additive,
        };
        Self { r, wall, sprite }
    }

    /// The middle row's red channel with the look, with or without the sprite.
    fn row(&mut self, look: &Look, sprite: bool) -> (Vec<u8>, Vec<u8>) {
        self.r.set_look(look);
        let draws = if sprite {
            vec![self.sprite.clone()]
        } else {
            Vec::new()
        };
        self.r.set_particles(draws);
        self.r
            .render(&Camera::default(), &[self.wall], [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        let (buf, w, _) = self.r.capture_rgba().expect("capture");
        let row = (0..W).map(|x| pixel(&buf, w, x, H / 2)[0]).collect();
        (row, buf)
    }
}

/// The sprite's share per column of the middle row, 0..1: (row with the
/// sprite - wall alone) / (the hard row - wall alone).
fn shares(soft: &[u8], hard: &[u8], wall: &[u8]) -> Vec<f32> {
    (0..W as usize)
        .map(|x| {
            let full = f32::from(hard[x]) - f32::from(wall[x]);
            if full.abs() < 4.0 {
                0.0
            } else {
                (f32::from(soft[x]) - f32::from(wall[x])) / full
            }
        })
        .collect()
}

fn run(additive: bool, msaa: u32) {
    let name = format!(
        "soft {} sprite at msaa {msaa}",
        if additive { "additive" } else { "alpha" }
    );
    let mut s = Scene::new(additive);
    s.r.set_look(&look(true, msaa));
    if !s.r.current_look().soft_particles || s.r.msaa() != msaa {
        eprintln!("{name}: SKIPPED, this adapter draws no soft particles or {msaa} samples");
        return;
    }
    let (wall, _) = s.row(&look(false, msaa), false);
    let (hard, hard_frame) = s.row(&look(false, msaa), true);
    let (soft, _) = s.row(&look(true, msaa), true);
    let (_, hard_again) = s.row(&look(false, msaa), true);
    assert!(
        hard_again == hard_frame,
        "{name}: the hard look after the soft one is byte-exact"
    );

    // The crossing: the first column where the wall lies behind the sprite.
    let cross = (0..W).find(|&x| behind(x) > 0.0).expect("the wall crosses");
    let full_at = (0..W).find(|&x| behind(x) >= FADE_M).expect("full share");
    let hard_share = shares(&hard, &hard, &wall);
    let soft_share = shares(&soft, &hard, &wall);

    // Hard: hidden left of the crossing, full right of it, a step between.
    for x in 0..W as usize {
        let b = behind(x as u32);
        if b < -0.05 {
            assert_eq!(hard[x], wall[x], "{name}: column {x} is behind the wall");
        } else if b > 0.05 {
            assert!(
                hard[x] > wall[x] + 20,
                "{name}: column {x}: the hard sprite shows ({} over {})",
                hard[x],
                wall[x]
            );
        }
    }

    // Soft: rises monotonically from the crossing to full over FADE_M.
    let mut worst = 0.0f32;
    for x in cross as usize..W as usize {
        let want = (behind(x as u32) / FADE_M).clamp(0.0, 1.0);
        let got = soft_share[x];
        worst = worst.max((got - want).abs());
        assert!(
            (got - want).abs() <= 0.06,
            "{name}: column {x}, {:.3} m behind: share {got:.3}, want {want:.3}",
            behind(x as u32)
        );
        if x > cross as usize {
            assert!(
                soft[x] >= soft[x - 1],
                "{name}: column {x} falls ({} after {})",
                soft[x],
                soft[x - 1]
            );
        }
    }
    let ramp = full_at - cross;
    let shown: Vec<String> = (cross.saturating_sub(2)..(full_at + 3).min(W))
        .map(|x| {
            format!(
                "{x}:{:.2}m hard {:.2} soft {:.2}",
                behind(x),
                hard_share[x as usize],
                soft_share[x as usize]
            )
        })
        .collect();
    eprintln!(
        "{name}: crossing at column {cross}, full share at {full_at} ({ramp} columns \
         over {FADE_M} m), worst share error {worst:.3}\n  {}",
        shown.join("\n  ")
    );
    assert!(ramp >= 8, "{name}: the fade spans {ramp} columns");
    assert!(
        soft_share[cross as usize] < 0.2,
        "{name}: the soft share starts near 0 at the crossing"
    );
    assert!(
        hard_share[cross as usize + 1] > 0.9,
        "{name}: the hard share steps to full at the crossing"
    );
}

/// A large sprite crossing a receding wall at one sample.
#[test]
#[ignore = "requires a GPU adapter"]
fn soft_particle_fade() {
    run(true, 1);
    run(false, 1);
}

/// The same at 4x MSAA: the particles read the resolved depth.
#[test]
#[ignore = "requires a GPU adapter"]
fn soft_particle_fade_at_msaa_4() {
    run(true, 4);
    run(false, 4);
}

/// A solid mesh (explosion debris) beside a soft sprite: the solid run
/// writes depth, so it may not draw in the read-only particle pass. The
/// frame must draw, the debris must hide the sprite behind it, and the
/// sprite must still fade at the wall.
fn solid_with_soft(msaa: u32) {
    let name = format!("solid mesh with a soft sprite at msaa {msaa}");
    let mut s = Scene::new(false);
    s.r.set_look(&look(true, msaa));
    if !s.r.current_look().soft_particles || s.r.msaa() != msaa {
        eprintln!("{name}: SKIPPED, this adapter draws no soft particles or {msaa} samples");
        return;
    }
    // A green triangle 2 m in front of the sprite, right of the fade, drawn
    // after the sprite (nearer) as the runs sort far to near.
    let z = -DEPTH + 2.0;
    let debris = ParticleDraw {
        shape: ParticleShape::SolidMesh {
            tris: vec![
                (Vec3::new(1.5, -1.0, z), [0.0, 0.0]),
                (Vec3::new(3.0, -1.0, z), [1.0, 0.0]),
                (Vec3::new(2.25, 1.0, z), [0.5, 1.0]),
            ],
        },
        key: Vec3::new(2.25, 0.0, z),
        color: [20, 200, 20, 255],
        texture: s.sprite.texture,
        additive: false,
    };
    let mut frame = |soft: bool, sprite: bool| {
        s.r.set_look(&look(soft, msaa));
        let mut draws = vec![debris.clone()];
        if sprite {
            draws.insert(0, s.sprite.clone());
        }
        s.r.set_particles(draws);
        s.r.render(&Camera::default(), &[s.wall], [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        let (buf, w, _) = s.r.capture_rgba().expect("capture");
        (0..W).map(|x| pixel(&buf, w, x, H / 2)).collect::<Vec<_>>()
    };
    let hard = frame(false, true);
    let soft = frame(true, true);
    let debris_only = frame(true, false);
    let green: Vec<u32> = (0..W)
        .filter(|&x| debris_only[x as usize][1] > 100 && debris_only[x as usize][0] < 60)
        .collect();
    assert!(
        green.len() > 4,
        "{name}: the debris shows on the middle row"
    );
    // Inner columns only: the edges mix with what lies behind.
    let green = &green[2..green.len().saturating_sub(2).max(2)];
    for &x in green {
        let (h, s2) = (hard[x as usize], soft[x as usize]);
        assert_eq!(
            h, debris_only[x as usize],
            "{name}: column {x}: hard debris over the sprite"
        );
        assert_eq!(
            s2, debris_only[x as usize],
            "{name}: column {x}: soft debris over the sprite"
        );
    }
    // Right of the debris, where the sprite crosses the wall, the soft frame
    // still differs from the hard one.
    let cross = (0..W).find(|&x| behind(x) > 0.0).expect("the wall crosses");
    let fade_end = (0..W).find(|&x| behind(x) >= FADE_M).expect("full share");
    let moved = (cross..fade_end)
        .filter(|&x| soft[x as usize] != hard[x as usize])
        .count();
    eprintln!(
        "{name}: {} debris columns, {moved} faded columns",
        green.len()
    );
    assert!(moved > 0, "{name}: the sprite still fades at the wall");
}

/// Solid runs with soft ones, at one sample and at 4x MSAA.
#[test]
#[ignore = "requires a GPU adapter"]
fn soft_particles_with_solid_debris() {
    solid_with_soft(1);
    solid_with_soft(4);
}
