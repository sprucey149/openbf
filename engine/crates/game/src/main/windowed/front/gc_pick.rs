//! The fleet picked up on the galaxy map (`ifs_freeform_fleet` main.f13 and
//! f14, checked against the original game): Accept on an own fleet picks it,
//! Back drops it, and a new turn starts with none. `selected_fleet_body`
//! stays the fleet the cursor starts on and the one a move prefers; the pick
//! is that fleet held for this turn of this side.

use super::*;

impl GcSession {
    /// The picked fleet's body: picked this turn by the side that moves and
    /// still there.
    pub(super) fn picked_fleet(&self) -> Option<&str> {
        let state = self.state.as_ref()?;
        let body = self.selected_fleet_body.as_deref()?;
        let live = self.fleet_pick == Some((state.turn, state.active_side))
            && state.has_fleet(body, state.active_side);
        live.then_some(body)
    }

    /// Pick up the active side's fleet at `body`, or drop the pick (`None`).
    pub(super) fn pick_fleet(
        &mut self,
        body: Option<String>,
        ui: &mut GcUiState,
    ) -> GcCommandResult {
        self.fleet_pick = None;
        if let (Some(state), Some(body)) = (&self.state, body) {
            if state.has_fleet(&body, state.active_side) {
                self.fleet_pick = Some((state.turn, state.active_side));
                self.selected_fleet_body = Some(body);
            }
        }
        self.sync_ui(ui);
        GcCommandResult::Stay
    }

    /// While the AI's turn is shown: its moving fleet shows picked.
    pub(super) fn pick_shown(&mut self, fleet: bool) -> Option<(u32, u8)> {
        let shown = self
            .state
            .as_ref()
            .filter(|_| fleet)
            .map(|s| (s.turn, s.active_side));
        std::mem::replace(&mut self.fleet_pick, shown)
    }
}
