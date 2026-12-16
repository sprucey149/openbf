//! The galaxy's hyperspace lanes: textured beams in the 3D pass, and their
//! projected segments for the HUD fallback (a bake without the lane sheet).
//!
//! Checked against the original game. `ifs_freeform_main` DrawLanes (main.f23)
//! calls DrawBeamBetween once per lane: sheet `lane_selected`, width 1, white,
//! an alpha, a U shift and a U repeat (PS2 0x0017fad0, PC 0x00580020). The
//! call only queues the two matrices' positions (64 at most); the queue's
//! renderer (PS2 0x00180360, PC 0x0057fbb0) submits each as one STREAK
//! particle, blend NORMAL, after the opaque world:
//! - repeat above 1: points at A, the middle and B, U = shift,
//!   shift + repeat / 2 and shift + repeat;
//! - else: four points, A and B each pushed out by the width along the lane,
//!   U = 0, 0.25 (at A), 0.75 (at B) and 1; the shift is not read.
//!
//! A STREAK is the camera-facing ribbon of `render::ParticleShape::Ribbon`,
//! its size the half-width (as the effect STREAKs), depth tested and never
//! written, so a globe in front hides the beam.
//!
//! The script's lane look: alpha 32; 200 for a lane touching planetSelected
//! (the picked fleet's planet, else the cursor's); 255, repeat 8 and shift
//! frac(+-2 t) (scrolling toward the target) for the lane from
//! planetSelected to planetNext (the cursor) when they differ. Every alpha
//! is times renderAlpha, the zoom fade (main.f19): 1 up to Zoom 1,
//! 0.5 + 0.5 cos(pi (z - 1)) between Zoom 1 and Zoom 2, 0 at Zoom 2.

use std::collections::BTreeMap;
use std::f32::consts::PI;
use std::path::Path;

use core::fmath::FloatExt;
use galactic::GcState;
use glam::Vec3;
use render::{Camera, ParticleDraw, ParticleShape, Renderer, TextureHandle};
use ui::shell_ps2::galactic::{GcScreen, GcUiState};

use super::{
    project_world_to_screen, GalaxyCameraMode, GalaxyFrame, GalaxyView, CAMERA_LERP_SPEED,
};

/// The beam's sheet (DrawLanes main.f23).
pub(super) const LANE_SHEET: &str = "lane_selected";
/// DrawBeamBetween's width argument (DrawLanes main.f23).
pub(super) const LANE_WIDTH: f32 = 1.0;
/// The target lane's U repeat (DrawLanes main.f23).
const TARGET_REPEAT: f32 = 8.0;
/// The target lane's scroll, U per second (DrawLanes main.f23).
const TARGET_SCROLL: f32 = 2.0;

/// Projected 2D endpoints of an era-filtered hyperspace lane.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct ProjectedLane {
    pub(in super::super) a: String,
    pub(in super::super) b: String,
    pub(in super::super) start: [f32; 2],
    pub(in super::super) end: [f32; 2],
}

/// Pure projection of era-filtered hyperspace lanes.
pub(in super::super) fn project_lanes_with_positions(
    camera: &Camera,
    state: &GcState,
    positions: &BTreeMap<String, Vec3>,
    viewport: [f32; 2],
) -> Vec<ProjectedLane> {
    let mut out = Vec::with_capacity(state.galaxy.lanes.len());
    for (a, b) in &state.galaxy.lanes {
        let (Some(&wa), Some(&wb)) = (positions.get(a), positions.get(b)) else {
            continue;
        };
        let (Some(start), Some(end)) = (
            project_world_to_screen(camera, wa, viewport),
            project_world_to_screen(camera, wb, viewport),
        ) else {
            continue;
        };
        out.push(ProjectedLane {
            a: a.clone(),
            b: b.clone(),
            start,
            end,
        });
    }
    out
}

/// What a lane shows, from the selection (DrawLanes main.f23).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LaneState {
    Idle,
    /// It touches planetSelected: the picked fleet's planet, else the
    /// cursor planet.
    Touching,
    /// From the picked fleet to the cursor planet; `toward_b` when the
    /// cursor is the lane's B end.
    Target {
        toward_b: bool,
    },
}

