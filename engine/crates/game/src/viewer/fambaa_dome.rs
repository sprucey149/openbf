//! BF1 Naboo Plains' lavender dome (issue #174, card FAMB-4,
//! `analysis/plan/FAMBAA.md`, `analysis/re-fambaa-shield.md` section 6):
//! the shield fambaa's `fambaa_shield` record drawn while the sim's dome
//! ([`core::sim::Sim::dome`]) is up. Presentation only: it reads the sim and
//! writes nothing back; the grow and shrink below never reach the sim.
//!
//! What the original does (BF1 PS2, the `Shield` effect with its shape flag
//! set, as the record's `Type "fambaa"` sets it):
//! - the mesh is built once from the record (`FUN_003879a8`, its second
//!   branch): 33 columns round the full turn (2 pi / 32 a step) by 10 rows,
//!   row `r` at elevation `(r - 1) pi / 16`, so the first row sits one step
//!   below the fambaa's origin and the last is the crown; each vertex on the
//!   ellipsoid `(R cos e cos a, H sin e, R cos e sin a)` with
//!   `R = Radius`, `H = Height`, and its normal the ellipsoid's;
//! - its texture coordinates: U = the column / 8 (four wraps round the
//!   turn), V = `1 + 0.08 w(a) - r / 9` below the crown row and 0 on it,
//!   where `w` is a fixed sum of four cosines round the turn ([`wobble`]),
//!   so the dome's lower edge is ragged;
//! - the draw (`FUN_00388ee8`, the same branch) moves those coordinates by
//!   `(frac(age x ScrollRate), 1 - grow)`; the mesh itself never scales. The
//!   sheet (`fambaa_shield2`) ends in a bright band and then a clear row, so
//!   with V clamped the shell shows only where `V < grow`: the dome appears
//!   at the crown and its bright edge sweeps down to the ground as it grows,
//!   and back up to the crown as it shrinks;
//! - grow (`FUN_0037c390`): from 0 to 1 over `TurnOnTime` once turned on,
//!   from 1 to 0 over `TurnOffTime` once turned off, then removed;
//! - the record's `Color` and `SpecularColor`, each byte halved (128 = 1.0),
//!   go to the draw as its two colours, with the sheet and the shared
//!   `specular` table bound; the mesh's blend is `Cs x As + Cd`
//!   (`FUN_00389338`'s first record), depth tested;
//! - the draw has no inside test on this shape (the droideka's shape halves
//!   its colour from inside; this one does not).
//!
//! The record's `0xb28af6f4` (0.8) is read by neither the mesh, the update
//! nor the draw; it stays unread.
//!
//! What openbf draws (OURS, the maintainer's playtest call 2026-11-30: the
//! additive sheet and specular passes blew out to white close up, at grazing
//! angles and over the sun): the original's mesh, grow and scroll clock, but
//! drawn by the renderer's energy shell (`render::EnergyDome`): a
//! premultiplied tint that cannot saturate, a bounded Fresnel rim, a soft
//! contact with the ground, a drifting hexagon lattice and a soft grow front.
//! Its colours come from the record: the body from `Color` times the sheet's
//! mean colour, the rim from `SpecularColor` leaning toward cyan. The look's
//! numbers are the `DOME_*` constants below, picked from in-game captures
//! (outside, inside, close at a grazing angle, toward the sun).

use core::fmath::FloatExt;
use glam::{Quat, Vec3};
use render::{Camera, EnergyDome, EnergyDomeLook, EnergyDomeMesh, EnergyDomeVertex, Renderer};
use std::path::PathBuf;
use std::sync::Arc;

