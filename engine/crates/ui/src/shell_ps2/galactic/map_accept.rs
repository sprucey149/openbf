//! The Move screen's Accept and Back on the galaxy map (`ifs_freeform_fleet`
//! main.f8 pc 6-372 for the prompts, f13 for Accept, f14 for Back): pick up
//! the own fleet at the selected planet, build one on an own planet with
//! none, or move the picked fleet there; Back drops a picked fleet.
//!
//! `[ours]` Where the original's Accept does nothing (or moves onto a planet),
//! Accept opens the planet screen: a planet can hold several maps, and its
//! site list picks the one to land on. trace: the PS2's one-map planets.

use super::{GcScreen, GcUiCommand, GcUiState};
use crate::shell_feel::MenuSound;

/// What Accept does on the galaxy map's selected body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapAccept {
    /// Pick up the own fleet here ("Select").
    Pick,
    /// Build a fleet on this own planet ("Build"); short of credits the
    /// prompt dims and the build is refused (the advisor says why).
    Build { affordable: bool },
    /// Move the picked fleet here ("Move"), where it can go: a star at
    /// once, a planet through its site list.
    Move,
    /// Open the planet screen; `select` shows "Select" (the picked fleet's
    /// own planet), else the prompt is hidden.
    Open { select: bool },
    /// Nothing (a star with nothing to do, or no body).
    Nothing,
}

impl MapAccept {
    /// The accept prompt's label (`None`: hidden).
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Pick | Self::Open { select: true } => Some("Select"),
            Self::Build { .. } => Some("Build"),
            Self::Move => Some("Move"),
            Self::Open { select: false } | Self::Nothing => None,
        }
    }

    /// The accept prompt's alpha: half when a build cannot be paid for
    /// (main.f8 pc 166-305).
    pub fn alpha(self) -> f32 {
        match self {
            Self::Build { affordable: false } => 0.5,
            _ => 1.0,
        }
    }
}

impl GcUiState {
    /// The fleet this machine has picked up and may move (`None` while it
    /// cannot act, or during the AI's turn, which shows the AI's own).
    pub fn picked_fleet(&self) -> Option<&str> {
        let acting = self.can_act && !self.replaying;
        self.selected_fleet_body.as_deref().filter(|_| acting)
    }

    /// Whether Build is offered at `body` (an own planet with no fleet
    /// where the rules allow one; credits aside).
    fn offers_build(&self, i: usize) -> bool {
        self.bodies
            .get(i)
            .is_some_and(|b| b.kind != "Star" && b.can_build_fleet && !b.has_own_fleet)
    }

    /// What Accept does on the selected body (module header).
    pub fn map_accept(&self) -> MapAccept {
        let Some(body) = self.current_body() else {
            return MapAccept::Nothing;
        };
        let star = body.kind == "Star";
        let open = |select| {
            if star {
                MapAccept::Nothing
            } else {
                MapAccept::Open { select }
            }
        };
        if !self.can_act || self.replaying {
            // A watcher browses the planets.
            return open(false);
        }
        match self.picked_fleet() {
            Some(p) if p == body.id => open(true),
            Some(_) if body.can_move_here => MapAccept::Move,
            Some(_) => open(false),
            None if body.has_own_fleet => MapAccept::Pick,
            None if self.offers_build(self.selected_body) => MapAccept::Build {
                affordable: self.credits >= self.fleet_cost,
            },
            None => open(false),
        }
    }

    /// The body the pulsing ghost stroke marks (main.f21 pc 78-106): where
    /// the picked fleet would go, or where Build is offered. The AI's turn
    /// shows its own move's target.
    pub fn ghost_body(&self) -> Option<&str> {
        let body = self.current_body()?;
        match self.selected_fleet_body.as_deref() {
            Some(p) => (p != body.id && body.can_move_here).then_some(body.id.as_str()),
            None => {
                matches!(self.map_accept(), MapAccept::Build { .. }).then_some(body.id.as_str())
            }
        }
    }
}

/// Back on the map while a fleet is picked: drop it ("Deselect"). `None`:
/// Back opens the menu as before.
pub(super) fn map_back(
    gc: &mut GcUiState,
) -> Option<(Option<GcUiCommand>, bool, Option<MenuSound>)> {
    gc.picked_fleet()?;
    gc.selected_fleet_body = None;
    Some((
        Some(GcUiCommand::PickFleet { body_id: None }),
        false,
        Some(MenuSound::Exit),
    ))
}

/// Accept on the map (module header).
pub(super) fn map_confirm(gc: &mut GcUiState) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    let Some(body) = gc.current_body() else {
        return (None, false, None);
    };
    let id = body.id.clone();
    let star = body.kind == "Star";
    let accept = Some(MenuSound::Accept);
    match gc.map_accept() {
        MapAccept::Nothing => (None, false, None),
        MapAccept::Pick => {
            gc.selected_fleet_body = Some(id.clone());
            (
                Some(GcUiCommand::PickFleet { body_id: Some(id) }),
                false,
                accept,
            )
        }
        MapAccept::Build { .. } => (Some(GcUiCommand::BuildFleet { body_id: id }), false, accept),
        // A star has no sites: the move goes at once.
        MapAccept::Move if star => {
            let cmd = GcUiCommand::MoveFleet {
                to_body: id,
                land_site: None,
            };
            (Some(cmd), false, accept)
        }
        MapAccept::Move | MapAccept::Open { .. } => {
            gc.selected_site = 0;
            gc.secondary_cursor = 0;
            gc.screen = GcScreen::BodyView;
            (Some(GcUiCommand::OpenBody(id)), false, accept)
        }
    }
}