/// A lane's state on the galaxy map. The summary selects nothing
/// (`ifs_freeform_summary`). With a fleet picked, the Move screen keeps
/// planetSelected on the fleet and the cursor is planetNext
/// (`ifs_freeform_fleet` main.f21), so the cursor's other lanes stay Idle.
/// DrawLanes gives the target lane without checking the move is legal.
pub(super) fn lane_state(gc: &GcUiState, a: &str, b: &str) -> LaneState {
    if gc.screen == GcScreen::TurnSummary {
        return LaneState::Idle;
    }
    let cursor = gc.current_body().map(|s| s.id.as_str());
    let fleet = gc.selected_fleet_body.as_deref();
    if let (Some(f), Some(t)) = (fleet, cursor) {
        if f != t && ((a == f && b == t) || (a == t && b == f)) {
            return LaneState::Target { toward_b: b == t };
        }
    }
    let touches = |id: &str| id == a || id == b;
    if fleet.or(cursor).is_some_and(touches) {
        LaneState::Touching
    } else {
        LaneState::Idle
    }
}

/// DrawBeamBetween's alpha (0..255), U shift and U repeat for a lane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LaneLook {
    pub(super) alpha: f32,
    pub(super) shift: f32,
    pub(super) repeat: f32,
}

/// The script's look for `state` at `clock` seconds, times `render_alpha`.
pub(super) fn lane_look(state: LaneState, clock: f32, render_alpha: f32) -> LaneLook {
    let (alpha, shift, repeat) = match state {
        LaneState::Idle => (32.0, 0.0, 1.0),
        LaneState::Touching => (200.0, 0.0, 1.0),
        LaneState::Target { toward_b } => {
            // A texel at U sits at (U - shift) / repeat along A->B: a shift
            // that falls moves the pattern toward B.
            let s = TARGET_SCROLL * clock;
            let shift = if toward_b { -s } else { s };
            (255.0, shift - shift.floor(), TARGET_REPEAT)
        }
    };
    LaneLook {
        alpha: alpha * render_alpha,
        shift,
        repeat,
    }
}

/// The STREAK points (position, half-width, U) DrawBeamBetween's renderer
/// submits for a beam from `a` to `b` (module doc).
pub(super) fn beam_points(a: Vec3, b: Vec3, width: f32, look: &LaneLook) -> Vec<(Vec3, f32, f32)> {
    if look.repeat > 1.0 {
        let s = look.shift;
        vec![
            (a, width, s),
            ((a + b) * 0.5, width, s + look.repeat * 0.5),
            (b, width, s + look.repeat),
        ]
    } else {
        let out = (b - a).normalize_or_zero() * width;
        vec![
            (a - out, width, 0.0),
            (a, width, 0.25),
            (b, width, 0.75),
            (b + out, width, 1.0),
        ]
    }
}

/// renderAlpha for the map camera's zoom `z` (0, 1 or 2, fractional while it
/// moves; main.f19).
pub(super) fn render_alpha(z: f32) -> f32 {
    if z <= 1.0 {
        1.0
    } else if z >= 2.0 {
        0.0
    } else {
        0.5 + 0.5 * (PI * (z - 1.0)).cos()
    }
}

/// The fade's zoom this frame: `prev` eased toward `target`, or snapped
/// when there is no previous frame or `dt` is 0.
pub(super) fn ease_zoom(prev: Option<f32>, target: f32, dt: f32) -> f32 {
    match prev {
        Some(z) if dt > 0.0 => z + (target - z) * (1.0 - (-dt * CAMERA_LERP_SPEED).exp()),
        _ => target,
    }
}

/// The zoom a camera mode settles at.
fn mode_zoom(mode: &GalaxyCameraMode) -> f32 {
    match mode {
        GalaxyCameraMode::Overview => 0.0,
        GalaxyCameraMode::Zoom1(_) => 1.0,
        GalaxyCameraMode::Body(_) => 2.0,
    }
}

/// The lane sheet on the GPU and the zoom the fade follows.
#[derive(Default)]
pub(super) struct LaneBeams {
    texture: Option<TextureHandle>,
    /// None until the first frame, which snaps it.
    zoom: Option<f32>,
}