/// The mesh's steps round the turn (33 columns, the last on the first).
pub const DOME_SEGMENTS: usize = 32;
/// The mesh's rows, the first one step below the origin, the last the crown.
pub const DOME_ROWS: usize = 10;
/// The ragged edge: the wobble's share of V on every row below the crown.
pub const DOME_EDGE: f32 = 0.08;
/// The mesh's packed texture coordinates per unit (U = column x 256,
/// V x 2048 in `FUN_003879a8`). PROVISIONAL: the unit that brings the
/// sheet's bright band and clear last row to the ragged ground ring (at 4096
/// the ragged edge would never reach the sheet's end). trace: the VU
/// program's ST unpack scale for this packet.
pub const DOME_UV_UNIT: f32 = 2048.0;
/// The dome drawn from inside it too, so a player can see where it stands
/// (the maintainer's playtest call, 2026-11-30), at the same strength as
/// from outside. OURS: the original has no inside test on this shape as
/// read; the UV unit ([`DOME_UV_UNIT`]) and the VU program's back-face
/// culling, which decide its inside look, are unread.
pub const DOME_DRAW_INSIDE: bool = true;

// The look (all OURS, openbf's own energy shell, not the original's
// additive sheet; picked from in-game captures on bf1_nab1 2026-11-30:
// outside at 110 m, inside, a metre off the wall at a grazing angle, and
// toward the sun through the shell). replace: a playtest retune.

/// The sheet's mean colour when the sheet is missing: `fambaa_shield2`'s
/// top rows, (105, 44, 221).
pub const DOME_SHEET_FALLBACK: [u8; 3] = [105, 44, 221];
/// The body tint: the record's colour times the sheet's mean, lifted toward
/// white by this share (lavender rather than deep violet) and scaled so its
/// brightest channel is [`DOME_BODY_LEVEL`] (display units).
pub const DOME_BODY_PASTEL: f32 = 0.3;
pub const DOME_BODY_LEVEL: f32 = 0.85;
/// The rim's cyan lean: `SpecularColor` mixed toward [`DOME_CYAN`] by this
/// share, its brightest channel at [`DOME_RIM_LEVEL`] (display units).
pub const DOME_CYAN: [f32; 3] = [0.45, 0.88, 1.0];
pub const DOME_RIM_CYAN: f32 = 0.55;
pub const DOME_RIM_LEVEL: f32 = 0.9;
/// Opacity face on, the rim's addition at a grazing angle, the cap one wall
/// reaches, and the Fresnel power (higher: a thinner rim).
pub const DOME_BASE_ALPHA: f32 = 0.04;
pub const DOME_RIM_ALPHA: f32 = 0.32;
pub const DOME_MAX_ALPHA: f32 = 0.42;
pub const DOME_FRESNEL_POWER: f32 = 3.0;
/// The far wall's weight seen through the near one from outside.
pub const DOME_BACK_WEIGHT: f32 = 0.5;
/// Metres over which the shell fades in from the ground or an object.
pub const DOME_SOFT_DEPTH: f32 = 2.5;
/// The emissive term (added, in the rim colour) and its cap.
pub const DOME_EMISSIVE: f32 = 0.08;
pub const DOME_EMISSIVE_MAX: f32 = 0.05;
/// The hexagon tiling: the spacing of neighbouring cell centres on the
/// pattern's chart (metres at the crown; see [`chart_radius`]), and its
/// lines' and its shimmering cells' opacity.
pub const DOME_CELL: f32 = 3.0;
/// How the chart trades a cell's shape for its size (see [`chart_radius`]):
/// 0 keeps distances from the crown exactly (cells at the ground ring 21 %
/// wider than tall), 1 keeps shapes exactly (cells at the ground ring 28 %
/// bigger). At 0.35, over the 60 x 30 m dome from the crown to the ground
/// ring, cells stay within 15 % of one size and of one shape.
pub const DOME_CHART_SHAPE: f32 = 0.35;
pub const DOME_LINE_ALPHA: f32 = 0.12;
pub const DOME_SHIMMER_ALPHA: f32 = 0.08;
/// The lines' slow pulse: cycles a second and depth.
pub const DOME_PULSE_RATE: f32 = 0.12;
pub const DOME_PULSE_DEPTH: f32 = 0.5;
/// Opacity added looking toward the sun through the shell (a tint).
pub const DOME_SUN_SCATTER: f32 = 0.2;
/// The grow front's glow and its width in V.
pub const DOME_FRONT_GLOW: f32 = 0.35;
pub const DOME_FRONT_WIDTH: f32 = 0.04;

