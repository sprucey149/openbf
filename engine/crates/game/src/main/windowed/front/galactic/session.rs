//! Session setup, persistence, battle outcome, and UI synchronization for Galactic Conquest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use galactic::{
    apply_mod_content, apply_outcome, can_build_fleet, can_buy_card, can_buy_unit, fleet_cost,
    list_saves, load_galaxy_def, missing_era_mod, missing_mods, move_actions, next_battle,
    read_save, scene_positions, write_save, BattleKind, GcAction, GcBattle, GcOutcome, GcSetupKind,
    GcState, ModStamp, SideController, SiteOwner,
};
use game::netplay::gc::{commander_seat, GcLanPhase, GcLogTally};
use manifest::galactic::{BodyKind, GalaxyDef, GalaxyLayer, MapRef, SiteRole};
use ui::shell_ps2::galactic::{
    GcBodySummary, GcCardChoice, GcEndSummary, GcResultPanel, GcResultSummary, GcSaveSummary,
    GcScreen, GcShopItem, GcSiteSummary, GcUiState,
};

use super::super::stall::{self, Part};
use super::seats::{seat_side, side_commander};
use super::{
    active_mod_stamps_runtime, autosave_id, card_display_name, era_display_name, gather_mod_inputs,
    installed_maps_in, is_lan_state, load_overlays_from_data_dir, map_source_label,
    overlay_era_inputs, planet_text, scenarios, side_display_name, site_display_name,
    site_is_listed, unit_display_name, victory_goal_label, victory_movie_name, GcDriver, GcSession,
    LanView, ModInputs,
};

impl GcSession {
    /// Load `galactic/galaxy.ron`, merge active mod overlays/maps/custom eras, and scan
    /// installed maps from `assets_dir`.
    pub(in crate::windowed) fn load_from_assets(
        assets_dir: &Path,
        splitscreen: bool,
    ) -> Result<Self, String> {
        Self::load_from_assets_with_data_dir(assets_dir, &game::profile::data_dir(), splitscreen)
    }

    /// Load `galactic/galaxy.ron` with an explicit `data_dir` for mod & user overlays.
    pub(in crate::windowed) fn load_from_assets_with_data_dir(
        assets_dir: &Path,
        data_dir: &Path,
        splitscreen: bool,
    ) -> Result<Self, String> {
        let base_def = load_galaxy_def(&assets_dir.join("galactic/galaxy.ron"))?;
        let installed_maps = installed_maps_in(assets_dir);
        let mounted = game::mods_runtime::active_mods();
        // Mod frontier bodies link to their nearest neighbours by these positions.
        let positions = scene_positions(&assets_dir.join("bf2_gal1")).unwrap_or_else(|e| {
            eprintln!("galactic: no scene positions for mod frontier links: {e}");
            BTreeMap::new()
        });
        let mut session = Self::from_def_and_mods(
            base_def,
            data_dir,
            installed_maps,
            &mounted,
            &positions,
            splitscreen,
        );
        session.assets_dir = assets_dir.to_path_buf();
        session.scenario_titles = scenarios::titles_from_assets(&session.def, assets_dir);
        Ok(session)
    }

