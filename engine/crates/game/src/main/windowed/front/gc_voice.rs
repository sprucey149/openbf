//! Galactic Conquest advisor voice: which `mtg_<side>_*` line of the galaxy bank (`bf2_gal1`,
//! stream `gal_vo_slow`) each screen and action asks for. Checked against the original game's
//! GC shell scripts: every line goes through one PlayVoice that stops the line playing and
//! starts the new one 2-D, with no cooldown, in the acting side's advisor voice.
//!
//! - Fleet screen: entry `fleet_select`; a fleet chosen `fleet_move`; Back while choosing
//!   where it goes `fleet_cancel_move`; a refused move `fleet_cannot_move_us`; a fleet built
//!   `fleet_bought_us`, or `fleet_broke_us` when credits are short; the cursor onto a planet
//!   someone holds `planet_name_<planet>`.
//! - Battle queued: `fleet_attacking_us` or `planet_attacking_<planet>_us` when the attacker
//!   is the listener's. The original asks the defender's `_them` form otherwise, and the bank
//!   has none of them, so nothing is asked.
//! - Result: `fleet/planet_won`, `_lost` or `_defended`, from the listener's side (below).
//! - Purchases: `unit_select`, `unit_bought_<class>_us`, `unit_broke_us`; `tech_select_card`,
//!   `bonus_bought_<bonus>_us`, `bonus_broke_us`.
//! - Card pick: `bonus_select_play` on entry for a side with cards, and the picking side's
//!   `bonus_played_<bonus>_us` for every card played, the AI's included. The original's card
//!   screen also defines a `bonus_played_<bonus>_them` form but never plays it (its only
//!   PlayVoice on a pick is the `_us` one), so neither does this.
//! - The end screen stops the voice.
//!
//! Whose voice: each machine speaks for the sides its own seats command (LAN: this peer's
//! seats; splitscreen and single player: the local sides). When both sides are local
//! (splitscreen versus) the acting side speaks: the side whose turn it is, the picking side,
//! and the attacker for a result. Presentation only: nothing here changes the campaign.

use super::*;
use ui::shell_ps2::galactic::GcPurchaseTab;

/// The planets the original gave lines (`planet_name`, `planet_attacking`, results). Other
/// bodies (Bespin, Rhen Var, Tantive IV, mod sites) stay silent.
pub(in super::super::super) const PLANETS: [&str; 16] = [
    "cor", "dag", "dea", "end", "fel", "geo", "hot", "kam", "kas", "mus", "myg", "nab", "pol",
    "tat", "uta", "yav",
];

/// The class word of a unit's bought line (the original's purchase table).
pub(in super::super::super) fn unit_word(unit_id: &str) -> Option<&'static str> {
    Some(match unit_id {
        "soldier" => "rifleman",
        "pilot" => "pilot",
        "assault" => "rocketeer",
        "sniper" => "sniper",
        "marine" => "marine",
        "engineer" => "engineer",
        "officer" => "officer",
        "special" => "special",
        _ => return None,
    })
}

/// `mtg_<side code>_<rest>`.
pub(in super::super::super) fn line(code: &str, rest: &str) -> String {
    format!("mtg_{code}_{rest}")
}

/// A refusal for want of credits (the economy's own wording).
fn short_of_credits(e: &str) -> bool {
    e.starts_with("not enough credits")
}

/// A pending battle's identity.
type PendingKey = (String, Option<String>, u8, u64);

/// What the voice observer saw last.
#[derive(Debug, Default)]
pub(super) struct VoiceSeen {
    screen: Option<GcScreen>,
    tab: Option<GcPurchaseTab>,
    pick: Option<u8>,
    /// The side whose turn it was.
    active: u8,
    /// The pending battle and which sides' cards were announced.
    pending: Option<(PendingKey, [bool; 2])>,
    /// The last battle's attacker, for its result.
    pub(super) attacker: Option<u8>,
}

impl GcSession {
    /// The advisor lines asked for since the last call, in order.
    pub(in super::super::super) fn take_voice(&mut self) -> Vec<GcVoice> {
        std::mem::take(&mut self.voice)
    }