/// The fixed wobble round the turn at `a` radians (`FUN_003879a8`): four
/// cosines, weights 0.4, 0.3, 0.2, 0.1.
pub fn wobble(a: f32) -> f32 {
    0.4 * (a + 1.319_468_9).cos()
        + 0.3 * (2.0 * a + 4.586_725_7).cos()
        + 0.2 * (3.0 * a + 3.581_415_7).cos()
        + 0.1 * (5.0 * a + 0.439_822_97).cos()
}

/// One vertex of the dome in the shield fambaa's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DomeVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
}

/// The dome's mesh for `radius` and `height`, row by row
/// ([`DOME_ROWS`] x ([`DOME_SEGMENTS`] + 1)).
pub fn dome_grid(radius: f32, height: f32) -> Vec<DomeVertex> {
    let step = std::f32::consts::TAU / DOME_SEGMENTS as f32;
    let mut out = Vec::with_capacity(DOME_ROWS * (DOME_SEGMENTS + 1));
    for row in 0..DOME_ROWS {
        let e = (row as f32 - 1.0) * step;
        let (se, ce) = e.sin_cos();
        let n = 1.0 / (height * height * ce * ce + radius * radius * se * se).sqrt();
        let edge = if row + 1 < DOME_ROWS { DOME_EDGE } else { 0.0 };
        for col in 0..=DOME_SEGMENTS {
            let a = col as f32 * step;
            let (sa, ca) = a.sin_cos();
            let u = col as f32 * 256.0 / DOME_UV_UNIT;
            let v = (wobble(a) * edge + 1.0) - row as f32 / (DOME_ROWS - 1) as f32;
            out.push(DomeVertex {
                pos: Vec3::new(radius * ce * ca, height * se, radius * ce * sa),
                normal: Vec3::new(height * ce * ca * n, radius * se * n, height * ce * sa * n),
                uv: [u, v],
            });
        }
    }
    out
}

/// A [`dome_grid`] row by row as triangles: six indices a quad.
pub fn dome_indices() -> impl Iterator<Item = usize> {
    let row = DOME_SEGMENTS + 1;
    (0..DOME_ROWS - 1).flat_map(move |r| {
        (0..DOME_SEGMENTS).flat_map(move |c| {
            let (a, b) = (r * row + c, r * row + c + 1);
            let (d, e) = (a + row, b + row);
            [a, d, b, b, d, e]
        })
    })
}

/// The grow `t` seconds after the dome turned on (`on`) or off, for the
/// record's `TurnOnTime` and `TurnOffTime` (`FUN_0037c390`); `None` once a
/// dome turned off has shrunk away.
pub fn dome_grow(on: bool, t: f32, on_time: f32, off_time: f32) -> Option<f32> {
    if on {
        Some(if t < on_time { t / on_time } else { 1.0 })
    } else if t < off_time {
        Some(1.0 - t / off_time)
    } else {
        None
    }
}

/// The record's look: its colours, its scroll and the sheet's mean colour.
#[derive(Clone, Copy, Debug)]
pub struct DomeLook {
    pub color: [u8; 4],
    pub specular_color: [u8; 4],
    pub scroll_rate: f32,
    /// The sheet's mean colour ([`DOME_SHEET_FALLBACK`] without one).
    pub sheet_tint: [u8; 3],
    /// Drawn from inside too ([`DOME_DRAW_INSIDE`] in the game).
    pub inside: bool,
}