    /// Merge overlays, mod maps, and custom eras from `data_dir` and `mounted` into `base_def`.
    pub(in crate::windowed) fn from_def_and_mods(
        base_def: GalaxyDef,
        data_dir: &Path,
        installed_maps: BTreeSet<MapRef>,
        mounted: &[game::mods_runtime::MountedMod],
        scene_positions: &BTreeMap<String, [f32; 3]>,
        splitscreen: bool,
    ) -> Self {
        let tagged = load_overlays_from_data_dir(data_dir, mounted, &base_def);
        let ModInputs {
            maps: mod_maps,
            eras: mod_eras,
            era_mod_map,
            era_display_names,
        } = gather_mod_inputs(mounted, overlay_era_inputs(&tagged));
        let overlays: Vec<GalaxyLayer> = tagged.into_iter().map(|(_, l)| l).collect();

        let def = if overlays.is_empty() && mod_maps.is_empty() && mod_eras.is_empty() {
            base_def
        } else {
            match apply_mod_content(&base_def, &overlays, &mod_maps, &mod_eras, scene_positions) {
                Ok((merged, warnings)) => {
                    for w in warnings {
                        eprintln!("galactic mod warning: {w}");
                    }
                    merged
                }
                Err(e) => {
                    eprintln!("galactic mod merge failed, falling back to base galaxy: {e}");
                    base_def
                }
            }
        };

        let active_mod_ids: BTreeSet<String> = mounted.iter().map(|m| m.mod_id.clone()).collect();
        let active_mod_stamps: Vec<ModStamp> = mounted
            .iter()
            .map(|m| ModStamp {
                id: m.mod_id.clone(),
                version: m.source_fingerprint.clone(),
            })
            .collect();
        let mut session = Self::new_with_def(def, installed_maps, active_mod_ids, splitscreen);
        session.active_mod_stamps = active_mod_stamps;
        session.era_mod_map = era_mod_map
            .into_iter()
            .filter(|(era_id, _)| session.def.eras.contains_key(era_id))
            .collect();
        session.era_display_names = era_display_names;
        session
    }

