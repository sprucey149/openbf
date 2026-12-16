//! Headless GPU test of Enhanced water (`render::Look::water`, issue #198):
//! a flat water quad at y = 0 over a ground slope that rises out of it
//! toward the eye. At Classic the water cuts a hard line at the shore; at
//! Enhanced its blend weight rises with the depth of the ground under it
//! over `water_enhanced::SHORE_M`. FXAA is off so only the water moves
//! pixels. Ignored by default: needs a real adapter (`scripts/gpu_tests.sh`).

use glam::{Mat4, Vec3, Vec4};
use render::{Aa, Camera, DrawCmd, Fog, LightPath, Lighting, Look, MeshData, Renderer, Water};

use crate::common::{pixel, upload_tex};

const W: u32 = 96;
const H: u32 = 160;
/// `water_enhanced::SHORE_M`.
const SHORE_M: f32 = 0.5;
/// The ground: y = SLOPE (z - SHORE_Z), under the water past SHORE_Z.
const SLOPE: f32 = 0.12;
const SHORE_Z: f32 = -7.0;

fn look(water: Water, msaa: u32) -> Look {
    Look {
        aa: Aa::Off,
        msaa,
        water,
        ..Look::default()
    }
}

fn camera() -> Camera {
    Camera {
        position: Vec3::new(0.0, 4.0, 0.0),
        pitch: -0.5,
        ..Camera::default()
    }
}

/// Depth (m) under the water plane of the ground seen through the middle
/// column's pixel `row`, or None where the ray meets the ground above it.
fn ground_depth(row: u32) -> Option<f32> {
    let cam = camera();
    let inv = cam.view_proj(W as f32 / H as f32).inverse();
    let ndc_y = 1.0 - 2.0 * (row as f32 + 0.5) / H as f32;
    let ndc_x = 2.0 * ((W / 2) as f32 + 0.5) / W as f32 - 1.0;
    let at = |d: f32| {
        let p = inv * Vec4::new(ndc_x, ndc_y, d, 1.0);
        p.truncate() / p.w
    };
    let (o, far) = (cam.position, at(0.5));
    let dir = far - o;
    // y = SLOPE (z - SHORE_Z) along o + t dir.
    let t = (SLOPE * (o.z - SHORE_Z) - o.y) / (dir.y - SLOPE * dir.z);
    let hit = o + dir * t;
    (t > 0.0 && hit.y < 0.0).then_some(-hit.y)
}

struct Scene {
    r: Renderer,
    ground: DrawCmd,
    water: DrawCmd,
    /// A second texture for a layer drawn over the water (the foam).
    foam_tex: render::TextureHandle,
}

impl Scene {
    fn new() -> Self {
        Self::with([0.1, 0.1, 0.1, 1.0], [0.9, 0.9, 0.9, 0.6], false)
    }

    /// The scene with the ground colour `ground_rgba`, and the water tinted
    /// `tint`, flat or (`normal`) on the PC reflection path.
    fn with(ground_rgba: [f32; 4], tint: [f32; 4], normal: bool) -> Self {
        let mut r = Renderer::new_headless(W, H).expect("headless renderer");
        r.lighting = Lighting {
            sun_color: [0.0; 3],
            ambient_sky: [1.0; 3],
            ambient_ground: [1.0; 3],
            ..Lighting::default()
        };
        let quad = |r: &mut Renderer, y: [f32; 2]| {
            let (near, far) = (4.0, -80.0);
            r.add_mesh(&MeshData {
                positions: &[
                    [-40.0, y[0], near],
                    [40.0, y[0], near],
                    [40.0, y[1], far],
                    [-40.0, y[1], far],
                ],
                normals: &[[0.0, 1.0, 0.0]; 4],
                uvs: &[[0.0; 2]; 4],
                colors: None,
                indices: &[0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2],
            })
            .expect("quad upload")
        };
        let ground_y = |z: f32| SLOPE * (z - SHORE_Z);
        let ground = quad(&mut r, [ground_y(4.0), ground_y(-80.0)]);
        let water = quad(&mut r, [0.0, 0.0]);
        let ground =
            DrawCmd::flat(ground, ground_rgba, Mat4::IDENTITY).with_light(LightPath::Unlit);
        let tex = upload_tex(&mut r, 1, 1, &[255, 255, 255, 255], "water");
        let foam_tex = upload_tex(&mut r, 1, 1, &[255, 255, 255, 255], "foam");
        let mut water = DrawCmd::water(water, tex, tint, Mat4::IDENTITY);
        if normal {
            water = water.with_light(LightPath::WaterNormal);
        }
        Self {
            r,
            ground,
            water,
            foam_tex,
        }
    }