/// Display bytes as 0..1.
fn unit(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

/// `c` (display units) scaled so its brightest channel is `level`, then
/// decoded to linear.
fn levelled(c: [f32; 3], level: f32) -> [f32; 3] {
    let top = c[0].fmax(c[1]).fmax(c[2]).fmax(1e-4);
    c.map(|v| render::srgb_decode((v / top * level).clamp(0.0, 1.0)))
}

/// The body and rim tints (linear) for the record's look.
pub fn dome_tints(look: &DomeLook) -> ([f32; 3], [f32; 3]) {
    let [cr, cg, cb, _] = look.color;
    let base = unit([cr, cg, cb]);
    let sheet = unit(look.sheet_tint);
    let body = [0, 1, 2].map(|i| {
        let v = base[i] * sheet[i];
        v + (1.0 - v) * DOME_BODY_PASTEL
    });
    let [sr, sg, sb, _] = look.specular_color;
    let spec = unit([sr, sg, sb]);
    let rim = [0, 1, 2].map(|i| spec[i] + (DOME_CYAN[i] - spec[i]) * DOME_RIM_CYAN);
    (
        levelled(body, DOME_BODY_LEVEL),
        levelled(rim, DOME_RIM_LEVEL),
    )
}

/// The energy shell's look for the record's.
pub fn shell_look(look: &DomeLook) -> EnergyDomeLook {
    let (body, rim) = dome_tints(look);
    EnergyDomeLook {
        body,
        rim,
        base_alpha: DOME_BASE_ALPHA,
        rim_alpha: DOME_RIM_ALPHA,
        max_alpha: DOME_MAX_ALPHA,
        fresnel_power: DOME_FRESNEL_POWER,
        back_weight: DOME_BACK_WEIGHT,
        soft_depth: DOME_SOFT_DEPTH,
        emissive: DOME_EMISSIVE,
        emissive_max: DOME_EMISSIVE_MAX,
        cell_size: DOME_CELL,
        line_alpha: DOME_LINE_ALPHA,
        shimmer_alpha: DOME_SHIMMER_ALPHA,
        pulse_rate: DOME_PULSE_RATE,
        pulse_depth: DOME_PULSE_DEPTH,
        sun_scatter: DOME_SUN_SCATTER,
        front_glow: DOME_FRONT_GLOW,
        front_width: DOME_FRONT_WIDTH,
    }
}

/// The pattern's chart: one plane for the whole shell, polar about the
/// crown, each point at its azimuth and at the distance from the crown this
/// returns for the point `t` radians below the crown (parametric: `(R sin
/// t, H cos t)` in a meridian). Along a meridian the chart grows by
/// `(rho / r) ^ DOME_CHART_SHAPE` per metre of shell, where `rho / r` is how
/// much the chart's circle through the point is longer than the shell's
/// parallel there: no growth beyond a metre a metre keeps lengths from the
/// crown (cells grow wide near the ground ring, where the shell's parallels
/// stop growing), growing as much as the parallels are stretched keeps
/// shapes (cells grow big); [`DOME_CHART_SHAPE`] sits between.
pub fn chart_radius(radius: f32, height: f32, t: f32) -> f32 {
    const STEPS: usize = 256;
    let dt = t / STEPS as f32;
    let mut rho = 0.0f32;
    for i in 0..STEPS {
        let tau = (i as f32 + 0.5) * dt;
        let (s, c) = tau.sin_cos();
        let ds = (radius * radius * c * c + height * height * s * s).sqrt() * dt;
        let parallel = radius * s;
        let stretch = if i == 0 || parallel <= 1e-6 {
            1.0
        } else {
            rho / parallel
        };
        rho += stretch.powf(DOME_CHART_SHAPE) * ds;
    }
    rho
}

/// A [`dome_grid`] point's place on the pattern's chart ([`chart_radius`]),
/// metres, the crown at the origin.
pub fn chart_point(pos: Vec3, radius: f32, height: f32) -> [f32; 2] {
    let flat = (pos.x * pos.x + pos.z * pos.z).sqrt();
    if flat <= 1e-6 {
        return [0.0, 0.0];
    }
    // The parametric polar angle: x = R sin t, y = H cos t.
    let t = (flat / radius).atan2(pos.y / height);
    let rho = chart_radius(radius, height, t);
    [rho * pos.x / flat, rho * pos.z / flat]
}

/// The renderer's copy of a [`dome_grid`] for `radius` and `height`:
/// positions, V (the grow coordinate) and each point's place on the
/// pattern's chart ([`chart_point`]), [`dome_indices`] as 16-bit indices.
pub fn shell_mesh(grid: &[DomeVertex], radius: f32, height: f32) -> EnergyDomeMesh {
    EnergyDomeMesh {
        vertices: grid
            .iter()
            .map(|v| EnergyDomeVertex {
                pos: v.pos.to_array(),
                grow_v: v.uv[1],
                pattern: chart_point(v.pos, radius, height),
            })
            .collect(),
        indices: dome_indices().map(|i| i as u16).collect(),
    }
}

/// Where the dome stands this frame and how far it is grown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DomePose {
    pub centre: Vec3,
    pub rot: Quat,
    pub half: Vec3,
    pub grow: f32,
    /// Seconds into the round: the scroll clock.
    pub age: f32,
}