    /// Construct a session directly from an in-memory `GalaxyDef` (used by tests and `load_from_assets`).
    pub(in crate::windowed) fn new_with_def(
        def: GalaxyDef,
        installed_maps: BTreeSet<MapRef>,
        active_mod_ids: BTreeSet<String>,
        splitscreen: bool,
    ) -> Self {
        let seed_counter = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| (d.as_nanos() as u64) | 1);
        Self {
            def,
            assets_dir: PathBuf::new(),
            installed_maps,
            active_mod_ids,
            active_mod_stamps: active_mod_stamps_runtime(),
            era_mod_map: BTreeMap::new(),
            era_display_names: BTreeMap::new(),
            scenario_titles: BTreeMap::new(),
            state: None,
            save_id: None,
            last_result: None,
            selected_fleet_body: None,
            fleet_pick: None,
            splitscreen,
            read_only_reason: None,
            victory_movie_queued: false,
            card_picked: [false, false],
            cached_saves: Vec::new(),
            seed_counter,
            driver: GcDriver::Local,
            voice: Vec::new(),
            voice_seen: Default::default(),
            show_ai_turns: false,
            replay: None,
        }
    }

    /// Returns the victory cutscene asset name (`gcwin<side>1`) once when the active campaign
    /// has a decided winner, marking it as checked so it is never queued twice.
    pub(in crate::windowed) fn take_victory_movie(&mut self) -> Option<String> {
        if self.victory_movie_queued {
            return None;
        }
        let state = self.state.as_ref()?;
        let winner = state.winner?;
        self.victory_movie_queued = true;
        let side_code = state.galaxy.era.sides.get(winner as usize)?;
        Some(victory_movie_name(side_code))
    }

    fn era_label(&self, era_id: &str) -> String {
        self.era_display_names
            .get(era_id)
            .cloned()
            .unwrap_or_else(|| era_display_name(era_id))
    }

    /// Next launchable battle from `state.pending`, if any.
    pub(in crate::windowed) fn next_battle(&self) -> Option<GcBattle> {
        self.state.as_ref().and_then(next_battle)
    }

    /// The side a battle left early counts as lost for: the side of the seat that chose Quit
    /// (`quitter`, its party seat number), else the only human side, else `fallback_team0_side`.
    pub(in crate::windowed) fn human_side_for_quit(
        &self,
        quitter: Option<u8>,
        fallback_team0_side: u8,
    ) -> u8 {
        let Some(state) = &self.state else {
            return fallback_team0_side;
        };
        if let Some(side) = quitter.and_then(|seat| seat_side(state, seat)) {
            return side;
        }
        let s0_human = matches!(state.sides[0].controller, SideController::Local(_));
        let s1_human = matches!(state.sides[1].controller, SideController::Local(_));
        match (s0_human, s1_human) {
            (true, false) => 0,
            (false, true) => 1,
            _ => fallback_team0_side,
        }
    }

    /// Refresh the cached list of `.gcs` saves from `save_dir`.
    pub(in crate::windowed) fn refresh_saves(&mut self, save_dir: &Path) {
        stall::timed(Part::SaveList, || self.read_save_list(save_dir));
        stall::note_saves(self.cached_saves.len());
    }

    fn read_save_list(&mut self, save_dir: &Path) {
        let paths = list_saves(save_dir).unwrap_or_default();
        let mut summaries = Vec::with_capacity(paths.len());
        for path in paths {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(state) = read_save(&path) else {
                continue;
            };
            let scenario = match &state.setup.kind {
                GcSetupKind::Scenario(id) => id.clone(),
                GcSetupKind::Custom(_) => "Custom".into(),
            };
            let missing = missing_mods(&state, &self.active_mod_ids);
            let read_only = missing_era_mod(&state, &self.active_mod_ids).is_some();
            summaries.push(GcSaveSummary {
                id: stem.to_owned(),
                name: stem.to_owned(),
                scenario,
                era: era_display_name(&state.galaxy.era_id),
                turn: state.turn,
                splitscreen: state.setup.splitscreen,
                lan: is_lan_state(&state),
                missing_mods: missing,
                read_only,
            });
        }
        self.cached_saves = summaries;
    }

    /// Autosave current state to `save_dir` if writable.
    pub(in crate::windowed) fn autosave(&mut self, save_dir: &Path) {
        if self.read_only_reason.is_some() {
            return;
        }
        let Some(state) = &self.state else {
            return;
        };
        let path = save_dir.join(format!("{}.gcs", autosave_id(state)));
        if let Err(e) = stall::timed(Part::SaveWrite, || write_save(&path, state)) {
            eprintln!("galactic autosave failed ({}): {e}", path.display());
        }
    }

    /// Leaving for the shell: a won campaign is over, so its autosave is
    /// removed (the end screen clears the campaign, main.f3); any other
    /// campaign is autosaved.
    pub(super) fn autosave_or_clear(&mut self, save_dir: &Path) {
        let Some(state) = self.state.as_ref().filter(|s| s.winner.is_some()) else {
            return self.autosave(save_dir);
        };
        if self.read_only_reason.is_some() {
            return;
        }
        let id = autosave_id(state);
        let _ = std::fs::remove_file(save_dir.join(format!("{id}.gcs")));
        if self.save_id.as_deref() == Some(id.as_str()) {
            self.save_id = None;
        }
    }

    /// Apply a completed battle's outcome, autosave, and advance the UI to `BattleResult` or `CampaignEnd`.
    pub(in crate::windowed) fn apply_battle_outcome(
        &mut self,
        winner_side: u8,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> Result<(), String> {
        let Some(state) = self.state.as_mut() else {
            return Err("no active galactic conquest state".into());
        };
        // The result line needs the battle's attacker, which the outcome clears.
        if let Some(p) = &state.pending {
            self.voice_seen.attacker = Some(p.attacker);
        }
        let result = apply_outcome(
            state,
            GcOutcome {
                winner: winner_side,
            },
        )?;
        let campaign_over = result.campaign_winner.is_some();
        self.last_result = Some(result);
        self.card_picked = [false, false];
        self.lan_note_result();
        self.ensure_selected_fleet();
        self.autosave(save_dir);
        if campaign_over {
            ui.set_screen(GcScreen::CampaignEnd);
        } else {
            ui.set_screen(GcScreen::BattleResult);
        }
        self.sync_ui(ui);
        Ok(())
    }

    /// Populate all display fields of `ui` from the current `GcSession` state.
    pub(in crate::windowed) fn sync_ui(&self, ui: &mut GcUiState) {
        let scenarios =
            scenarios::scenario_options(&self.def, &self.scenario_titles, &self.era_display_names);
        if !scenarios.is_empty() {
            ui.scenarios = scenarios;
        }

        // Custom eras list in deterministic BTreeMap key order.
        let era_names: Vec<String> = self.def.eras.keys().map(|id| self.era_label(id)).collect();
        if !era_names.is_empty() {
            ui.custom.eras = era_names;
            if ui.custom.era_index >= ui.custom.eras.len() {
                ui.custom.era_index = 0;
            }
        }

        ui.saves = self.cached_saves.clone();

        let Some(state) = &self.state else {
            return;
        };

        let active = state.active_side;
        let enemy = 1 - active;
        let side_label = |code: &str| {
            state
                .galaxy
                .era
                .side_defs
                .get(code)
                .map(|d| d.name_key.as_str())
                .filter(|k| !k.is_empty() && !k.starts_with("common."))
                .map(str::to_owned)
                .unwrap_or_else(|| side_display_name(code))
        };
        let side_names = [
            side_label(&state.galaxy.era.sides[0]),
            side_label(&state.galaxy.era.sides[1]),
        ];

        let side_codes = [
            state.galaxy.era.sides[0].to_ascii_lowercase(),
            state.galaxy.era.sides[1].to_ascii_lowercase(),
        ];

        ui.active_side = active;
        ui.side_names = side_names.clone();
        ui.side_codes = side_codes.clone();
        ui.active_side_name = side_names[active as usize].clone();
        ui.active_side_code = side_codes[active as usize].clone();
        ui.commander = self
            .splitscreen
            .then(|| side_commander(state, active))
            .flatten()
            .map(|seat| {
                ui.seats
                    .iter()
                    .find(|s| s.seat == seat)
                    .map_or_else(|| format!("Player {}", seat + 1), |s| s.name.clone())
            });
        ui.era_name = self.era_label(&state.galaxy.era_id);
        ui.credits = state.sides[active as usize].credits;
        ui.turn = state.turn;
        ui.victory_goal = victory_goal_label(state.setup.victory);
        ui.fleet_count = state.fleet_count(active) as usize;
        ui.selected_fleet_body = self.picked_fleet().map(str::to_owned);
        ui.fleet_cost = fleet_cost(state, active);
        ui.held_cards = state.sides[active as usize].cards.clone();

        // With a fleet picked, only its own moves count: the Move prompt and
        // the ghost show where that fleet can go.
        let mut legal_moves = move_actions(state);
        if let Some(p) = self.picked_fleet() {
            legal_moves.retain(|m| !matches!(m, GcAction::Move { from, .. } if from != p));
        }

        let texts = planet_text::texts(&self.assets_dir, &self.active_mod_ids);
        let mut bodies = Vec::with_capacity(state.galaxy.bodies.len());
        for (body_id, body) in &state.galaxy.bodies {
            let kind = planet_text::kind_label(body.kind).to_owned();
            let held_by = if state.side_holds_body(body_id, 0) {
                Some(0)
            } else if state.side_holds_body(body_id, 1) {
                Some(1)
            } else {
                None
            };

            let owner_label = if body.kind == BodyKind::Star {
                "Deep Space".to_owned()
            } else if let Some(s) = held_by {
                side_names[s as usize].clone()
            } else if state.side_owns_any_site_on(body_id, 0)
                && state.side_owns_any_site_on(body_id, 1)
            {
                "Contested".to_owned()
            } else {
                "Neutral".to_owned()
            };

            let can_move_here = legal_moves
                .iter()
                .any(|m| matches!(m, GcAction::Move { to, land: None, .. } if to == body_id));

            // Short of credits the build is still offered: pressing it hears the advisor
            // say so, as on the original's fleet screen.
            let can_build_here = match can_build_fleet(state, active, body_id) {
                Ok(_) => true,
                Err(e) => e.starts_with("not enough credits"),
            };
            let neighbors = state
                .galaxy
                .neighbours(body_id)
                .into_iter()
                .map(str::to_owned)
                .collect();

            let mut sites = Vec::new();
            for (site_id, site) in &body.sites {
                if !site_is_listed(site) {
                    continue;
                }
                let st = state.sites.get(site_id);
                let dormant = st.is_some_and(|s| s.dormant);
                let out_of_play = st.is_some_and(|s| s.owner == SiteOwner::OutOfPlay);
                let owner_side = match st.map(|s| s.owner) {
                    Some(SiteOwner::Side(s)) => Some(s),
                    _ => None,
                };
                let site_owner_label = if dormant {
                    "Dormant".to_owned()
                } else if out_of_play {
                    "Destroyed".to_owned()
                } else if let Some(s) = owner_side {
                    side_names[s as usize].clone()
                } else {
                    "Neutral".to_owned()
                };

                let sv = state.galaxy.site_values(site_id);
                let links = state.galaxy.site_links(body_id, site_id);

                let can_land = legal_moves.iter().any(|m| {
                    matches!(m, GcAction::Land { body: b, site: s } if b == body_id && s == site_id)
                });
                let can_push_from = legal_moves.iter().find_map(|m| match m {
                    GcAction::Push { from_site, to_site } if to_site == site_id => {
                        Some(from_site.clone())
                    }
                    _ => None,
                });
                let can_move_attack = legal_moves.iter().any(|m| {
                    matches!(m, GcAction::Move { to, land: Some(s), .. } if to == body_id && s == site_id)
                });

                sites.push(GcSiteSummary {
                    id: site_id.clone(),
                    map_key: game::gc_battle::catalog_key_for_map(&self.assets_dir, &site.map),
                    name: site_display_name(&body.name, site_id, &site.map),
                    source_label: map_source_label(&site.map),
                    role: match site.role {
                        SiteRole::Ground => "Ground".into(),
                        SiteRole::Orbital => "Orbital".into(),
                        SiteRole::Space => "Space".into(),
                    },
                    owner_label: site_owner_label,
                    owner_side,
                    dormant,
                    out_of_play,
                    is_base: state.galaxy.is_base_site(site_id),
                    victory_credits: sv.victory,
                    defeat_credits: sv.defeat,
                    turn_income: sv.turn,
                    links,
                    can_attack: can_land || can_move_attack || can_push_from.is_some(),
                    can_land,
                    can_push_from,
                });
            }

            bodies.push(GcBodySummary {
                id: body_id.clone(),
                name: body.name.clone(),
                kind,
                owner_label,
                owner_side: held_by,
                held_by,
                has_own_fleet: state.has_fleet(body_id, active),
                has_enemy_fleet: state.has_fleet(body_id, enemy),
                can_move_here,
                can_build_fleet: can_build_here,
                neighbors,
                sites,
                description: planet_text::description(&texts, body_id),
            });
        }

        ui.bodies = bodies;
        if ui.selected_body >= ui.bodies.len() {
            ui.selected_body = 0;
        }
        let site_len = ui.current_body().map_or(0, |b| b.sites.len());
        if ui.selected_site >= site_len {
            ui.selected_site = 0;
        }
        ui.can_build_fleet_here = ui.current_body().is_some_and(|b| b.can_build_fleet);

        // Shop units
        ui.shop_units = state
            .galaxy
            .economy
            .units
            .iter()
            .map(|(unit_id, &cost)| {
                let owned = state.sides[active as usize].owned_units.contains(unit_id);
                let affordable = can_buy_unit(state, active, unit_id).is_ok();
                GcShopItem {
                    id: unit_id.clone(),
                    name: unit_display_name(unit_id),
                    description: if owned {
                        "Unlocked for all battles.".into()
                    } else {
                        format!(
                            "Unlock {} class for {}.",
                            unit_display_name(unit_id),
                            ui::shell_ps2::galactic::gc_credits(cost)
                        )
                    },
                    cost,
                    owned,
                    affordable,
                }
            })
            .collect();
        ui::shell_ps2::galactic::sort_units(&mut ui.shop_units);

        // Shop cards (sorted by Card::order then id)
        let mut cards: Vec<(&String, &manifest::galactic::Card)> = state
            .galaxy
            .economy
            .cards
            .iter()
            .filter(|(_, c)| galactic::card_on_sale(c))
            .collect();
        cards.sort_by(|(id_a, a), (id_b, b)| a.order.cmp(&b.order).then_with(|| id_a.cmp(id_b)));
        ui.shop_cards = cards
            .into_iter()
            .map(|(card_id, card)| {
                let affordable = can_buy_card(state, active, card_id).is_ok();
                GcShopItem {
                    id: card_id.clone(),
                    name: card_display_name(card_id),
                    description: format!(
                        "Activates {} bonus for one battle.",
                        card_display_name(&card.bonus)
                    ),
                    cost: card.cost,
                    owned: false,
                    affordable,
                }
            })
            .collect();

        // Pre-battle card pick choices
        if let Some(pending) = &state.pending {
            let pick_side = self.card_pick_side(state).unwrap_or(pending.attacker);
            ui.card_pick_side = pick_side;
            let role = if pick_side == pending.attacker {
                "Attacker"
            } else {
                "Defender"
            };
            ui.card_pick_role_label = format!("{} ({})", side_names[pick_side as usize], role);
            ui.card_pick_choices = state.sides[pick_side as usize]
                .cards
                .iter()
                .enumerate()
                .filter_map(|(slot, card_opt)| {
                    let card_id = card_opt.as_ref()?;
                    let bonus = state
                        .galaxy
                        .economy
                        .cards
                        .get(card_id)
                        .map(|c| card_display_name(&c.bonus))
                        .unwrap_or_default();
                    Some(GcCardChoice {
                        id: card_id.clone(),
                        name: card_display_name(card_id),
                        description: format!("Bonus: {bonus}"),
                        slot,
                    })
                })
                .collect();
        } else {
            ui.card_pick_choices.clear();
        }

        // Post-battle result summary
        ui.battle_result = self.last_result.as_ref().map(|res| {
            let human_won = self.side_is_mine(state, res.winner);
            // The player's panel first (`ifs_freeform_result`): this
            // machine's side, else side 0 when both or neither are.
            let mine = [0u8, 1].map(|s| self.side_is_mine(state, s));
            let top = u8::from(mine[1] && !mine[0]);
            let panel = |side: u8| {
                let i = usize::from(side);
                let planets = state
                    .galaxy
                    .bodies
                    .keys()
                    .filter(|b| state.side_holds_body(b, side))
                    .count() as u32;
                GcResultPanel {
                    name: side_names[i].clone(),
                    side,
                    won: side == res.winner,
                    battle_credits: res.income.battle_credits[i],
                    planets,
                    // The turn income of every site held, as the PS2's planet credits.
                    planet_credits: res.income.site_income[i],
                    total: res.income.total(side),
                }
            };
            GcResultSummary {
                winner_label: side_names[res.winner as usize].clone(),
                winner_side: res.winner,
                human_won,
                panels: [panel(top), panel(1 - top)],
                campaign_over: res.campaign_winner.is_some(),
            }
        });

        // End-of-campaign summary
        // A guest's log is the last few battles; the host's tally counts them all.
        let tally = match &self.driver {
            GcDriver::LanPeer(p) => p.tally,
            _ => GcLogTally::of(state),
        };
        ui.campaign_end = state.winner.map(|winner| {
            let battles_fought = tally.battles;
            let battles_won = tally.wins[usize::from(winner.min(1))];
            let battle_log = state
                .log
                .iter()
                .map(|e| {
                    let kind = match e.kind {
                        BattleKind::Space => "Space",
                        BattleKind::Ground => "Ground",
                    };
                    format!(
                        "Turn {}: {} at {} - {} victory",
                        e.turn, kind, e.body, side_names[e.winner as usize]
                    )
                })
                .collect();
            GcEndSummary {
                winner_label: side_names[winner as usize].clone(),
                winner_side: winner,
                human_won: self.side_is_mine(state, winner),
                victory_reason: victory_goal_label(state.setup.victory),
                turns_played: state.turn,
                battles_fought,
                battles_won,
                battle_log,
            }
        });

        if let Some(reason) = &self.read_only_reason {
            ui.status_message = Some(reason.clone());
        }
        self.sync_lan_ui(state, ui);
    }

    /// The LAN parts of the screens: the seats on the sides screen, and whether
    /// this machine may act now or waits for someone (single player: always acts).
    fn sync_lan_ui(&self, state: &GcState, ui: &mut GcUiState) {
        let Some(lan) = self.lan_view() else {
            ui.can_act = true;
            ui.waiting_for = None;
            ui.lan_guest = false;
            return;
        };
        ui.lan_guest = lan.guest;
        if lan.phase == GcLanPhase::Sides || ui.screen == GcScreen::Sides {
            ui.seats = lan
                .seats
                .iter()
                .map(|s| ui::shell_ps2::galactic::GcSeatAssignment {
                    seat: s.slot,
                    name: s.name.clone(),
                    side: s.side,
                    // Each machine moves and readies only its own seats.
                    editable: lan.my_slots.contains(&s.slot),
                    ready: s.ready,
                })
                .collect();
        }
        let picking = state.pending.is_some();
        let side = if picking {
            ui.card_pick_side
        } else {
            state.active_side
        };
        let commander = commander_seat(lan.seats, side);
        let mine = commander.is_some_and(|c| lan.my_slots.contains(&c.slot))
            && !(picking && self.card_picked[usize::from(side.min(1))]);
        ui.can_act = mine && lan.phase == GcLanPhase::Playing && state.winner.is_none();
        ui.waiting_for = (!ui.can_act).then(|| match commander {
            Some(c) if !lan.my_slots.contains(&c.slot) => c.name.clone(),
            Some(_) => "the other side".to_owned(),
            None => "the AI".to_owned(),
        });
        // A guest on the sides screen waits for the host to start.
        if let GcDriver::LanPeer(p) = &self.driver {
            if p.phase == GcLanPhase::Sides {
                ui.waiting_for = Some(p.host_name.clone());
            }
        }
    }

    /// The seats and phase of a LAN campaign, `None` in single player.
    pub(super) fn lan_view(&self) -> Option<LanView<'_>> {
        match &self.driver {
            GcDriver::Local => None,
            GcDriver::LanHost(h) => Some(LanView {
                seats: h.auth.seats(),
                my_slots: h
                    .auth
                    .seats()
                    .iter()
                    .filter(|s| s.machine == 0)
                    .map(|s| s.slot)
                    .collect(),
                phase: h.phase,
                guest: false,
            }),
            GcDriver::LanPeer(p) => Some(LanView {
                seats: &p.seats,
                my_slots: p.my_slots.clone(),
                phase: p.phase,
                guest: true,
            }),
        }
    }

    /// A side some player on this machine is on (single player: a side local seats command).
    pub(super) fn side_is_mine(&self, state: &GcState, side: u8) -> bool {
        match self.lan_view() {
            None => matches!(
                state.sides[usize::from(side.min(1))].controller,
                SideController::Local(_)
            ),
            Some(lan) => lan
                .seats
                .iter()
                .any(|s| s.side == side && lan.my_slots.contains(&s.slot)),
        }
    }

    /// The side the card pick screen shows: this machine's own unpicked side
    /// first (LAN: both commanders pick at once), else the next human side to
    /// pick, attacker first.
    fn card_pick_side(&self, state: &GcState) -> Option<u8> {
        let pending = state.pending.as_ref()?;
        let order = [pending.attacker, 1 - pending.attacker];
        let unpicked_human = |s: u8| {
            !self.card_picked[usize::from(s)]
                && state.sides[usize::from(s)].controller != SideController::Ai
        };
        if let Some(lan) = self.lan_view() {
            let mine = order.into_iter().find(|&s| {
                unpicked_human(s)
                    && commander_seat(lan.seats, s).is_some_and(|c| lan.my_slots.contains(&c.slot))
            });
            if mine.is_some() {
                return mine;
            }
        }
        order.into_iter().find(|&s| unpicked_human(s))
    }

    /// Whether this is a LAN campaign, and this machine its host or a guest.
    pub(in crate::windowed) fn is_lan(&self) -> bool {
        !matches!(self.driver, GcDriver::Local)
    }

    pub(in crate::windowed) fn is_lan_host(&self) -> bool {
        matches!(self.driver, GcDriver::LanHost(_))
    }

    pub(in crate::windowed) fn is_lan_peer(&self) -> bool {
        matches!(self.driver, GcDriver::LanPeer(_))
    }
}