    /// Whether this machine speaks for `side` (module header).
    fn speaks_for(&self, state: &GcState, side: u8) -> bool {
        side <= 1 && self.side_is_mine(state, side)
    }

    /// The active side may act and this machine speaks for it.
    fn my_turn(&self, state: &GcState) -> bool {
        state.winner.is_none()
            && state.pending.is_none()
            && self.lan_phase().is_none_or(|p| p == GcLanPhase::Playing)
            && self.speaks_for(state, state.active_side)
    }

    /// The line a command asks for, judged on the campaign before it applies (the same
    /// checks the rules make; a LAN guest's request is judged on its copy).
    pub(super) fn command_voice(&self, cmd: &GcUiCommand, ui: &GcUiState) -> Vec<String> {
        let Some(state) = self.state.as_ref() else {
            return Vec::new();
        };
        if self.read_only_reason.is_some() || !self.my_turn(state) {
            return Vec::new();
        }
        let side = state.active_side;
        let code = state.sides[usize::from(side)].code.as_str();
        let say = |rest: &str| vec![line(code, rest)];
        match cmd {
            GcUiCommand::CycleFleet { .. } => {
                if state.fleets.values().any(|f| f.has(side)) {
                    say("fleet_move")
                } else {
                    Vec::new()
                }
            }
            // A fleet picked up on the map, or put down (Back).
            GcUiCommand::PickFleet { body_id: Some(b) } if state.has_fleet(b, side) => {
                say("fleet_move")
            }
            GcUiCommand::PickFleet { body_id: None } if self.picked_fleet().is_some() => {
                say("fleet_cancel_move")
            }
            // Backing out of a body the chosen fleet could move to: the move is called off.
            GcUiCommand::CloseBody => {
                let target = ui.current_body().is_some_and(|b| b.can_move_here);
                if target && self.picked_fleet().is_some() {
                    say("fleet_cancel_move")
                } else {
                    Vec::new()
                }
            }
            GcUiCommand::SelectBody(body) => {
                let held =
                    state.side_owns_any_site_on(body, 0) || state.side_owns_any_site_on(body, 1);
                if held && PLANETS.contains(&body.as_str()) {
                    say(&format!("planet_name_{body}"))
                } else {
                    Vec::new()
                }
            }
            GcUiCommand::MoveFleet { .. } | GcUiCommand::AttackSite { .. } => {
                let refused = match self.command_action(cmd) {
                    Some(Ok(a)) => {
                        matches!(cmd, GcUiCommand::MoveFleet { .. })
                            && !move_actions(state).contains(&a)
                    }
                    Some(Err(_)) => true,
                    None => false,
                };
                if refused {
                    say("fleet_cannot_move_us")
                } else {
                    Vec::new()
                }
            }
            GcUiCommand::BuildFleet { body_id } => match can_build_fleet(state, side, body_id) {
                Ok(_) => say("fleet_bought_us"),
                Err(e) if short_of_credits(&e) => say("fleet_broke_us"),
                Err(_) => Vec::new(),
            },
            GcUiCommand::BuyUnit { unit_id } => match can_buy_unit(state, side, unit_id) {
                Ok(_) => unit_word(unit_id)
                    .map(|w| say(&format!("unit_bought_{w}_us")))
                    .unwrap_or_default(),
                Err(e) if short_of_credits(&e) => say("unit_broke_us"),
                Err(_) => Vec::new(),
            },
            GcUiCommand::BuyCard { card_id } => match can_buy_card(state, side, card_id) {
                Ok(_) => state
                    .galaxy
                    .economy
                    .cards
                    .get(card_id)
                    .map(|c| say(&format!("bonus_bought_{}_us", c.bonus)))
                    .unwrap_or_default(),
                Err(e) if short_of_credits(&e) => say("bonus_broke_us"),
                Err(_) => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The lines the campaign and the screens ask for as they change: a battle queued, the
    /// cards played, a screen entered. Called once a frame and after every command; asks
    /// for nothing when nothing changed.
    pub(in super::super::super) fn observe_voice(&mut self, ui: &GcUiState) {
        let Some(state) = self.state.as_ref() else {
            self.voice_seen = VoiceSeen::default();
            return;
        };
        let mut out = Vec::new();
        let code = |side: u8| state.sides[usize::from(side.min(1))].code.clone();

        // A battle queued: the attacking line, then the cards as each side plays one. A
        // battle queued by a result (the landing after a won space battle) is announced
        // once the result is read, as the original's battle screen follows its result.
        let reading = matches!(ui.screen, GcScreen::BattleResult | GcScreen::CampaignEnd);
        match &state.pending {
            _ if reading => {}
            Some(p) => {
                let key: PendingKey = (p.body.clone(), p.site.clone(), p.attacker, p.mission_seed);
                if self.voice_seen.pending.as_ref().map(|(k, _)| k) != Some(&key) {
                    self.voice_seen.pending = Some((key, [false, false]));
                    if self.speaks_for(state, p.attacker) {
                        let rest = match p.kind {
                            BattleKind::Space => Some("fleet_attacking_us".to_owned()),
                            BattleKind::Ground => PLANETS
                                .contains(&p.body.as_str())
                                .then(|| format!("planet_attacking_{}_us", p.body)),
                        };
                        out.extend(rest.map(|r| line(&code(p.attacker), &r)));
                    }
                }
                self.voice_seen.attacker = Some(p.attacker);
                let mut announced = self
                    .voice_seen
                    .pending
                    .as_ref()
                    .map_or([false; 2], |(_, a)| *a);
                // The attacker picks first; the defender's card is heard after it.
                for side in [p.attacker, 1 - p.attacker] {
                    let i = usize::from(side);
                    if !announced[i] {
                        if let Some(card) = &p.cards[i] {
                            announced[i] = true;
                            let ai = state.sides[i].controller == SideController::Ai;
                            let bonus = state.galaxy.economy.cards.get(card).map(|c| &c.bonus);
                            if let (true, Some(bonus)) = (ai || self.speaks_for(state, side), bonus)
                            {
                                out.push(line(&code(side), &format!("bonus_played_{bonus}_us")));
                            }
                        }
                    }
                    if side == p.attacker && !self.card_picked[i] {
                        break;
                    }
                }
                if let Some((_, a)) = self.voice_seen.pending.as_mut() {
                    *a = announced;
                }
            }
            None => self.voice_seen.pending = None,
        }

        // A screen entered (a purchase tab and a card pick side count as their own).
        let tab = (ui.screen == GcScreen::Purchase).then_some(ui.purchase_tab);
        let pick = (ui.screen == GcScreen::CardPick).then_some(ui.card_pick_side);
        let prev = self.voice_seen.screen;
        let mut stop = false;
        if prev != Some(ui.screen) || tab != self.voice_seen.tab || pick != self.voice_seen.pick {
            match ui.screen {
                // The body view is the fleet screen's own zoom: coming back is no new entry,
                // nor is Back from the summary (the same turn).
                GcScreen::GalaxyOverview
                    if prev != Some(GcScreen::BodyView)
                        && (prev, self.voice_seen.active)
                            != (Some(GcScreen::TurnSummary), state.active_side) =>
                {
                    if self.my_turn(state) {
                        out.push(line(&code(state.active_side), "fleet_select"));
                    }
                }
                GcScreen::Purchase if self.my_turn(state) => {
                    let rest = match ui.purchase_tab {
                        GcPurchaseTab::Units => Some("unit_select"),
                        GcPurchaseTab::Cards => Some("tech_select_card"),
                        GcPurchaseTab::Fleet => None,
                    };
                    out.extend(rest.map(|r| line(&code(state.active_side), r)));
                }
                GcScreen::CardPick => {
                    let side = ui.card_pick_side.min(1);
                    let has_cards = state.sides[usize::from(side)]
                        .cards
                        .iter()
                        .any(Option::is_some);
                    if has_cards
                        && !self.card_picked[usize::from(side)]
                        && state.pending.is_some()
                        && self.speaks_for(state, side)
                    {
                        out.push(line(&code(side), "bonus_select_play"));
                    }
                }
                GcScreen::BattleResult => {
                    if let Some(l) = self.result_line(state) {
                        out.push(l);
                    }
                }
                GcScreen::CampaignEnd => stop = true,
                _ => {}
            }
        }
        self.voice_seen.screen = Some(ui.screen);
        self.voice_seen.tab = tab;
        self.voice_seen.pick = pick;
        self.voice_seen.active = state.active_side;
        self.voice.extend(out.into_iter().map(GcVoice::Say));
        if stop {
            self.voice.push(GcVoice::Stop);
        }
    }

    /// The result line, from the listener's side: the attacker's when this machine speaks
    /// for it, else the defender's. The original's rule for its one human: won as attacker
    /// `won`; lost as attacker `fleet_lost_us` (a ground battle too); won as defender
    /// `defended`; lost as defender `lost`.
    fn result_line(&self, state: &GcState) -> Option<String> {
        let res = self.last_result.as_ref()?;
        let att = self.voice_seen.attacker?.min(1);
        let me = [att, 1 - att]
            .into_iter()
            .find(|&s| self.speaks_for(state, s))?;
        let space = res.kind == BattleKind::Space;
        let planet = PLANETS.contains(&res.body.as_str());
        let ground = |what: &str| planet.then(|| format!("planet_{what}_{}_us", res.body));
        let rest = match (res.winner == me, me == att, space) {
            (true, true, true) => Some("fleet_won_us".to_owned()),
            (true, true, false) => ground("won"),
            (true, false, true) => Some("fleet_defended_us".to_owned()),
            (true, false, false) => ground("defended"),
            (false, true, _) => Some("fleet_lost_us".to_owned()),
            (false, false, true) => Some("fleet_lost_us".to_owned()),
            (false, false, false) => ground("lost"),
        }?;
        Some(line(&state.sides[usize::from(me)].code, &rest))
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::gc_voice_player::GcVoicePlayer;
    use super::super::tests::{test_galaxy_def, test_installed_maps};
    use super::*;

    /// The galaxy bank, when this checkout has it baked.
    fn gal_bank() -> Option<game::sounds::SoundLib> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets_baked/bf2_gal1");
        game::sounds::SoundLib::load(&dir)
    }

    /// One shell frame's worth: a command (if any), then what the screens show.
    fn frame(
        s: &mut GcSession,
        ui: &mut GcUiState,
        dir: &Path,
        cmd: Option<GcUiCommand>,
    ) -> (Option<GcCommandResult>, Vec<String>) {
        let r = cmd.map(|c| s.handle_command(c, ui, dir, "Pilot"));
        s.observe_voice(ui);
        let names = s
            .take_voice()
            .into_iter()
            .map(|v| match v {
                GcVoice::Say(n) => n,
                GcVoice::Stop => "<stop>".into(),
            })
            .collect();
        (r, names)
    }

    #[test]
    fn one_gc_turn_asks_for_the_advisor_lines_in_order_and_each_is_in_the_galaxy_bank() {
        let tmp = std::env::temp_dir().join(format!("openbf_gc_voice_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = saves_dir(&tmp, "Pilot");
        let mut s = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        let mut heard = Vec::new();
        let mut go = |s: &mut GcSession, ui: &mut GcUiState, cmd: Option<GcUiCommand>| {
            let (r, names) = frame(s, ui, &dir, cmd);
            heard.push(names);
            r
        };
        let start = GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        };
        go(&mut s, &mut ui, Some(start));
        // Nothing new: nothing asked.
        go(&mut s, &mut ui, None);
        go(&mut s, &mut ui, Some(GcUiCommand::SelectBody("tat".into())));
        // The shop opens on its Units tab, then the cards.
        ui.return_screen = GcScreen::GalaxyOverview;
        ui.set_screen(GcScreen::Purchase);
        ui.purchase_tab = GcPurchaseTab::Units;
        go(&mut s, &mut ui, Some(GcUiCommand::OpenPurchase));
        go(
            &mut s,
            &mut ui,
            Some(GcUiCommand::BuyUnit {
                unit_id: "sniper".into(),
            }),
        );
        ui.purchase_tab = GcPurchaseTab::Cards;
        go(&mut s, &mut ui, None);
        for _ in 0..3 {
            go(
                &mut s,
                &mut ui,
                Some(GcUiCommand::BuyCard {
                    card_id: "adrenaline".into(),
                }),
            );
        }
        ui.screen = GcScreen::GalaxyOverview;
        go(&mut s, &mut ui, None);
        // A move nowhere is refused; the attack on Tatooine queues a space battle.
        go(
            &mut s,
            &mut ui,
            Some(GcUiCommand::MoveFleet {
                to_body: "nab".into(),
                land_site: None,
            }),
        );
        let attack = GcUiCommand::MoveFleet {
            to_body: "tat".into(),
            land_site: Some("bf2.tat2".into()),
        };
        go(&mut s, &mut ui, Some(attack));
        assert_eq!(ui.screen, GcScreen::CardPick);
        let pick = GcUiCommand::PickCard {
            side: 0,
            card_id: Some("adrenaline".into()),
        };
        assert_eq!(
            go(&mut s, &mut ui, Some(pick)),
            Some(GcCommandResult::LaunchBattle)
        );
        s.apply_battle_outcome(0, &mut ui, &dir).expect("outcome");
        go(&mut s, &mut ui, None);
        assert_eq!(ui.screen, GcScreen::BattleResult);
        // Read: the landing that follows the won space battle is announced.
        go(&mut s, &mut ui, Some(GcUiCommand::ContinueAfterResult));
        assert_eq!(ui.screen, GcScreen::CardPick);
        let _ = std::fs::remove_dir_all(&tmp);

        let want: Vec<Vec<&str>> = vec![
            vec!["mtg_rep_fleet_select"],
            vec![],
            vec!["mtg_rep_planet_name_tat"],
            vec!["mtg_rep_unit_select"],
            vec!["mtg_rep_unit_bought_sniper_us"],
            vec!["mtg_rep_tech_select_card"],
            vec!["mtg_rep_bonus_bought_energy_boost_us"],
            vec!["mtg_rep_bonus_bought_energy_boost_us"],
            vec!["mtg_rep_bonus_broke_us"],
            vec!["mtg_rep_fleet_select"],
            vec!["mtg_rep_fleet_cannot_move_us"],
            vec!["mtg_rep_fleet_attacking_us", "mtg_rep_bonus_select_play"],
            vec!["mtg_rep_bonus_played_energy_boost_us"],
            vec!["mtg_rep_fleet_won_us"],
            vec![
                "mtg_rep_planet_attacking_tat_us",
                "mtg_rep_bonus_select_play",
            ],
        ];
        assert_eq!(heard, want);
        assert!(!heard.iter().flatten().any(|n| n.ends_with("_them")));

        // Every line resolves to a take in the baked galaxy bank, through the player's own
        // lookup, at the Dialogue level; with Dialogue off none plays.
        let Some(lib) = gal_bank() else {
            eprintln!("skipped bank check: bf2_gal1 not baked");
            return;
        };
        let mut player = GcVoicePlayer::new(Some(lib));
        let mut log = String::from("name,take,secs,gain\n");
        for name in heard.iter().flatten() {
            let (path, gain, secs) = player
                .take_for(name, 1.0, 1.0)
                .unwrap_or_else(|| panic!("{name} is not in bf2_gal1"));
            assert!(gain > 0.001 && secs > 0.5, "{name} gain {gain} secs {secs}");
            log.push_str(&format!("{name},{},{secs:.2},{gain:.3}\n", path.display()));
            assert!(
                player.take_for(name, 1.0, 0.0).is_none(),
                "{name} plays with Dialogue off"
            );
        }
        if let Ok(path) = std::env::var("OPENBF_GC_VOICE_LOG") {
            std::fs::write(&path, log).expect("voice log");
        }
    }

    #[test]
    fn the_ai_attack_is_heard_from_the_defenders_side() {
        let tmp = std::env::temp_dir().join(format!("openbf_gc_voice_ai_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = saves_dir(&tmp, "Pilot");
        let mut s = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        let start = GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        };
        frame(&mut s, &mut ui, &dir, Some(start));
        // Side 1 (the AI) attacks Naboo and wins; side 0 is the only listener.
        let state = s.state.as_mut().unwrap();
        state.active_side = 1;
        apply(
            state,
            GcAction::Move {
                from: "tat".into(),
                to: "nab".into(),
                land: Some("bf2.nab2".into()),
            },
        )
        .expect("AI move");
        let (_, queued) = frame(&mut s, &mut ui, &dir, None);
        assert!(
            queued.is_empty(),
            "the defender has no attacking line: {queued:?}"
        );
        s.card_picked = [true, true];
        s.apply_battle_outcome(1, &mut ui, &dir).expect("outcome");
        let (_, result) = frame(&mut s, &mut ui, &dir, None);
        assert_eq!(result, vec!["mtg_rep_fleet_lost_us"]);
        // The campaign's end stops the voice.
        ui.set_screen(GcScreen::CampaignEnd);
        assert_eq!(frame(&mut s, &mut ui, &dir, None).1, vec!["<stop>"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Back from the turn summary is the same turn: the fleet line is not asked again.
    #[test]
    fn back_from_the_turn_summary_asks_no_fleet_line() {
        let tmp = std::env::temp_dir().join(format!("openbf_gc_voice_sum_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = saves_dir(&tmp, "Pilot");
        let mut s = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        let start = GcUiCommand::StartScenario {
            scenario_id: "cw_rep".into(),
            difficulty: 2,
        };
        assert_eq!(
            frame(&mut s, &mut ui, &dir, Some(start)).1,
            vec!["mtg_rep_fleet_select"]
        );
        ui.set_screen(GcScreen::TurnSummary);
        assert!(frame(&mut s, &mut ui, &dir, None).1.is_empty());
        ui.set_screen(GcScreen::GalaxyOverview);
        assert!(frame(&mut s, &mut ui, &dir, None).1.is_empty());
        // Another way in still asks for it.
        ui.set_screen(GcScreen::Purchase);
        frame(&mut s, &mut ui, &dir, None);
        ui.set_screen(GcScreen::GalaxyOverview);
        assert_eq!(
            frame(&mut s, &mut ui, &dir, None).1,
            vec!["mtg_rep_fleet_select"]
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The shell's player starts the asked lines one after another through the audio
    /// device, a new request cuts them, and the Dialogue slider at 0 starts none.
    #[test]
    fn the_shell_player_starts_the_lines_in_turn_and_a_new_request_cuts_them() {
        let (Some(lib), Some(mut audio)) = (gal_bank(), audio::Audio::new()) else {
            eprintln!("skipped: bf2_gal1 not baked or no audio device");
            return;
        };
        // Quiet: the run is a check, not a listen.
        let dialogue = 0.05;
        let mut p = GcVoicePlayer::new(Some(lib));
        let say = |n: &str| GcVoice::Say(n.to_owned());
        p.ask(vec![
            say("mtg_rep_fleet_select"),
            say("mtg_rep_planet_name_tat"),
        ]);
        let mut log = String::new();
        let mut t = 0.0f32;
        let dt = 1.0 / 60.0;
        while t < 6.0 && p.started.len() < 2 {
            p.step(Some(&mut audio), dt, 1.0, dialogue);
            if let Some((n, path)) = p.started.last() {
                if !log.contains(n.as_str()) {
                    log.push_str(&format!("{t:.2},{n},{}\n", path.display()));
                }
            }
            t += dt;
        }
        let names: Vec<&str> = p.started.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["mtg_rep_fleet_select", "mtg_rep_planet_name_tat"]);
        // The second waited for the first (about 1.2-1.4 s long).
        assert!(t > 0.9, "the second line started at {t}");
        // A new request cuts the line playing and starts at once.
        p.ask(vec![say("mtg_rep_unit_select")]);
        p.step(Some(&mut audio), dt, 1.0, dialogue);
        assert_eq!(
            p.started.last().map(|(n, _)| n.as_str()),
            Some("mtg_rep_unit_select")
        );
        log.push_str(&format!("{:.2},mtg_rep_unit_select (cut in)\n", t + dt));
        // Dialogue off: nothing starts.
        let before = p.started.len();
        p.ask(vec![say("mtg_rep_tech_select_card")]);
        p.step(Some(&mut audio), dt, 1.0, 0.0);
        assert_eq!(p.started.len(), before);
        p.stop();
        if let Ok(path) = std::env::var("OPENBF_GC_VOICE_LOG") {
            std::fs::write(format!("{path}.started"), log).expect("start log");
        }
    }
}
