//! The AI's turn played out on the galaxy map, as the PS2's `ifs_freeform_ai`
//! screen does: each step holds a moment, so the player sees what the AI
//! bought, where it built and where its fleet went.
//!
//! The turn itself is applied at once by `galactic::ai_turn` (the campaign
//! state is the authority, saved as before). The map then shows `shown`: a
//! copy of the state from before the turn, with the AI's actions applied to
//! it one step at a time. When the last step is shown the copy is dropped and
//! the session carries on (card pick, battle, or the player's turn).
//!
//! PS2 steps (`ifs_freeform_ai` CalculatePurchaseItem, CalculateBuildFleet,
//! UpdateBuildFleet, CalculateMoveFleet, UpdateMoveFleet): a purchase, then a
//! fleet build on the selected planet, then the move: the source planet is
//! selected and the lane to the target pulses (alpha 255, offset 2t, repeat
//! 8: UpdateMoveFleet pc 33-43); after displayTime the fleet moves
//! (MoveFleet, pc 74-79), the target is selected and, after another
//! displayTime, the battle or the turn summary opens (pc 92-108). Each
//! Calculate step sets displayTime 1; Accept sets it to 0 (Input_Accept).

use std::collections::VecDeque;

use galactic::{apply, GcAction, GcState};
use ui::shell_ps2::galactic::{GcScreen, GcUiState};

use super::{GcCommandResult, GcSession};

/// Seconds each step holds (`ifs_freeform_ai` displayTime 1).
pub(super) const STEP_HOLD: f32 = 1.0;

/// One step of the shown turn.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// Select `body` and pick up the fleet at `fleet`: with both lane
    /// neighbours, the lane between them pulses as a move target.
    Look {
        body: Option<String>,
        fleet: Option<String>,
    },
    /// Hold for `STEP_HOLD`.
    Hold,
    /// Apply one of the AI's actions to the shown state.
    Apply(GcAction),
}

/// The AI turns being shown on the map.
pub(super) struct AiReplay {
    /// The campaign as the map shows it.
    pub(super) shown: GcState,
    steps: VecDeque<Step>,
    /// Time left on the current hold (`None`: not holding).
    timer: Option<f32>,
    /// The fleet shown picked up.
    fleet: Option<String>,
}

impl AiReplay {
    /// A replay of the turns that follow `before`.
    pub(super) fn new(before: GcState) -> Self {
        Self {
            shown: before,
            steps: VecDeque::new(),
            timer: None,
            fleet: None,
        }
    }

    /// Queue the steps that show `actions`, one AI turn's.
    pub(super) fn push_turn(&mut self, actions: &[GcAction]) {
        for a in actions {
            let look = |body: Option<&String>, fleet: Option<&String>| Step::Look {
                body: body.cloned(),
                fleet: fleet.cloned(),
            };
            match a {
                GcAction::BuyUnit { .. } | GcAction::BuyCard { .. } => {
                    self.steps.extend([Step::Apply(a.clone()), Step::Hold]);
                }
                GcAction::BuildFleet { body } => {
                    self.steps
                        .extend([look(Some(body), None), Step::Hold, Step::Apply(a.clone())]);
                }
                GcAction::Move { from, to, .. } => {
                    self.steps.extend([
                        look(Some(to), Some(from)),
                        Step::Hold,
                        Step::Apply(a.clone()),
                        look(Some(to), Some(to)),
                        Step::Hold,
                    ]);
                }
                GcAction::Land { body, .. } => {
                    self.steps
                        .extend([look(Some(body), None), Step::Hold, Step::Apply(a.clone())]);
                }
                GcAction::Push { .. } | GcAction::Skip | GcAction::PlayCard { .. } => {
                    self.steps.push_back(Step::Apply(a.clone()));
                }
            }
        }
    }

    /// Whether any step is left to show.
    pub(super) fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// End the current hold now (Accept).
    pub(super) fn hurry(&mut self) {
        if self.timer.is_some() {
            self.timer = Some(0.0);
        }
    }

