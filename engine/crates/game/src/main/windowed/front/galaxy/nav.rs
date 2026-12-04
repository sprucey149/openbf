//! Stick-direction lane navigation and pad/keyboard galaxy cursor controller (§4.13).

use galactic::GcState;
use glam::Vec2;

use super::{GalaxyCameraMode, ProjectedBody};

/// Stick-direction lane navigation state machine (§4.13).
///
/// Deflection past [`Self::PRESS_THRESHOLD`] (0.64) fires a single step toward the
/// lane neighbour whose screen direction best matches the stick, then disarms until
/// the stick returns inside [`Self::RELEASE_THRESHOLD`] (0.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct StickNav {
    armed: bool,
}

impl Default for StickNav {
    fn default() -> Self {
        Self::new()
    }
}

impl StickNav {
    pub(in super::super) const PRESS_THRESHOLD: f32 = 0.64;
    pub(in super::super) const RELEASE_THRESHOLD: f32 = 0.10;

    pub(in super::super) const fn new() -> Self {
        Self { armed: true }
    }

    pub(in super::super) const fn is_armed(&self) -> bool {
        self.armed
    }

    pub(in super::super) fn reset(&mut self) {
        self.armed = true;
    }

    /// Steps the hysteresis latch with a 2D stick/d-pad vector (`+x` right, `+y` up).
    pub(in super::super) fn step(
        &mut self,
        stick_xy: [f32; 2],
        current_screen: [f32; 2],
        neighbours: &[(&str, [f32; 2])],
    ) -> Option<String> {
        let mag = stick_xy[0].hypot(stick_xy[1]);
        if !self.armed {
            if mag <= Self::RELEASE_THRESHOLD {
                self.armed = true;
            }
            return None;
        }
        if mag < Self::PRESS_THRESHOLD {
            return None;
        }
        self.armed = false;

        let aim = Vec2::new(stick_xy[0], -stick_xy[1]) / mag;
        let origin = Vec2::from(current_screen);
        neighbours
            .iter()
            .filter_map(|&(id, pos)| {
                let delta = Vec2::from(pos) - origin;
                let len = delta.length();
                if len <= 1e-4 {
                    return None;
                }
                let dot = (delta / len).dot(aim);
                (dot > 0.0).then_some((dot, id))
            })
            .max_by(|(da, ida), (db, idb)| da.total_cmp(db).then_with(|| idb.cmp(ida)))
            .map(|(_, id)| id.to_owned())
    }
}

/// Abstract navigation input shared by pad and keyboard (§4.13).
#[derive(Debug, Clone, Copy, Default)]
pub(in super::super) struct GalaxyNavInput {
    /// Stick or WASD/arrow vector (`+x` right, `+y` up).
    pub(in super::super) stick: [f32; 2],
    /// Pad A / Keyboard Enter or Space.
    pub(in super::super) confirm: bool,
    /// Pad B or L2 / Keyboard Esc or Backspace.
    pub(in super::super) back: bool,
    /// Pad R1 / Keyboard E or Tab.
    pub(in super::super) cycle_fleet_next: bool,
    /// Pad L1 / Keyboard Q.
    pub(in super::super) cycle_fleet_prev: bool,
}

/// High-level navigation event emitted by [`GalaxyNavState::step`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum GalaxyNavEvent {
    CursorMoved(String),
    FleetSelected(String),
    FleetDeselected,
    MoveFleet { from: String, to: String },
    OpenedBody(String),
    ClosedBody,
}

/// Interactive galaxy cursor, fleet selection, and body-view state (§4.13).
#[derive(Debug, Clone)]
pub(in super::super) struct GalaxyNavState {
    pub(in super::super) cursor_body: String,
    pub(in super::super) selected_fleet: Option<String>,
    pub(in super::super) camera_mode: GalaxyCameraMode,
    pub(in super::super) stick: StickNav,
}

impl GalaxyNavState {
    pub(in super::super) fn new(initial_body: impl Into<String>) -> Self {
        Self {
            cursor_body: initial_body.into(),
            selected_fleet: None,
            camera_mode: GalaxyCameraMode::Overview,
            stick: StickNav::new(),
        }
    }

    /// Processes one frame of pad or keyboard input against `state` and projected bodies.
    pub(in super::super) fn step(
        &mut self,
        input: GalaxyNavInput,
        state: &GcState,
        projected: &[ProjectedBody],
    ) -> Option<GalaxyNavEvent> {
        let side = state.active_side;

        if input.back {
            if matches!(self.camera_mode, GalaxyCameraMode::Body(_)) {
                self.camera_mode = GalaxyCameraMode::Overview;
                return Some(GalaxyNavEvent::ClosedBody);
            }
            if self.selected_fleet.take().is_some() {
                return Some(GalaxyNavEvent::FleetDeselected);
            }
            return None;
        }

        if input.cycle_fleet_next || input.cycle_fleet_prev {
            let own_fleets: Vec<&str> = state
                .fleets
                .iter()
                .filter_map(|(id, f)| f.has(side).then_some(id.as_str()))
                .collect();
            if !own_fleets.is_empty() {
                let next_idx = match self
                    .selected_fleet
                    .as_deref()
                    .and_then(|cur| own_fleets.iter().position(|&id| id == cur))
                {
                    Some(i) if input.cycle_fleet_next => (i + 1) % own_fleets.len(),
                    Some(i) => (i + own_fleets.len() - 1) % own_fleets.len(),
                    None => 0,
                };
                let target = own_fleets[next_idx].to_owned();
                self.cursor_body = target.clone();
                self.selected_fleet = Some(target.clone());
                self.camera_mode = GalaxyCameraMode::Overview;
                return Some(GalaxyNavEvent::FleetSelected(target));
            }
        }

        if matches!(self.camera_mode, GalaxyCameraMode::Overview) {
            if let Some(cur_proj) = projected.iter().find(|p| p.body_id == self.cursor_body) {
                let neighbour_ids = state.galaxy.neighbours(&self.cursor_body);
                let neighbours: Vec<(&str, [f32; 2])> = neighbour_ids
                    .iter()
                    .filter_map(|&nid| {
                        projected
                            .iter()
                            .find(|p| p.body_id == nid)
                            .map(|p| (nid, p.screen_pos))
                    })
                    .collect();
                if let Some(next_body) =
                    self.stick.step(input.stick, cur_proj.screen_pos, &neighbours)
                {
                    self.cursor_body = next_body.clone();
                    return Some(GalaxyNavEvent::CursorMoved(next_body));
                }
            }
        }

        if input.confirm {
            if let Some(from) = self.selected_fleet.clone() {
                if from != self.cursor_body
                    && state.galaxy.are_lane_linked(&from, &self.cursor_body)
                    && !state.has_fleet(&self.cursor_body, side)
                {
                    let to = self.cursor_body.clone();
                    self.selected_fleet = None;
                    return Some(GalaxyNavEvent::MoveFleet { from, to });
                }
                self.selected_fleet = None;
                self.camera_mode = GalaxyCameraMode::Body(self.cursor_body.clone());
                return Some(GalaxyNavEvent::OpenedBody(self.cursor_body.clone()));
            }
            if state.has_fleet(&self.cursor_body, side)
                && matches!(self.camera_mode, GalaxyCameraMode::Overview)
            {
                let body = self.cursor_body.clone();
                self.selected_fleet = Some(body.clone());
                return Some(GalaxyNavEvent::FleetSelected(body));
            }
            self.camera_mode = GalaxyCameraMode::Body(self.cursor_body.clone());
            return Some(GalaxyNavEvent::OpenedBody(self.cursor_body.clone()));
        }

        None
    }
}