    /// The frame with the look, with or without the water.
    fn frame(&mut self, look: &Look, water: bool) -> Vec<u8> {
        self.r.set_look(look);
        let draws: Vec<DrawCmd> = match water {
            true => vec![self.ground, self.water],
            false => vec![self.ground],
        };
        self.r
            .render(&camera(), &draws, [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        self.r.capture_rgba().expect("capture").0
    }
}

/// The middle column's red at `row`, in linear light (the blend's units).
fn red(frame: &[u8], row: u32) -> f32 {
    let c = f32::from(pixel(frame, W, W / 2, row)[0]) / 255.0;
    let linear = if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    };
    linear * 255.0
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn shore_fade(msaa: u32, normal: bool) {
    let path = if normal { "pc reflection" } else { "flat" };
    let name = format!("enhanced {path} water at msaa {msaa}");
    // The PC path shows the ground through the water tinted by the draw's
    // colour, so its ground is bright and its tint takes out the red.
    let mut s = match normal {
        false => Scene::new(),
        true => Scene::with([0.8, 0.8, 0.8, 1.0], [0.2, 0.9, 0.9, 1.0], true),
    };
    s.r.set_look(&look(Water::Enhanced, msaa));
    if s.r.current_look().water != Water::Enhanced {
        let backend = s.r.adapter_info().backend;
        assert_eq!(backend, wgpu::Backend::Gl, "{name}: refused on {backend:?}");
        eprintln!("{name}: SKIPPED, OpenGL draws Classic water");
        return;
    }
    if s.r.msaa() != msaa {
        eprintln!("{name}: SKIPPED, this adapter draws 1 sample");
        return;
    }
    let bare = s.frame(&look(Water::Classic, msaa), false);
    let classic = s.frame(&look(Water::Classic, msaa), true);
    eprintln!("{name}: classic frame {:016x}", fnv(&classic));
    let enhanced = s.frame(&look(Water::Enhanced, msaa), true);
    let again = s.frame(&look(Water::Classic, msaa), true);
    assert!(
        again == classic,
        "{name}: Classic after Enhanced is byte-exact"
    );

    // The water's share of each row of the middle column, from the shore out.
    let mut rows: Vec<(u32, f32, f32)> = Vec::new();
    for row in (0..H).rev() {
        let Some(depth) = ground_depth(row) else {
            continue;
        };
        let full = red(&classic, row) - red(&bare, row);
        if normal && full.abs() <= 20.0 {
            // Past the ground's far edge: nothing to tint on the PC path.
            continue;
        }
        assert!(
            full.abs() > 20.0,
            "{name}: row {row} shows the water ({full})"
        );
        let share = (red(&enhanced, row) - red(&bare, row)) / full;
        rows.push((row, depth, share));
        if std::env::var_os("WATER_ROWS").is_some() {
            eprintln!("row {row} depth {depth:.3} share {share:.3} full {full}");
        }
    }
    assert!(rows.len() > 20, "{name}: {} water rows", rows.len());
    let (first, last) = (rows[0], rows[rows.len() - 1]);
    eprintln!(
        "{name}: shore row {} depth {:.3} share {:.3}",
        first.0, first.1, first.2
    );
    assert!(first.2 < 0.25, "{name}: soft at the shore ({first:?})");
    assert!(last.2 > 0.97, "{name}: full past the fade ({last:?})");
    let mut worst: f32 = 0.0;
    for w in rows.windows(2) {
        assert!(
            w[1].2 >= w[0].2 - 0.02,
            "{name}: monotonic from the shore ({:?} then {:?})",
            w[0],
            w[1]
        );
        let want = (w[1].1 / SHORE_M).min(1.0);
        worst = worst.max((w[1].2 - want).abs());
    }
    let fading = rows.iter().filter(|r| r.2 < 0.95).count();
    eprintln!("{name}: {fading} rows fading, worst error against depth / SHORE_M {worst:.3}");
    assert!(fading >= 3, "{name}: the fade spans rows ({fading})");
    // The PC path blends in display bytes and its test quad is two-sided,
    // so its share in linear red is not depth / SHORE_M; it must still be
    // soft at the shore, rise monotonically and be full past SHORE_M.
    if !normal {
        assert!(worst < 0.08, "{name}: follows depth / SHORE_M ({worst})");
    }
}

#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_water_fades_in_from_the_shore() {
    shore_fade(1, false);
}

#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_water_fades_in_from_the_shore_at_msaa_4() {
    shore_fade(4, false);
}