/// How far the sheet would be moved (`FUN_00388ee8`): U by the fraction of
/// the round's age x `ScrollRate`, V by `1 - grow`.
pub fn sheet_shift(pose: &DomePose, scroll_rate: f32) -> [f32; 2] {
    let s = pose.age * scroll_rate;
    [s - s.floor(), 1.0 - pose.grow]
}

/// The lattice's drift round the vertical, radians: the original's U
/// scroll, a U unit being a quarter turn (four wraps round the mesh).
pub fn lattice_drift(pose: &DomePose, scroll_rate: f32) -> f32 {
    let turns = (pose.age * scroll_rate * 0.25).fract();
    turns * std::f32::consts::TAU
}

/// Is the dome drawn for an eye at `eye`: grown at all, and outside it
/// unless `inside` is on?
pub fn dome_drawn_from(pose: &DomePose, eye: Vec3, inside: bool) -> bool {
    pose.grow > 0.0 && (inside || ((eye - pose.centre) / pose.half).length_squared() >= 1.0)
}

/// The dome's shell for the view `cam` (`to_sun` toward the sun), or `None`
/// when it is not drawn from there.
pub fn dome_draw(
    mesh: &Arc<EnergyDomeMesh>,
    pose: &DomePose,
    look: &DomeLook,
    cam: &Camera,
    to_sun: Vec3,
) -> Option<EnergyDome> {
    dome_drawn_from(pose, cam.position, look.inside).then(|| EnergyDome {
        mesh: mesh.clone(),
        centre: pose.centre,
        rot: pose.rot,
        half: pose.half,
        grow: pose.grow.clamp(0.0, 1.0),
        time: pose.age,
        drift: lattice_drift(pose, look.scroll_rate),
        to_sun: to_sun.normalize_or_zero(),
        look: shell_look(look),
    })
}

/// The dome's presentation state: when it last turned on or off, as the
/// viewer saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    on: bool,
    since: f32,
    centre: Vec3,
    rot: Quat,
}

/// The dome's sheets and its on / off clock, one per [`crate::fx::Fx`].
#[derive(Default)]
pub struct DomeVisual {
    /// The sheet's mean colour, read once.
    sheet_tint: Option<[u8; 3]>,
    mesh: Option<((f32, f32), Arc<EnergyDomeMesh>)>,
    seen: Option<Seen>,
}