    /// Run the steps due after `dt` seconds. Returns the body to select when
    /// a step looked somewhere, and whether anything changed.
    fn advance(&mut self, dt: f32) -> (Option<String>, bool) {
        let mut select = None;
        let mut changed = false;
        while let Some(step) = self.steps.front().cloned() {
            match step {
                Step::Look { body, fleet } => {
                    select = body.or(select);
                    self.fleet = fleet;
                    changed = true;
                }
                Step::Apply(a) => {
                    // The authority already applied it: a refusal here only
                    // leaves the picture a step behind.
                    let _ = apply(&mut self.shown, a);
                    changed = true;
                }
                Step::Hold => {
                    let left = self.timer.unwrap_or(STEP_HOLD) - dt;
                    if left > 0.0 {
                        self.timer = Some(left);
                        return (select, changed);
                    }
                    self.timer = None;
                }
            }
            self.steps.pop_front();
        }
        (select, changed)
    }
}

impl GcSession {
    /// The state the galaxy map draws: the shown copy while the AI's turn
    /// plays out, else the campaign.
    pub(in super::super) fn shown_state(&self) -> Option<&GcState> {
        match &self.replay {
            Some(r) => Some(&r.shown),
            None => self.state.as_ref(),
        }
    }

    /// Start showing the AI turns that follow `before` (queued with
    /// [`AiReplay::push_turn`]); the map waits on them.
    pub(super) fn begin_replay(&mut self, ui: &mut GcUiState) {
        ui.set_screen(GcScreen::GalaxyOverview);
        // Start on one of the AI side's fleets, as `ifs_freeform_ai` Enter
        // turns the map to the AI side (SetZoom 1 on its selection).
        let fleet = self.replay.as_ref().and_then(|r| {
            let side = r.shown.active_side;
            r.shown
                .fleets
                .iter()
                .find(|(_, f)| f.has(side))
                .map(|(b, _)| b.clone())
        });
        self.sync_replay_ui(ui, fleet);
    }

    /// Accept on the map while the AI's turn plays out.
    pub(super) fn hurry_replay(&mut self) {
        if let Some(r) = self.replay.as_mut() {
            r.hurry();
        }
    }

    /// One frame of the AI's turn on the map. When its last step has shown,
    /// the session carries on as after an AI turn (`after_ai_turns`).
    pub(in super::super) fn tick_replay(
        &mut self,
        ui: &mut GcUiState,
        dt: f32,
        save_dir: &std::path::Path,
    ) -> GcCommandResult {
        // The Game Menu (or any other screen) holds it.
        if ui.screen != GcScreen::GalaxyOverview {
            return GcCommandResult::Stay;
        }
        let Some(r) = self.replay.as_mut() else {
            return GcCommandResult::Stay;
        };
        let (select, changed) = r.advance(dt);
        if !r.is_empty() {
            if changed {
                self.sync_replay_ui(ui, select);
            }
            return GcCommandResult::Stay;
        }
        self.replay = None;
        ui.replaying = false;
        self.after_ai_turns(ui, save_dir)
    }

    /// The screens from the shown state: the AI side's strip and credits, its
    /// picked fleet and the selected planet, no actions for the player.
    fn sync_replay_ui(&mut self, ui: &mut GcUiState, select: Option<String>) {
        let Some(mut r) = self.replay.take() else {
            return;
        };
        let real = self.state.replace(r.shown);
        let real_fleet = std::mem::replace(&mut self.selected_fleet_body, r.fleet.clone());
        let real_pick = self.pick_shown(r.fleet.is_some());
        self.sync_ui(ui);
        if let Some(i) = select.and_then(|id| ui.bodies.iter().position(|b| b.id == id)) {
            ui.selected_body = i;
        }
        r.shown = std::mem::replace(&mut self.state, real).expect("the shown state");
        self.selected_fleet_body = real_fleet;
        self.fleet_pick = real_pick;
        self.replay = Some(r);
        ui.can_act = false;
        ui.waiting_for = None;
        ui.replaying = true;
    }
}

/// The card an AI side plays from `slot` (`None`: no card), by side.
pub(super) fn played_card(state: &GcState, side: u8, slot: Option<usize>) -> (u8, Option<String>) {
    let card = slot.and_then(|i| {
        state.sides[usize::from(side)]
            .cards
            .get(i)
            .cloned()
            .flatten()
    });
    (side, card)
}