/// With a water fog colour, deep water at Enhanced turns toward it (depth
/// absorption); Classic shows the ground through the same water.
#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_water_absorbs_toward_its_fog_colour_with_depth() {
    let mut s = Scene::new();
    s.r.lighting.water_fog = Some(Fog {
        color: [0.0, 0.0, 1.0],
        near: 1000.0,
        far: 2000.0,
    });
    s.r.set_look(&look(Water::Enhanced, 1));
    if s.r.current_look().water != Water::Enhanced {
        eprintln!("SKIPPED: this adapter draws Classic water");
        return;
    }
    let classic = s.frame(&look(Water::Classic, 1), true);
    let enhanced = s.frame(&look(Water::Enhanced, 1), true);
    let rows: Vec<(u32, f32)> = (0..H)
        .filter_map(|r| ground_depth(r).map(|d| (r, d)))
        .collect();
    let deep = rows.iter().find(|r| (4.0..6.0).contains(&r.1)).unwrap();
    let blue = |f: &[u8], row| {
        let p = pixel(f, W, W / 2, row);
        f32::from(p[2]) - f32::from(p[0])
    };
    let (c, e) = (blue(&classic, deep.0), blue(&enhanced, deep.0));
    eprintln!(
        "deepest row {} ({:.2} m): blue - red classic {c} enhanced {e}",
        deep.0, deep.1
    );
    assert!(c.abs() < 4.0, "Classic shows no fog colour ({c})");
    assert!(
        e > 40.0,
        "Enhanced turns deep water toward the fog colour ({e})"
    );
    // Shallower water absorbs less.
    let shallow = rows.iter().find(|r| (1.0..1.5).contains(&r.1)).unwrap();
    assert!(
        blue(&enhanced, shallow.0) < e,
        "absorption grows with depth"
    );
}

/// A map whose only fog is the world's distance fog, with no water fog of
/// its own (every BF1 map): Enhanced absorbs toward the water's own colour,
/// never the fog's. BF1 Kashyyyk 2 authors a red far fog (255, 0, 0 from
/// 1000 m, checked against the original game) that turned its sea red.
#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_water_never_absorbs_toward_the_world_fog() {
    let mut s = Scene::new();
    s.r.lighting.fog = Some(Fog {
        color: [1.0, 0.0, 0.0],
        near: 1000.0,
        far: 2000.0,
    });
    s.r.set_look(&look(Water::Enhanced, 1));
    if s.r.current_look().water != Water::Enhanced {
        eprintln!("SKIPPED: this adapter draws Classic water");
        return;
    }
    let classic = s.frame(&look(Water::Classic, 1), true);
    let enhanced = s.frame(&look(Water::Enhanced, 1), true);
    let deep = row_at(4.0..6.0);
    let cast = |f: &[u8]| -blue(f, deep.0);
    let (c, e) = (cast(&classic), cast(&enhanced));
    let (lc, le) = (red(&classic, deep.0), red(&enhanced, deep.0));
    eprintln!(
        "world fog only: deep row {} ({:.2} m) red - blue classic {c} enhanced {e}; \
         linear red classic {lc:.1} enhanced {le:.1}",
        deep.0, deep.1
    );
    assert!(c.abs() < 4.0, "Classic shows no fog colour ({c})");
    assert!(e.abs() < 4.0, "Enhanced takes no fog colour ({e})");
    // The water (0.9 grey) still hides the dark ground more with depth.
    assert!(le > lc + 10.0, "deep water turns toward its own colour");
}