impl DomeVisual {
    /// Follow the sim's dome to this tick: where it stands and how far it
    /// is grown, or `None` when nothing is drawn.
    ///
    /// The sim's dome is up from tick 1, so a dome first seen up turned on
    /// at tick 1, and the original's match-start grow plays from there.
    /// Turned off with the shield fambaa standing (the generator's feed lost,
    /// or its points shot away), it shrinks over `TurnOffTime`; with the
    /// shield fambaa dead it goes at once, as the sim's dome does (OURS).
    /// A lost feed can come back: once the pulse reaches the shield fambaa
    /// again, the next shot turns the sim's dome on at full strength, and the
    /// grow restarts from 0 over `TurnOnTime`. So for those 10 s the sim's
    /// dome blocks bolts while only its crown shows. PROVISIONAL: as read,
    /// `FUN_0037c390` restarts its clock when the effect turns on, but the
    /// path that turns an off dome back on is not traced. trace: the shield
    /// weapon's shot into the effect's turn-on in the original.
    pub fn follow(
        &mut self,
        sim: &core::sim::Sim,
        on_time: f32,
        off_time: f32,
    ) -> Option<DomePose> {
        let now = sim.tick as f32 * core::TICK_DT;
        if self.seen.is_some_and(|s| s.since > now) {
            // A new round on the same map.
            self.seen = None;
        }
        let shield = sim
            .fambaas
            .iter()
            .find(|f| f.role == core::sim::FambaaRole::Shield);
        match (sim.dome(), self.seen.as_mut()) {
            (Some(d), None) => {
                let yaw = shield.map_or(0.0, |f| f.spec.yaw);
                self.seen = Some(Seen {
                    on: true,
                    since: core::TICK_DT.fmin(now),
                    centre: d.centre,
                    rot: core::vehicle::hover::quat_y(-yaw),
                });
            }
            (Some(d), Some(s)) => {
                if !s.on {
                    s.on = true;
                    s.since = now;
                }
                s.centre = d.centre;
            }
            (None, Some(s)) => {
                if shield.is_none_or(|f| f.died.is_some()) {
                    self.seen = None;
                } else if s.on {
                    s.on = false;
                    s.since = now;
                }
            }
            (None, None) => {}
        }
        let s = self.seen?;
        let grow = dome_grow(s.on, now - s.since, on_time, off_time)?;
        Some(DomePose {
            centre: s.centre,
            rot: s.rot,
            half: core::sim::DOME_HALF,
            grow,
            age: now,
        })
    }

    /// The dome's shell for the view `cam`, or `None`: `record` is the
    /// map's `fambaa_shield`, its sheet (read once for its mean colour)
    /// found in `dirs`.
    pub fn draw(
        &mut self,
        r: &Renderer,
        cam: &Camera,
        sim: &core::sim::Sim,
        record: &manifest::FxShield,
        dirs: &[PathBuf],
    ) -> Option<EnergyDome> {
        let pose = self.follow(sim, record.turn_on_time, record.turn_off_time)?;
        let sheet_tint = *self.sheet_tint.get_or_insert_with(|| {
            record
                .texture
                .as_deref()
                .and_then(|name| sheet_mean(dirs, &name.to_ascii_lowercase()))
                .unwrap_or(DOME_SHEET_FALLBACK)
        });
        let size = (record.radius, record.height);
        if self.mesh.as_ref().is_none_or(|(k, _)| *k != size) {
            self.mesh = Some((
                size,
                Arc::new(shell_mesh(&dome_grid(size.0, size.1), size.0, size.1)),
            ));
        }
        let (_, mesh) = self.mesh.as_ref()?;
        let look = DomeLook {
            color: record.color,
            specular_color: record.specular_color,
            scroll_rate: record.scroll_rate,
            sheet_tint,
            inside: DOME_DRAW_INSIDE,
        };
        dome_draw(mesh, &pose, &look, cam, -r.lighting.sun_dir)
    }
}

/// The alpha-weighted mean colour of `rgba` (display bytes), or `None` when
/// it is all clear.
pub fn mean_colour(rgba: &[u8]) -> Option<[u8; 3]> {
    let mut sum = [0.0f64; 3];
    let mut weight = 0.0f64;
    for px in rgba.as_chunks::<4>().0 {
        let a = f64::from(px[3]);
        for c in 0..3 {
            sum[c] += f64::from(px[c]) * a;
        }
        weight += a;
    }
    (weight > 0.0).then(|| sum.map(|s| (s / weight).round().clamp(0.0, 255.0) as u8))
}

/// The dome's sheet's mean colour, from the first of `dirs` that holds it.
fn sheet_mean(dirs: &[PathBuf], name: &str) -> Option<[u8; 3]> {
    let found = dirs
        .iter()
        .find(|d| pak::exists(d.join(format!("{name}.ktx2"))));
    let Some(dir) = found else {
        eprintln!("fambaa dome sheet {name}: in no layer (its fallback tint)");
        return None;
    };
    crate::assets::load_texture(dir, name)
        .map(|t| mean_colour(&t.level0_rgba8()))
        .map_err(|e| eprintln!("fambaa dome sheet {name}: {e:#}"))
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests;