/// Tell the player on Card Pick what the AI sides played, as the PS2's
/// advisor does (`ifs_freeform_battle_card` "mtg_%s_bonus_played_%s_them").
pub(super) fn show_played(ui: &mut GcUiState, played: &[(u8, Option<String>)]) {
    let lines: Vec<String> = played
        .iter()
        .map(|(side, card)| {
            let who = ui
                .side_names
                .get(usize::from(*side))
                .cloned()
                .unwrap_or_default();
            match card {
                Some(c) => format!("{who} plays {}.", super::card_display_name(c)),
                None => format!("{who} plays no bonus."),
            }
        })
        .collect();
    if !lines.is_empty() {
        ui.status_message = Some(lines.join(" "));
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{test_galaxy_def, test_installed_maps};
    use super::super::{saves_dir, GcCommandResult, GcSession};
    use super::*;
    use std::collections::BTreeSet;
    use ui::shell_ps2::galactic::GcUiCommand;

    /// A Move shows the lane first (the fleet picked up at its source, the
    /// target selected), then the fleet at the target, each for a hold.
    #[test]
    fn a_move_shows_its_lane_then_the_fleet_at_the_target() {
        let state = started("Moves").state.expect("a campaign");
        let mut r = AiReplay::new(state);
        let mv = GcAction::Move {
            from: "a".into(),
            to: "b".into(),
            land: None,
        };
        r.push_turn(std::slice::from_ref(&mv));
        assert_eq!(r.advance(0.0), (Some("b".into()), true));
        assert_eq!(r.fleet.as_deref(), Some("a"));
        // Held: nothing more until the hold runs out.
        assert_eq!(r.advance(STEP_HOLD * 0.5), (None, false));
        assert_eq!(r.advance(STEP_HOLD * 0.6), (Some("b".into()), true));
        assert_eq!(r.fleet.as_deref(), Some("b"));
        assert!(!r.is_empty());
        r.hurry();
        r.advance(0.0);
        assert!(r.is_empty());
    }

    fn started(profile: &str) -> GcSession {
        let tmp =
            std::env::temp_dir().join(format!("openbf_gc_replay_{profile}_{}", std::process::id()));
        let mut s = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let start = GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        };
        s.handle_command(
            start,
            &mut GcUiState::default(),
            &saves_dir(&tmp, profile),
            profile,
        );
        let _ = std::fs::remove_dir_all(&tmp);
        s
    }

    /// Ending the turn against the AI shows its turn on the map: the player
    /// cannot act, Accept hurries it, and afterwards the map is the campaign.
    #[test]
    fn the_ai_turn_plays_out_before_the_player_acts_again() {
        let tmp = std::env::temp_dir().join(format!("openbf_gc_replay_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Replay");
        let mut s = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        s.show_ai_turns = true;
        let mut ui = GcUiState::default();
        let start = GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        };
        s.handle_command(start, &mut ui, &save_dir, "Replay");
        let human = s.state.as_ref().unwrap().active_side;
        s.handle_command(GcUiCommand::SkipTurn, &mut ui, &save_dir, "Replay");
        assert!(s.replay.is_some(), "the AI's turn is shown");
        assert!(ui.replaying && !ui.can_act);
        assert_eq!(ui.screen, GcScreen::GalaxyOverview);
        // The map shows the AI side's turn; the campaign has moved on.
        assert_ne!(s.shown_state().unwrap().active_side, human);
        let mut ticks = 0;
        let mut res = GcCommandResult::Stay;
        while s.replay.is_some() {
            s.handle_command(GcUiCommand::HurryReplay, &mut ui, &save_dir, "Replay");
            res = s.tick_replay(&mut ui, 0.0, &save_dir);
            ticks += 1;
            assert!(ticks < 200, "the replay ends");
        }
        assert!(!ui.replaying);
        assert_eq!(s.shown_state(), s.state.as_ref());
        if res == GcCommandResult::Stay && s.state.as_ref().unwrap().pending.is_none() {
            assert_eq!(ui.screen, GcScreen::GalaxyOverview);
            assert!(ui.can_act);
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Card Pick names what the AI played, or that it played nothing.
    #[test]
    fn card_pick_names_the_ai_card() {
        let mut ui = GcUiState {
            side_names: ["Republic".into(), "CIS".into()],
            ..Default::default()
        };
        show_played(&mut ui, &[(1, Some("adrenaline".into()))]);
        assert_eq!(ui.status_message.as_deref(), Some("CIS plays Adrenaline."));
        show_played(&mut ui, &[(1, None)]);
        assert_eq!(ui.status_message.as_deref(), Some("CIS plays no bonus."));
    }
}