/// The PC reflection's target: half the view at Classic, the view's size at
/// Enhanced.
#[test]
#[ignore = "requires a GPU adapter"]
fn the_reflection_is_full_size_at_enhanced() {
    let mut s = Scene::new();
    let normal = DrawCmd {
        light: LightPath::WaterNormal,
        ..s.water
    };
    let draw = |r: &mut Renderer, water| {
        r.set_look(&look(water, 1));
        r.render(&camera(), &[s.ground, normal], [0.0; 4])
            .expect("frame");
        let _ = r.capture_rgba().expect("capture");
        r.water_reflect_size()
    };
    assert_eq!(draw(&mut s.r, Water::Classic), Some([W / 2, H / 2]));
    let enhanced = draw(&mut s.r, Water::Enhanced);
    if s.r.water() == Water::Enhanced {
        assert_eq!(enhanced, Some([W, H]));
    } else {
        eprintln!("SKIPPED the Enhanced half: this adapter draws Classic water");
    }
    assert_eq!(draw(&mut s.r, Water::Classic), Some([W / 2, H / 2]));
}

#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_pc_reflection_water_fades_in_from_the_shore() {
    shore_fade(1, true);
}

/// Blue minus red at the middle column's `row`.
fn blue(frame: &[u8], row: u32) -> f32 {
    let p = pixel(frame, W, W / 2, row);
    f32::from(p[2]) - f32::from(p[0])
}

/// A pixel row of the middle column whose ground lies `depth` metres under
/// the water.
fn row_at(depth: std::ops::Range<f32>) -> (u32, f32) {
    (0..H)
        .filter_map(|r| ground_depth(r).map(|d| (r, d)))
        .find(|r| depth.contains(&r.1))
        .expect("a row at that depth")
}

/// The PC reflection path absorbs too: deep water turns toward the fog
/// colour at Enhanced, not at Classic.
#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_pc_reflection_water_absorbs_with_depth() {
    let mut s = Scene::with([0.1, 0.1, 0.1, 1.0], [0.9, 0.9, 0.9, 1.0], true);
    s.r.lighting.water_fog = Some(Fog {
        color: [0.0, 0.0, 1.0],
        near: 1000.0,
        far: 2000.0,
    });
    s.r.set_look(&look(Water::Enhanced, 1));
    if s.r.current_look().water != Water::Enhanced {
        eprintln!("SKIPPED: this adapter draws Classic water");
        return;
    }
    let classic = s.frame(&look(Water::Classic, 1), true);
    let enhanced = s.frame(&look(Water::Enhanced, 1), true);
    let deep = row_at(4.0..6.0);
    let shallow = row_at(1.0..1.5);
    let (c, e) = (blue(&classic, deep.0), blue(&enhanced, deep.0));
    let es = blue(&enhanced, shallow.0);
    eprintln!(
        "pc path: deep row {} ({:.2} m) blue - red classic {c} enhanced {e}; shallow {es}",
        deep.0, deep.1
    );
    assert!(c.abs() < 4.0, "Classic shows no fog colour ({c})");
    assert!(
        e > 40.0,
        "Enhanced turns deep water toward the fog colour ({e})"
    );
    assert!(es < e, "absorption grows with depth");
}