impl LaneBeams {
    /// The lane sheet from an active mod's icon folder or the shell's own
    /// textures (as `shell_movie::shell_sheet_exists` looks); none in a bake
    /// without it, which keeps the HUD lines. `[ours]` Level 0 only: the
    /// beam is about 2 px across at Zoom 0 and its mips average the thin
    /// core away, while the PS2 frame 04 shows crisp lanes there.
    /// measure: the PS2 particle path's TEX1 mip state.
    pub(super) fn load(assets_dir: &Path, r: &mut Renderer) -> Self {
        let dirs = game::mods_runtime::active_shell_icon_dirs()
            .into_iter()
            .chain([game::shell_movie::shell_dir(assets_dir).join("textures")]);
        let file = format!("{LANE_SHEET}.ktx2");
        let texture = dirs
            .into_iter()
            .find(|d| pak::is_file(d.join(&file)))
            .and_then(|dir| {
                let mut t = game::assets::load_texture(&dir, LANE_SHEET).ok()?;
                t.extra_mips.clear();
                game::viewer::upload_cpu_texture(r, &t, LANE_SHEET).ok()
            });
        if texture.is_none() {
            eprintln!("galaxy lanes: no {file}; HUD lines instead");
        }
        Self {
            texture,
            zoom: None,
        }
    }
}

impl GalaxyView {
    /// `advance_and_build` with the lanes' beams added to its particles.
    pub(in super::super) fn advance_with_lanes(
        &mut self,
        state: &GcState,
        gc: &GcUiState,
        dt: f32,
    ) -> GalaxyFrame {
        let mut frame = self.advance_and_build(state, dt);
        frame.particles.extend(self.lane_beams(state, gc, dt));
        frame
    }

    /// Swap the lane sheet (the shots' fallback frame: none = HUD lines).
    #[cfg(test)]
    pub(in super::super) fn swap_lane_sheet(
        &mut self,
        sheet: Option<TextureHandle>,
    ) -> Option<TextureHandle> {
        std::mem::replace(&mut self.lane_beams.texture, sheet)
    }

    /// Whether the lanes draw as beams (the bake has the lane sheet).
    pub(super) fn has_lane_beams(&self) -> bool {
        self.lane_beams.texture.is_some()
    }

    /// The lanes as beams for this frame, after `advance_and_build` (its
    /// clock and camera mode). `dt` eases the zoom fade with the camera;
    /// 0 snaps it. The map (Zoom 0 and 1) and the planet screen (Zoom 2,
    /// faded out) draw them (`ifs_freeform_focus` main.f2).
    pub(in super::super) fn lane_beams(
        &mut self,
        state: &GcState,
        gc: &GcUiState,
        dt: f32,
    ) -> Vec<ParticleDraw> {
        let target = mode_zoom(&self.camera_mode);
        let lb = &mut self.lane_beams;
        let zoom = ease_zoom(lb.zoom, target, dt);
        lb.zoom = Some(zoom);
        let Some(texture) = lb.texture else {
            return Vec::new();
        };
        let on_screen = matches!(gc.screen, GcScreen::GalaxyOverview | GcScreen::BodyView);
        let fade = render_alpha(zoom);
        if !on_screen || fade <= 0.0 {
            return Vec::new();
        }
        let positions = self.body_positions_map(state);
        let mut out = Vec::with_capacity(state.galaxy.lanes.len());
        for (a, b) in &state.galaxy.lanes {
            let (Some(&pa), Some(&pb)) = (positions.get(a), positions.get(b)) else {
                continue;
            };
            let look = lane_look(lane_state(gc, a, b), self.clock, fade);
            // DrawBeamBetween casts the alpha to a byte.
            let alpha = look.alpha.fmax(0.0).fmin(255.0) as u8;
            if alpha == 0 {
                continue;
            }
            out.push(ParticleDraw {
                shape: ParticleShape::Ribbon {
                    points: beam_points(pa, pb, LANE_WIDTH, &look),
                },
                key: (pa + pb) * 0.5,
                color: [255, 255, 255, alpha],
                texture: Some(texture),
                additive: false,
            });
        }
        out
    }
}

#[cfg(test)]
#[path = "lanes_tests.rs"]
mod tests;
