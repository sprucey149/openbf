//! Command dispatch, action application, LAN authority, and AI turns for Galactic Conquest.

use std::collections::BTreeMap;
use std::path::Path;

use galactic::{
    ai_turn, apply, choose_battle_card, missing_era_mod, move_actions, new_game, read_save,
    write_save, ActionEffect, CustomSetup, GcAction, GcSetup, GcSetupKind, GcState, LayoutKind,
    SideController, VictoryRule,
};
use game::netplay::gc::{
    GalaxySender, GcEnvelope, GcLanHost, GcLanPeer, GcLanPhase, GcLanSeat, GcLogTally, GcRequest,
};
use ui::shell_ps2::galactic::{GcCustomSetup, GcScreen, GcUiCommand, GcUiState};

use super::super::stall::{self, Part};
use super::{
    difficulty_from_tier, replay, victory_from_custom, GcCommandResult, GcDriver, GcSession,
    GcVoice, LanHostDriver, LanPeerDriver,
};

/// Remove a save file. One already gone counts as removed.
fn remove_save(path: &Path) -> std::io::Result<()> {
    match stall::timed(Part::SaveRemove, || std::fs::remove_file(path)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// Whether two paths are one file. Names that differ only in case are one
/// on Windows and macOS.
pub(in crate::windowed) fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    real(a).is_some_and(|a| Some(a) == real(b))
}

/// Remove the save `old` that `new` was written in place of, unless they are
/// one file.
pub(super) fn remove_replaced(old: &Path, new: &Path) -> std::io::Result<()> {
    if same_file(old, new) {
        return Ok(());
    }
    remove_save(old)
}

impl GcSession {
    /// Handle one UI command, mutating `GcState`, running AI turns, autosaving, and syncing `ui`.
    /// The command's own advisor line is asked for from the campaign as it stood before it.
    pub(in crate::windowed) fn handle_command(
        &mut self,
        cmd: GcUiCommand,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) -> GcCommandResult {
        stall::note_command(&cmd);
        let lines = self.command_voice(&cmd, ui);
        let res = self.apply_command(cmd, ui, save_dir, owner_profile);
        self.voice.extend(lines.into_iter().map(GcVoice::Say));
        res
    }

    fn apply_command(
        &mut self,
        cmd: GcUiCommand,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) -> GcCommandResult {
        ui.status_message = self.read_only_reason.clone();
        if cmd == GcUiCommand::HurryReplay {
            self.hurry_replay();
        }

        // Guard mutating commands when a save is open read-only (missing era mod).
        if self.read_only_reason.is_some()
            && matches!(
                cmd,
                GcUiCommand::MoveFleet { .. }
                    | GcUiCommand::AttackSite { .. }
                    | GcUiCommand::LandSite { .. }
                    | GcUiCommand::PushSite { .. }
                    | GcUiCommand::BuildFleet { .. }
                    | GcUiCommand::BuyUnit { .. }
                    | GcUiCommand::BuyCard { .. }
                    | GcUiCommand::SkipTurn
                    | GcUiCommand::PickCard { .. }
                    | GcUiCommand::SaveGame { .. }
            )
        {
            ui.status_message = self.read_only_reason.clone();
            return GcCommandResult::Stay;
        }

        // A command that changes the campaign is one action, applied by the
        // campaign's authority (module header).
        if let Some(action) = self.command_action(&cmd) {
            return match action {
                Ok(action) => self.submit(action, ui, save_dir),
                Err(e) => {
                    ui.status_message = Some(e);
                    GcCommandResult::Stay
                }
            };
        }

        // The rest are this machine's own screens, but for the LAN setup.
        if self.is_lan_peer()
            && matches!(
                cmd,
                GcUiCommand::StartScenario { .. }
                    | GcUiCommand::StartCustom(_)
                    | GcUiCommand::ConfirmSides(_)
                    | GcUiCommand::SaveGame { .. }
                    | GcUiCommand::LoadGame { .. }
            )
        {
            ui.status_message =
                Some("The host runs this campaign; your copy is in your save list".into());
            return GcCommandResult::Stay;
        }

        match cmd {
            GcUiCommand::StartScenario {
                scenario_id,
                difficulty,
            } => {
                let seed = self.next_seed();
                let era_mod = self
                    .def
                    .scenarios
                    .get(&scenario_id)
                    .and_then(|s| self.era_mod_map.get(&s.era).cloned());
                let setup = GcSetup {
                    kind: GcSetupKind::Scenario(scenario_id.clone()),
                    victory: VictoryRule::TotalConquest,
                    difficulty: difficulty_from_tier(difficulty),
                    seed,
                    mods: self.active_mod_stamps.clone(),
                    era_mod,
                    splitscreen: self.splitscreen,
                };
                match new_game(
                    &self.def,
                    &self.installed_maps,
                    setup,
                    env!("CARGO_PKG_VERSION"),
                ) {
                    Ok(mut state) => {
                        if self.is_lan_host() {
                            // Every seat starts on the scenario's side; each moves on the sides screen.
                            let human = state.active_side;
                            self.begin_campaign(state, ui, save_dir);
                            self.lan_enter_sides(ui, |_| Some(human));
                            return GcCommandResult::Stay;
                        }
                        if self.splitscreen && !ui.seats.is_empty() {
                            let human = state.active_side;
                            let seat_ids: Vec<u8> = ui.seats.iter().map(|s| s.seat).collect();
                            state.sides[human as usize].controller =
                                SideController::Local(seat_ids);
                            state.seats =
                                ui.seats.iter().map(|s| (s.name.clone(), human)).collect();
                        } else if !owner_profile.is_empty() {
                            let human = state.active_side;
                            state.seats.insert(owner_profile.to_owned(), human);
                        }
                        self.begin_campaign(state, ui, save_dir);
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Cannot start scenario: {e}"));
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::StartCustom(custom) => {
                self.start_custom_game(&custom, None, ui, save_dir, owner_profile);
                GcCommandResult::Stay
            }
            GcUiCommand::ConfirmSides(pairs) => {
                if self.is_lan_host() {
                    self.lan_confirm_sides(ui, save_dir);
                } else {
                    let custom = ui.custom.clone();
                    self.start_custom_game(&custom, Some(&pairs), ui, save_dir, owner_profile);
                }
                GcCommandResult::Stay
            }
            GcUiCommand::SetSeats(picks) => {
                self.set_seats(&picks);
                GcCommandResult::Stay
            }
            GcUiCommand::SelectBody(body_id) => {
                if let Some(idx) = ui.bodies.iter().position(|b| b.id == body_id) {
                    ui.selected_body = idx;
                }
                if let Some(state) = &self.state {
                    if state.has_fleet(&body_id, state.active_side) && self.picked_fleet().is_none()
                    {
                        self.selected_fleet_body = Some(body_id);
                    }
                }
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::OpenBody(body_id) => {
                if let Some(idx) = ui.bodies.iter().position(|b| b.id == body_id) {
                    ui.selected_body = idx;
                }
                ui.selected_site = 0;
                ui.secondary_cursor = 0;
                ui.screen = GcScreen::BodyView;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::CloseBody => {
                ui.screen = GcScreen::GalaxyOverview;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::CycleFleet { delta } => {
                if let Some(state) = &self.state {
                    let active = state.active_side;
                    let fleets: Vec<String> = state
                        .fleets
                        .iter()
                        .filter(|(_, f)| f.has(active))
                        .map(|(b, _)| b.clone())
                        .collect();
                    if !fleets.is_empty() {
                        let cur = self
                            .selected_fleet_body
                            .as_deref()
                            .and_then(|b| fleets.iter().position(|x| x == b))
                            .unwrap_or(0) as isize;
                        let next =
                            (cur + delta as isize).rem_euclid(fleets.len() as isize) as usize;
                        self.selected_fleet_body = Some(fleets[next].clone());
                        self.sync_ui(ui);
                        self.focus_selected_fleet_body(ui);
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::PickFleet { body_id } => self.pick_fleet(body_id, ui),
            GcUiCommand::OpenPurchase => {
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::ContinueAfterResult => {
                self.last_result = None;
                if let GcDriver::LanPeer(p) = &mut self.driver {
                    // A guest's result screen is its own: the host's states move it on.
                    let _ = p;
                    self.lan_follow(ui, GcScreen::BattleResult);
                    return GcCommandResult::Stay;
                }
                let (has_winner, has_pending) = self.state.as_ref().map_or((false, false), |s| {
                    (s.winner.is_some(), s.pending.is_some())
                });
                let res = if has_winner {
                    ui.set_screen(GcScreen::CampaignEnd);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                } else if has_pending {
                    self.begin_card_pick(ui, save_dir)
                } else {
                    self.advance_ai_turns(ui, save_dir)
                };
                self.lan_after_change(ui, ui.screen);
                self.ask_launch(res)
            }
            // The shell opens the shared Options pages over the GC screens.
            GcUiCommand::OpenOptions
            | GcUiCommand::HurryReplay
            | GcUiCommand::NameSave { .. }
            | GcUiCommand::RenameSave { .. } => GcCommandResult::Stay,
            GcUiCommand::ReturnToShell | GcUiCommand::QuitToShell => {
                if !self.is_lan_peer() {
                    self.autosave_or_clear(save_dir);
                }
                GcCommandResult::ReturnToShell
            }
            GcUiCommand::OpenSaves { save_mode } => {
                ui.saves_mode_save = save_mode;
                self.refresh_saves(save_dir);
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::SaveGame { save_id, replace } => {
                let Some(state) = &self.state else {
                    ui.status_message = Some("No active campaign to save.".into());
                    return GcCommandResult::Stay;
                };
                // No id: Save As New, a name no save has yet.
                let target_id = save_id.unwrap_or_else(|| {
                    let base = if owner_profile.is_empty() {
                        "save"
                    } else {
                        owner_profile
                    };
                    (self.cached_saves.len() + 1..)
                        .map(|n| format!("{base}_{n}"))
                        .find(|id| !save_dir.join(format!("{id}.gcs")).exists())
                        .expect("an unused save name")
                });
                let path = save_dir.join(format!("{target_id}.gcs"));
                match stall::timed(Part::SaveWrite, || write_save(&path, state)) {
                    Ok(_) => {
                        self.save_id = Some(target_id.clone());
                        ui.status_message = Some(format!("Saved {target_id}"));
                        // Renamed: the old file goes only now that the new one is written.
                        if let Some(old) = replace.filter(|old| *old != target_id) {
                            let old_path = save_dir.join(format!("{old}.gcs"));
                            if let Err(e) = remove_replaced(&old_path, &path) {
                                ui.status_message =
                                    Some(format!("Saved {target_id}, but {old} stays: {e}"));
                            }
                        }
                        self.refresh_saves(save_dir);
                        if ui.screen == GcScreen::Saves {
                            ui.set_screen(GcScreen::GcPause);
                        }
                        self.sync_ui(ui);
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Save failed: {e}"));
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::LoadGame { save_id } => {
                let path = save_dir.join(format!("{save_id}.gcs"));
                match read_save(&path) {
                    Ok(mut state) => {
                        self.last_result = None;
                        self.card_picked = [false, false];
                        self.fleet_pick = None;
                        self.save_id = Some(save_id);
                        if let Some(mod_id) = missing_era_mod(&state, &self.active_mod_ids) {
                            let reason = format!("Needs mod {mod_id}");
                            self.read_only_reason = Some(reason.clone());
                            self.state = Some(state);
                            self.ensure_selected_fleet();
                            ui.set_screen(GcScreen::GalaxyOverview);
                            ui.status_message = Some(reason);
                            self.sync_ui(ui);
                            return GcCommandResult::Stay;
                        }
                        self.read_only_reason = None;
                        state.sync_installed_maps(&self.installed_maps);
                        let has_winner = state.winner.is_some();
                        let has_pending = state.pending.is_some();
                        self.victory_movie_queued = has_winner;
                        if self.is_lan_host() {
                            // A saved LAN campaign resumes with this session's seats:
                            // each keeps the side its name had, newcomers the first.
                            let sides = state.seats.clone();
                            self.state = Some(state);
                            self.ensure_selected_fleet();
                            self.lan_enter_sides(ui, |name| sides.get(name).copied());
                            return GcCommandResult::Stay;
                        }
                        self.state = Some(state);
                        self.ensure_selected_fleet();
                        if has_winner {
                            ui.set_screen(GcScreen::CampaignEnd);
                            self.sync_ui(ui);
                            GcCommandResult::Stay
                        } else if has_pending {
                            self.begin_card_pick(ui, save_dir)
                        } else {
                            ui.set_screen(GcScreen::GalaxyOverview);
                            self.sync_ui(ui);
                            self.focus_selected_fleet_body(ui);
                            GcCommandResult::Stay
                        }
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Load failed: {e}"));
                        GcCommandResult::Stay
                    }
                }
            }
            GcUiCommand::DeleteSave { save_id } => {
                let path = save_dir.join(format!("{save_id}.gcs"));
                if let Err(e) = remove_save(&path) {
                    ui.status_message = Some(format!("Delete failed: {e}"));
                } else {
                    if self.save_id.as_deref() == Some(save_id.as_str()) {
                        self.save_id = None;
                    }
                    // Only its row goes: the other saves are not read again.
                    self.cached_saves.retain(|s| s.id != save_id);
                    self.sync_ui(ui);
                    ui.clamp_saves_cursor();
                }
                GcCommandResult::Stay
            }
            // Turned into actions above.
            GcUiCommand::MoveFleet { .. }
            | GcUiCommand::AttackSite { .. }
            | GcUiCommand::LandSite { .. }
            | GcUiCommand::PushSite { .. }
            | GcUiCommand::BuildFleet { .. }
            | GcUiCommand::BuyUnit { .. }
            | GcUiCommand::BuyCard { .. }
            | GcUiCommand::SkipTurn
            | GcUiCommand::PickCard { .. } => GcCommandResult::Stay,
        }
    }

    /// The action a campaign-changing command asks for (`None`: the command
    /// changes only this machine's screens). Every driver builds it the same way.
    pub(super) fn command_action(&self, cmd: &GcUiCommand) -> Option<Result<GcAction, String>> {
        Some(match cmd.clone() {
            GcUiCommand::MoveFleet { to_body, land_site } => self
                .find_fleet_source_for(&to_body)
                .map(|from| GcAction::Move {
                    from,
                    to: to_body,
                    land: land_site,
                })
                .ok_or_else(|| "No adjacent fleet can move there.".to_owned()),
            GcUiCommand::AttackSite { body_id, site_id } => self
                .resolve_attack_action(&body_id, &site_id)
                .ok_or_else(|| "Cannot attack this site right now.".to_owned()),
            GcUiCommand::LandSite { body_id, site_id } => Ok(GcAction::Land {
                body: body_id,
                site: site_id,
            }),
            GcUiCommand::PushSite { from_site, to_site } => {
                Ok(GcAction::Push { from_site, to_site })
            }
            GcUiCommand::BuildFleet { body_id } => Ok(GcAction::BuildFleet { body: body_id }),
            GcUiCommand::BuyUnit { unit_id } => Ok(GcAction::BuyUnit { unit: unit_id }),
            GcUiCommand::BuyCard { card_id } => Ok(GcAction::BuyCard { card: card_id }),
            GcUiCommand::SkipTurn => Ok(GcAction::Skip),
            GcUiCommand::PickCard { side, card_id } => {
                let state = self.state.as_ref()?;
                if side > 1 {
                    return None;
                }
                let slot = card_id.and_then(|cid| {
                    state.sides[usize::from(side)]
                        .cards
                        .iter()
                        .position(|c| c.as_deref() == Some(cid.as_str()))
                });
                Ok(GcAction::PlayCard { side, slot })
            }
            _ => return None,
        })
    }

    /// One action, by this campaign's authority (module header).
    fn submit(&mut self, action: GcAction, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        match &mut self.driver {
            GcDriver::Local => self.apply_action(action, ui, save_dir),
            GcDriver::LanHost(h) => {
                let Some(state) = self.state.as_ref() else {
                    return GcCommandResult::Stay;
                };
                if h.phase != GcLanPhase::Playing {
                    return GcCommandResult::Stay;
                }
                if let Err(e) = h.auth.authorize(state, 0, &action) {
                    ui.status_message = Some(format!("{e:#}"));
                    return GcCommandResult::Stay;
                }
                let res = self.apply_action(action, ui, save_dir);
                self.lan_after_change(ui, ui.screen);
                self.ask_launch(res)
            }
            GcDriver::LanPeer(p) => {
                if p.phase != GcLanPhase::Playing {
                    return GcCommandResult::Stay;
                }
                if let GcAction::PlayCard { side, .. } = action {
                    // Picked: wait for the other side's card, not a second press.
                    self.card_picked[usize::from(side.min(1))] = true;
                }
                p.outbox.push(GcRequest::GcAction(action));
                ui.status_message = None;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
        }
    }

    /// Apply one action here (single player, or the LAN host's own or a
    /// guest's checked one): the rules, the card picks, the AI's turns that
    /// follow, the autosave and the screens.
    fn apply_action(
        &mut self,
        action: GcAction,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> GcCommandResult {
        let Some(state) = self.state.as_mut() else {
            return GcCommandResult::Stay;
        };
        match action {
            GcAction::PlayCard { side, slot } => {
                if side > 1 {
                    return GcCommandResult::Stay;
                }
                if let Err(e) = apply(state, GcAction::PlayCard { side, slot }) {
                    ui.status_message = Some(e);
                    return GcCommandResult::Stay;
                }
                self.card_picked[usize::from(side)] = true;
                if self.card_picked[0] && self.card_picked[1] {
                    self.autosave(save_dir);
                    self.sync_ui(ui);
                    GcCommandResult::LaunchBattle
                } else {
                    ui.cursor = 0;
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                }
            }
            GcAction::BuildFleet { body } => {
                match apply(state, GcAction::BuildFleet { body: body.clone() }) {
                    Ok(_) => {
                        self.autosave(save_dir);
                        self.selected_fleet_body = Some(body);
                        self.fleet_pick = None;
                        self.sync_ui(ui);
                    }
                    Err(e) => ui.status_message = Some(e),
                }
                GcCommandResult::Stay
            }
            action => match apply(state, action) {
                Ok(ActionEffect::BattleQueued) => {
                    self.card_picked = [false, false];
                    self.begin_card_pick(ui, save_dir)
                }
                Ok(ActionEffect::TurnEnded) => {
                    self.ensure_selected_fleet();
                    self.autosave(save_dir);
                    self.advance_ai_turns(ui, save_dir)
                }
                Ok(ActionEffect::CampaignEnded(_)) => {
                    self.autosave(save_dir);
                    ui.set_screen(GcScreen::CampaignEnd);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                }
                Ok(ActionEffect::Purchased | ActionEffect::CardSelected) => {
                    self.autosave(save_dir);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                }
                Err(e) => {
                    ui.status_message = Some(e);
                    GcCommandResult::Stay
                }
            },
        }
    }

    /// The card picks before a queued battle: the AI picks for its sides; a
    /// human side picks on the card pick screen. Every side picked: launch.
    fn begin_card_pick(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        let mut played = Vec::new();
        if let Some(state) = self.state.as_mut() {
            if let Some(pending) = &state.pending {
                let attacker = pending.attacker;
                let defender = 1 - attacker;
                for side in [attacker, defender] {
                    if self.card_picked[side as usize] {
                        continue;
                    }
                    if state
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.cards[side as usize].is_some())
                    {
                        self.card_picked[side as usize] = true;
                        continue;
                    }
                    if state.sides[side as usize].controller == SideController::Ai {
                        let slot = choose_battle_card(state, side);
                        played.push(replay::played_card(state, side, slot));
                        let _ = apply(state, GcAction::PlayCard { side, slot });
                        self.card_picked[side as usize] = true;
                    }
                }
            }
        }

        if self.card_picked[0] && self.card_picked[1] {
            self.autosave(save_dir);
            self.sync_ui(ui);
            return GcCommandResult::LaunchBattle;
        }

        ui.set_screen(GcScreen::CardPick);
        self.sync_ui(ui);
        replay::show_played(ui, &played);
        GcCommandResult::Stay
    }

    // -----------------------------------------------------------------------
    // LAN (module header; `netplay::gc` for the wire and the command rule)
    // -----------------------------------------------------------------------

    /// This session as the LAN host's, its seats `seats` (setup comes first).
    pub fn make_lan_host(&mut self, seats: Vec<GcLanSeat>) {
        self.driver = GcDriver::LanHost(Box::new(LanHostDriver {
            auth: GcLanHost::new(seats),
            phase: GcLanPhase::Setup,
            sender: None,
            seq: 0,
            result: None,
            battle_asked: false,
        }));
    }

    /// This session as a LAN guest's.
    pub fn make_lan_peer(&mut self, my_slots: Vec<u8>, host_name: String) {
        self.driver = GcDriver::LanPeer(Box::new(LanPeerDriver {
            my_slots,
            phase: GcLanPhase::Setup,
            seats: Vec::new(),
            tally: GcLogTally::default(),
            result_seen: 0,
            outbox: Vec::new(),
            host_name,
        }));
    }

    /// A new or loaded campaign is in play here: fresh flags, the autosave, the galaxy.
    fn begin_campaign(&mut self, state: GcState, ui: &mut GcUiState, save_dir: &Path) {
        self.state = Some(state);
        self.save_id = None;
        self.last_result = None;
        self.read_only_reason = None;
        self.victory_movie_queued = false;
        self.card_picked = [false, false];
        self.fleet_pick = None;
        self.ensure_selected_fleet();
        // The LAN host saves once its sides are LAN's (`lan_confirm_sides`),
        // so its single-player autosave of the same scenario is never touched.
        if !self.is_lan_host() {
            self.autosave(save_dir);
        }
        ui.set_screen(GcScreen::GalaxyOverview);
        self.sync_ui(ui);
        self.focus_selected_fleet_body(ui);
    }

    /// The host's campaign is built: every seat picks a side (`side_of` gives
    /// each seated name its first side), the galaxy starts going out.
    fn lan_enter_sides(&mut self, ui: &mut GcUiState, side_of: impl Fn(&str) -> Option<u8>) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let first = state.active_side;
        h.auth.clear_ready();
        for seat in h.auth.seats().to_vec() {
            h.auth
                .set_side(seat.slot, side_of(&seat.name).unwrap_or(first));
        }
        h.auth.apply_controllers(state);
        h.phase = GcLanPhase::Sides;
        h.result = None;
        h.battle_asked = false;
        h.seq += 1;
        match GalaxySender::new(&state.galaxy) {
            Ok(mut sender) => {
                for s in h.auth.seats() {
                    if s.machine != 0 {
                        sender.add_machine(s.machine);
                    }
                }
                h.sender = Some(sender);
            }
            Err(e) => {
                ui.status_message = Some(format!("Cannot send this galaxy: {e:#}"));
                h.sender = None;
            }
        }
        ui.set_screen(GcScreen::Sides);
        self.sync_ui(ui);
        // The seats came in with the sync: show this machine's own row.
        ui::shell_ps2::galactic::open_on_own_row(ui);
    }

    /// The host starts: the seats' sides decide each side's commander (a
    /// side with no human is the AI's), and play begins. The host's own record
    /// decides, not the screen's pairs: it starts only once every seat there is
    /// ready, and a ready seat's side is already fixed.
    fn lan_confirm_sides(&mut self, ui: &mut GcUiState, save_dir: &Path) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if !h.auth.all_ready() {
            // Not yet: the timer runs again and asks once more.
            ui.sides_timer = None;
            return;
        }
        h.auth.apply_controllers(state);
        h.phase = GcLanPhase::Playing;
        h.seq += 1;
        self.card_picked = [false, false];
        self.ensure_selected_fleet();
        self.autosave(save_dir);
        self.lan_follow(ui, GcScreen::Sides);
    }

    /// After a change on the host: the next state number, and the host's own
    /// screens follow the campaign (`prev`: the screen it was on).
    fn lan_after_change(&mut self, ui: &mut GcUiState, prev: GcScreen) {
        if let GcDriver::LanHost(h) = &mut self.driver {
            h.seq += 1;
            self.lan_follow(ui, prev);
        }
    }

    /// A launch asked for on the LAN host is asked once until it is played.
    fn ask_launch(&mut self, res: GcCommandResult) -> GcCommandResult {
        if let (GcCommandResult::LaunchBattle, GcDriver::LanHost(h)) = (res, &mut self.driver) {
            h.battle_asked = true;
        }
        res
    }

    /// LAN screens follow the campaign: the sides screen, the end, an unseen
    /// result, the card pick of a queued battle; otherwise the screen this
    /// machine was browsing (`prev`) stays.
    pub fn lan_follow(&mut self, ui: &mut GcUiState, prev: GcScreen) {
        let Some(lan) = self.lan_view() else {
            return;
        };
        let phase = lan.phase;
        let Some(state) = self.state.as_ref() else {
            return;
        };
        let target = if phase == GcLanPhase::Sides {
            GcScreen::Sides
        } else if state.winner.is_some() {
            GcScreen::CampaignEnd
        } else if self.last_result.is_some() {
            GcScreen::BattleResult
        } else if state.pending.is_some() {
            GcScreen::CardPick
        } else if matches!(
            prev,
            GcScreen::CardPick
                | GcScreen::BattleResult
                | GcScreen::CampaignEnd
                | GcScreen::Sides
                | GcScreen::ScenarioSelect
                | GcScreen::CustomSetup
        ) {
            GcScreen::GalaxyOverview
        } else {
            prev
        };
        self.ensure_selected_fleet();
        if target == ui.screen {
            self.sync_ui(ui);
            return;
        }
        let opens_sides = target == GcScreen::Sides;
        if target == prev {
            ui.screen = prev;
        } else {
            ui.set_screen(target);
        }
        self.sync_ui(ui);
        if opens_sides {
            // The seats came in with the sync: show this machine's own row.
            ui::shell_ps2::galactic::open_on_own_row(ui);
        }
        if ui.screen == GcScreen::GalaxyOverview {
            self.focus_selected_fleet_body(ui);
        }
    }

    /// The host applies a guest machine's action, if that machine holds the
    /// command it needs.
    pub(in crate::windowed) fn lan_apply_remote(
        &mut self,
        machine: u8,
        action: GcAction,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> Result<GcCommandResult, String> {
        let GcDriver::LanHost(h) = &self.driver else {
            return Err("not the LAN host".into());
        };
        if h.phase != GcLanPhase::Playing {
            return Err("the campaign has not started".into());
        }
        let state = self.state.as_ref().ok_or("no campaign")?;
        h.auth
            .authorize(state, machine, &action)
            .map_err(|e| format!("{e:#}"))?;
        let prev = ui.screen;
        let status = ui.status_message.take();
        let res = self.apply_action(action, ui, save_dir);
        // Another machine's error is not this one's to read.
        ui.status_message = status;
        self.lan_after_change(ui, prev);
        Ok(self.ask_launch(res))
    }

    /// A guest machine joined the host's campaign: its seats join the side
    /// with fewer humans among the sides humans already hold (an AI side
    /// stays the AI's), or the side their names had in this campaign.
    pub fn lan_seat_machine(&mut self, seats: Vec<GcLanSeat>, ui: &mut GcUiState) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        let machine = seats.first().map(|s| s.machine);
        for mut seat in seats {
            if h.auth.side_of(seat.slot).is_some() {
                continue;
            }
            let known = self
                .state
                .as_ref()
                .and_then(|s| s.seats.get(&seat.name).copied());
            let count = |side: u8| h.auth.seats().iter().filter(|s| s.side == side).count();
            let held = [count(0) > 0, count(1) > 0];
            seat.side = known.unwrap_or(match held {
                [true, true] => u8::from(count(1) < count(0)),
                [false, true] => 1,
                _ => 0,
            });
            h.auth.seat(seat);
        }
        if let (Some(m), Some(sender)) = (machine, h.sender.as_mut()) {
            sender.add_machine(m);
        }
        h.seq += 1;
        if h.phase == GcLanPhase::Playing {
            if let Some(state) = self.state.as_mut() {
                h.auth.apply_controllers(state);
            }
        }
        self.sync_ui(ui);
    }

    /// A guest's player left the host's campaign: its seat goes (and the
    /// galaxy delivery to its machine once none of its seats is left), and
    /// command of its side passes on, or to the AI. Returns whether anything
    /// changed.
    pub(in crate::windowed) fn lan_remove_slot(
        &mut self,
        slot: u8,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> bool {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return false;
        };
        let Some(machine) = h
            .auth
            .seats()
            .iter()
            .find(|s| s.slot == slot)
            .map(|s| s.machine)
        else {
            return false;
        };
        if machine == 0 {
            return false;
        }
        h.auth.remove_slot(slot);
        if !h.auth.seats().iter().any(|s| s.machine == machine) {
            if let Some(sender) = h.sender.as_mut() {
                sender.remove_machine(machine);
            }
        }
        h.seq += 1;
        if h.phase == GcLanPhase::Playing {
            if let Some(state) = self.state.as_mut() {
                h.auth.apply_controllers(state);
            }
            self.autosave(save_dir);
        }
        let prev = ui.screen;
        self.lan_follow(ui, prev);
        true
    }

    /// A guest's galaxy report (`GcRequest::GcGalaxy`).
    pub(in crate::windowed) fn lan_galaxy_report(
        &mut self,
        machine: u8,
        digest: &str,
        missing: &[u16],
    ) {
        if let GcDriver::LanHost(h) = &mut self.driver {
            if let Some(sender) = h.sender.as_mut() {
                sender.on_report(machine, digest, missing);
            }
        }
    }

    /// The host's work between frames: the AI's turns and card picks when no
    /// human has to act first (after a start, a load, a leave). Waits while
    /// the host reads a battle's result, as single player's Continue does.
    pub(in crate::windowed) fn lan_host_tick(
        &mut self,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> GcCommandResult {
        let GcDriver::LanHost(h) = &self.driver else {
            return GcCommandResult::Stay;
        };
        if h.phase != GcLanPhase::Playing
            || self.last_result.is_some()
            || ui.screen == GcScreen::BattleResult
        {
            return GcCommandResult::Stay;
        }
        let asked = h.battle_asked;
        let Some(state) = self.state.as_ref() else {
            return GcCommandResult::Stay;
        };
        if state.winner.is_some() {
            return GcCommandResult::Stay;
        }
        let prev = ui.screen;
        let res = match &state.pending {
            None => {
                if let GcDriver::LanHost(h) = &mut self.driver {
                    h.battle_asked = false;
                }
                if state.sides[usize::from(state.active_side.min(1))].controller
                    != SideController::Ai
                {
                    return GcCommandResult::Stay;
                }
                self.advance_ai_turns(ui, save_dir)
            }
            Some(_) if asked => return GcCommandResult::Stay,
            Some(p) => {
                let ai_unpicked = [p.attacker, 1 - p.attacker].into_iter().any(|s| {
                    !self.card_picked[usize::from(s)]
                        && state.sides[usize::from(s)].controller == SideController::Ai
                });
                if !(ai_unpicked || self.card_picked == [true, true]) {
                    return GcCommandResult::Stay;
                }
                self.begin_card_pick(ui, save_dir)
            }
        };
        self.lan_after_change(ui, prev);
        self.ask_launch(res)
    }

    /// The launch asked for could not happen (the map did not load): ask
    /// again only after the campaign moves.
    pub fn lan_battle_played(&mut self) {
        if let GcDriver::LanHost(h) = &mut self.driver {
            h.battle_asked = false;
        }
    }

    /// The host's envelope for this frame's lobby state (`netplay::gc`).
    pub fn lan_envelope(&mut self, now_s: f64) -> Option<GcEnvelope> {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return None;
        };
        let state = match (&self.state, h.phase) {
            (Some(s), GcLanPhase::Sides | GcLanPhase::Playing) => s,
            _ => return Some(GcEnvelope::setup()),
        };
        let sender = h.sender.as_mut()?;
        let (m, tally) = game::netplay::gc::wire_state(state);
        Some(GcEnvelope {
            phase: h.phase,
            digest: sender.digest().to_owned(),
            chunks: sender.total(),
            chunk: sender.chunk_at(now_s),
            seats: h.auth.seats().to_vec(),
            seq: h.seq,
            state: Some(Box::new(m)),
            tally,
            card_picked: self.card_picked,
            result: h.result.clone(),
        })
    }

    /// A guest takes the host's latest envelope (the galaxy is `peer`'s).
    pub fn lan_receive(&mut self, peer: &GcLanPeer, ui: &mut GcUiState) {
        let Some(env) = peer.envelope() else {
            return;
        };
        let first = self.state.is_none();
        let GcDriver::LanPeer(p) = &mut self.driver else {
            return;
        };
        p.phase = env.phase;
        p.seats.clone_from(&env.seats);
        p.tally = env.tally;
        if env.phase == GcLanPhase::Setup {
            self.state = None;
            return;
        }
        let Ok(state) = peer.snapshot_state() else {
            return;
        };
        if let Some((seq, res)) = &env.result {
            // A result from before this guest arrived is not news to it.
            if first {
                p.result_seen = *seq;
            } else if *seq > p.result_seen {
                p.result_seen = *seq;
                self.last_result = Some(res.clone());
            }
        }
        self.card_picked = env.card_picked;
        self.state = Some(state);
        let prev = ui.screen;
        self.lan_follow(ui, prev);
    }

    /// A guest's requests for the host, taken by the frame loop.
    pub fn take_lan_requests(&mut self) -> Vec<GcRequest> {
        match &mut self.driver {
            GcDriver::LanPeer(p) => std::mem::take(&mut p.outbox),
            _ => Vec::new(),
        }
    }

    /// The host applied a battle's outcome: the guests' result screens get it, numbered.
    pub(super) fn lan_note_result(&mut self) {
        if let (GcDriver::LanHost(h), Some(res)) = (&mut self.driver, &self.last_result) {
            let n = h.result.as_ref().map_or(0, |(n, _)| *n) + 1;
            h.result = Some((n, res.clone()));
            h.battle_asked = false;
            h.seq += 1;
        }
    }

    /// This guest machine's side (its first seat's), for its fork copy.
    pub fn lan_own_side(&self) -> Option<u8> {
        match &self.driver {
            GcDriver::LanPeer(p) => p
                .seats
                .iter()
                .find(|s| p.my_slots.first() == Some(&s.slot))
                .map(|s| s.side),
            _ => None,
        }
    }

    /// The LAN seats and their sides (the host's table or a guest's copy).
    pub fn lan_seats(&self) -> Vec<GcLanSeat> {
        self.lan_view()
            .map(|l| l.seats.to_vec())
            .unwrap_or_default()
    }

    /// Where the LAN campaign stands (`None` in single player).
    pub fn lan_phase(&self) -> Option<GcLanPhase> {
        self.lan_view().map(|l| l.phase)
    }

    fn next_seed(&mut self) -> u64 {
        let s = self.seed_counter;
        self.seed_counter = self.seed_counter.wrapping_add(0x9e37_79b9_7f4a_7c15);
        s
    }

    fn start_custom_game(
        &mut self,
        custom: &GcCustomSetup,
        seat_pairs: Option<&[(u8, u8)]>,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) {
        let era_ids: Vec<String> = self.def.eras.keys().cloned().collect();
        let era_id = era_ids
            .get(custom.era_index)
            .or_else(|| era_ids.first())
            .cloned()
            .unwrap_or_else(|| "cw".into());
        let seed = self.next_seed();
        let era_mod = self.era_mod_map.get(&era_id).cloned();
        let setup = GcSetup {
            kind: GcSetupKind::Custom(CustomSetup {
                era: era_id.clone(),
                layout: if custom.random_layout {
                    LayoutKind::Random
                } else {
                    LayoutKind::Fixed
                },
                victory: victory_from_custom(custom),
                include_mod_sites: custom.mod_sites,
            }),
            victory: victory_from_custom(custom),
            difficulty: difficulty_from_tier(custom.difficulty),
            seed,
            mods: self.active_mod_stamps.clone(),
            era_mod,
            splitscreen: self.splitscreen || seat_pairs.is_some(),
        };
        match new_game(
            &self.def,
            &self.installed_maps,
            setup,
            env!("CARGO_PKG_VERSION"),
        ) {
            Ok(state) if self.is_lan_host() => {
                // The LAN sides screen comes after the setup, for every seat.
                self.begin_campaign(state, ui, save_dir);
                self.lan_enter_sides(ui, |_| None);
            }
            Ok(mut state) => {
                if let Some(pairs) = seat_pairs {
                    let mut side_seats: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
                    for &(seat, side) in pairs {
                        let s = (side % 2) as usize;
                        side_seats[s].push(seat);
                    }
                    for s in 0..2 {
                        state.sides[s].controller = if side_seats[s].is_empty() {
                            SideController::Ai
                        } else {
                            SideController::Local(side_seats[s].clone())
                        };
                    }
                    let mut seat_map = BTreeMap::new();
                    for assignment in &ui.seats {
                        seat_map.insert(assignment.name.clone(), assignment.side % 2);
                    }
                    state.seats = seat_map;
                } else if custom.versus {
                    state.sides[0].controller = SideController::Local(vec![0]);
                    state.sides[1].controller = SideController::Local(vec![1]);
                } else if !owner_profile.is_empty() {
                    state.seats.insert(owner_profile.to_owned(), 0);
                }
                self.begin_campaign(state, ui, save_dir);
            }
            Err(e) => {
                ui.status_message = Some(format!("Cannot start custom GC: {e}"));
            }
        }
    }

    fn advance_ai_turns(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        const MAX_CONSECUTIVE_AI_TURNS: usize = 16;
        for _ in 0..MAX_CONSECUTIVE_AI_TURNS {
            let should_run_ai = self.state.as_ref().is_some_and(|s| {
                s.winner.is_none()
                    && s.pending.is_none()
                    && s.sides[s.active_side as usize].controller == SideController::Ai
            });
            if !should_run_ai {
                break;
            }
            let show = self.show_ai_turns && matches!(self.driver, GcDriver::Local);
            if let Some(state) = self.state.as_mut() {
                let before = show.then(|| state.clone());
                match ai_turn(state) {
                    Ok(actions) => {
                        if let Some(before) = before {
                            self.replay
                                .get_or_insert_with(|| replay::AiReplay::new(before))
                                .push_turn(&actions);
                        }
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("AI turn error: {e}"));
                        break;
                    }
                }
            }
            self.autosave(save_dir);
        }
        if self.replay.as_ref().is_some_and(|r| !r.is_empty()) {
            self.begin_replay(ui);
            return GcCommandResult::Stay;
        }
        self.replay = None;
        self.after_ai_turns(ui, save_dir)
    }

    /// The screen after the AI's turns: the campaign's end, the card pick of
    /// a battle it queued, or the player's turn on the map.
    pub(super) fn after_ai_turns(
        &mut self,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> GcCommandResult {
        let (has_winner, has_pending) = self.state.as_ref().map_or((false, false), |s| {
            (s.winner.is_some(), s.pending.is_some())
        });
        if has_winner {
            ui.set_screen(GcScreen::CampaignEnd);
            self.sync_ui(ui);
            GcCommandResult::Stay
        } else if has_pending {
            self.begin_card_pick(ui, save_dir)
        } else {
            self.ensure_selected_fleet();
            ui.set_screen(GcScreen::GalaxyOverview);
            self.sync_ui(ui);
            self.focus_selected_fleet_body(ui);
            GcCommandResult::Stay
        }
    }

    fn find_fleet_source_for(&self, to_body: &str) -> Option<String> {
        let state = self.state.as_ref()?;
        let active = state.active_side;
        // A picked fleet is the only one that moves; out of reach, no move.
        if let Some(p) = self.picked_fleet() {
            return state
                .galaxy
                .are_lane_linked(p, to_body)
                .then(|| p.to_owned());
        }
        if let Some(selected) = &self.selected_fleet_body {
            if state.has_fleet(selected, active) && state.galaxy.are_lane_linked(selected, to_body)
            {
                return Some(selected.clone());
            }
        }
        state
            .fleets
            .iter()
            .find(|(from, f)| f.has(active) && state.galaxy.are_lane_linked(from, to_body))
            .map(|(from, _)| from.clone())
    }

    fn resolve_attack_action(&self, body_id: &str, site_id: &str) -> Option<GcAction> {
        let state = self.state.as_ref()?;
        let active = state.active_side;
        let enemy = 1 - active;
        if state.has_fleet(body_id, active) && !state.has_fleet(body_id, enemy) {
            return Some(GcAction::Land {
                body: body_id.to_owned(),
                site: site_id.to_owned(),
            });
        }
        if let Some(from) = self.find_fleet_source_for(body_id) {
            return Some(GcAction::Move {
                from,
                to: body_id.to_owned(),
                land: Some(site_id.to_owned()),
            });
        }
        let legal = move_actions(state);
        legal
            .into_iter()
            .find(|act| matches!(act, GcAction::Push { to_site, .. } if to_site == site_id))
    }

    pub(super) fn ensure_selected_fleet(&mut self) {
        let Some(state) = &self.state else {
            self.selected_fleet_body = None;
            return;
        };
        let active = state.active_side;
        if let Some(cur) = &self.selected_fleet_body {
            if state.has_fleet(cur, active) {
                return;
            }
        }
        self.selected_fleet_body = state
            .fleets
            .iter()
            .find(|(_, f)| f.has(active))
            .map(|(b, _)| b.clone());
    }

    fn focus_selected_fleet_body(&self, ui: &mut GcUiState) {
        if let Some(fleet_body) = &self.selected_fleet_body {
            if let Some(idx) = ui.bodies.iter().position(|b| &b.id == fleet_body) {
                ui.selected_body = idx;
            }
        }
    }
}