/// The PC reflection path with only the world's distance fog: it has no
/// colour of its own, so it absorbs nothing and never turns toward the fog.
#[test]
#[ignore = "requires a GPU adapter"]
fn enhanced_pc_reflection_water_never_absorbs_toward_the_world_fog() {
    let mut s = Scene::with([0.1, 0.1, 0.1, 1.0], [0.9, 0.9, 0.9, 1.0], true);
    s.r.lighting.fog = Some(Fog {
        color: [1.0, 0.0, 0.0],
        near: 1000.0,
        far: 2000.0,
    });
    s.r.set_look(&look(Water::Enhanced, 1));
    if s.r.current_look().water != Water::Enhanced {
        eprintln!("SKIPPED: this adapter draws Classic water");
        return;
    }
    let classic = s.frame(&look(Water::Classic, 1), true);
    let enhanced = s.frame(&look(Water::Enhanced, 1), true);
    let deep = row_at(4.0..6.0);
    let (c, e) = (-blue(&classic, deep.0), -blue(&enhanced, deep.0));
    eprintln!(
        "pc path, world fog only: deep row {} ({:.2} m) red - blue classic {c} enhanced {e}",
        deep.0, deep.1
    );
    assert!(c.abs() < 4.0, "Classic shows no fog colour ({c})");
    assert!(e.abs() < 4.0, "Enhanced takes no fog colour ({e})");
}

/// The ocean's foam is a second draw of the same surface. Named with
/// `set_water_foam` it draws without absorption, so a clear foam layer over
/// the water leaves the frame as it was: the scene behind is absorbed once.
#[test]
#[ignore = "requires a GPU adapter"]
fn the_foam_layer_does_not_absorb_a_second_time() {
    let mut s = Scene::new();
    s.r.lighting.water_fog = Some(Fog {
        color: [0.0, 0.0, 1.0],
        near: 1000.0,
        far: 2000.0,
    });
    s.r.set_look(&look(Water::Enhanced, 1));
    if s.r.current_look().water != Water::Enhanced {
        eprintln!("SKIPPED: this adapter draws Classic water");
        return;
    }
    // Clear foam (alpha 0), as on a still ocean plane.
    let foam = DrawCmd::water(
        s.water.mesh,
        s.foam_tex,
        [1.0, 1.0, 1.0, 0.0],
        Mat4::IDENTITY,
    );
    let (ground, water) = (s.ground, s.water);
    let draw = |s: &mut Scene, draws: &[DrawCmd]| {
        s.r.render(&camera(), draws, [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        s.r.capture_rgba().expect("capture").0
    };
    let deep = row_at(4.0..6.0);
    s.r.set_water_foam(Some(s.foam_tex));
    let once = draw(&mut s, &[ground, water]);
    let with_foam = draw(&mut s, &[ground, water, foam]);
    s.r.set_water_foam(None);
    let unnamed = draw(&mut s, &[ground, water, foam]);
    let (a, b, c) = (
        blue(&once, deep.0),
        blue(&with_foam, deep.0),
        blue(&unnamed, deep.0),
    );
    eprintln!("foam: deep row blue - red once {a}, with foam {b}, foam not named {c}");
    assert!(
        (a - b).abs() <= 2.0,
        "the foam absorbs nothing ({a} then {b})"
    );
    assert!(
        c > b + 10.0,
        "an unnamed second layer absorbs again ({b} then {c})"
    );
}

/// Distance (m) from the eye to where the middle column's pixel `row` meets
/// the water plane, or None where it looks above it.
fn water_dist(row: u32) -> Option<f32> {
    let cam = camera();
    let inv = cam.view_proj(W as f32 / H as f32).inverse();
    let ndc_y = 1.0 - 2.0 * (row as f32 + 0.5) / H as f32;
    let ndc_x = 2.0 * ((W / 2) as f32 + 0.5) / W as f32 - 1.0;
    let p = inv * Vec4::new(ndc_x, ndc_y, 0.5, 1.0);
    let dir = p.truncate() / p.w - cam.position;
    let t = -cam.position.y / dir.y;
    (t > 0.0).then(|| (dir * t).length())
}

/// A water draw with a far cull band stops at it: past the band the frame
/// shows the ground alone, nearer it shows the water. The band's discard
/// needs the culling pipeline, so this fails if the run's may_discard is
/// ignored. Classic is the control.
#[test]
#[ignore = "requires a GPU adapter"]
fn the_far_cull_cuts_enhanced_water_as_it_cuts_classic() {
    const CULL_M: f32 = 16.0;
    let mut s = Scene::new();
    // The shader reads the eye distance interpolated from the vertices, so
    // the water here is a grid of 2 m cells, close to the true distance.
    let (cell, nx, nz) = (2.0_f32, 10_u16, 22_u16);
    let mut positions = Vec::new();
    for k in 0..=nz {
        for i in 0..=nx {
            let x = f32::from(i) * cell - f32::from(nx) * cell / 2.0;
            positions.push([x, 0.0, 4.0 - f32::from(k) * cell]);
        }
    }
    let mut indices = Vec::new();
    for k in 0..nz {
        for i in 0..nx {
            let a = u32::from(k * (nx + 1) + i);
            let (b, c, d) = (a + 1, a + u32::from(nx) + 1, a + u32::from(nx) + 2);
            indices.extend_from_slice(&[a, b, d, a, d, c, a, d, b, a, c, d]);
        }
    }
    let n = positions.len();
    let grid =
        s.r.add_mesh(&MeshData {
            positions: &positions,
            normals: &vec![[0.0, 1.0, 0.0]; n],
            uvs: &vec![[0.0; 2]; n],
            colors: None,
            indices: &indices,
        })
        .expect("grid upload");
    let ground = s.ground;
    let water = DrawCmd {
        mesh: grid,
        ..s.water
    };
    let culled = water.with_cull(Some(CULL_M));
    let near = (0..H)
        .rev()
        .find(|&r| water_dist(r).is_some_and(|d| (CULL_M - 4.0..CULL_M - 2.0).contains(&d)))
        .expect("a row nearer than the band");
    let far = (0..H)
        .rev()
        .find(|&r| water_dist(r).is_some_and(|d| d > CULL_M + 2.0))
        .expect("a row past the band");
    for water_look in [Water::Classic, Water::Enhanced] {
        let lk = look(water_look, 1);
        s.r.set_look(&lk);
        if s.r.water() != water_look {
            eprintln!("SKIPPED {water_look:?}: this adapter draws Classic water");
            continue;
        }
        let mut draw = |draws: &[DrawCmd]| {
            s.r.render(&camera(), draws, [0.0, 0.0, 0.0, 1.0])
                .expect("frame");
            s.r.capture_rgba().expect("capture").0
        };
        let bare = draw(&[ground]);
        let whole = draw(&[ground, water]);
        let cut = draw(&[ground, culled]);
        let (b, w, c) = (red(&bare, far), red(&whole, far), red(&cut, far));
        eprintln!("{water_look:?}: near row {near}, far row {far}: bare {b} whole {w} cut {c}");
        assert!(
            (w - b).abs() > 20.0,
            "{water_look:?}: the water shows past the band ({b} then {w})"
        );
        assert!(
            (c - b).abs() <= 2.0,
            "{water_look:?}: cut past the band ({b} then {c})"
        );
        let (bn, wn, cn) = (red(&bare, near), red(&whole, near), red(&cut, near));
        assert!(
            (wn - bn).abs() > 20.0,
            "{water_look:?}: the water shows nearer the band ({bn} then {wn})"
        );
        assert!(
            (wn - cn).abs() <= 2.0,
            "{water_look:?}: kept nearer the band ({wn} then {cn})"
        );
    }
}
