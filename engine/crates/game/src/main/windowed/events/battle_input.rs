//! Per-frame battle input sampling, splitscreen/VR pad routing, and pause menu stepping.

use super::{apply_pause_action, autopilot_pad, App, PadState};

pub(super) struct BattleInputArgs {
    pub dt: f32,
    pub edges: u32,
    pub icons: ui::input_icons::Icons,
    pub binding_menu: bool,
    pub menu: Option<ui::menu::MenuModel>,
    pub view_away: Vec<bool>,
    pub lan_menu_cell: Option<game::split_layout::Cell>,
    pub menu_driver: Option<usize>,
    pub menu_owner: Option<usize>,
    pub native_pause: bool,
    pub popup_up: bool,
    pub split_keyboard: bool,
    pub split_on: bool,
}

pub(super) struct BattleInputOut {
    pub binding_menu: bool,
    pub menu: Option<ui::menu::MenuModel>,
    pub view_away: Vec<bool>,
    pub pad: PadState,
    pub paused: bool,
}

impl App {
    pub(super) fn step_battle_input(&mut self, args: BattleInputArgs) -> BattleInputOut {
        let BattleInputArgs {
            dt,
            edges,
            icons,
            mut binding_menu,
            mut menu,
            mut view_away,
            lan_menu_cell,
            menu_driver,
            menu_owner,
            native_pause,
            popup_up,
            split_keyboard,
            split_on,
        } = args;
        let mut split_sampled = false;
        // The pointer is the keyboard player's, on their own cell and spawn pages
        // (`App::step_spawn_pointer`); with nobody on the keyboard it acts on nothing.
        if !split_on || split_keyboard {
            self.step_spawn_pointer(dt);
        }
        // OpenBF VR drives one player's view: never a split battle's.
        let ext_infantry = self.netplay.is_none()
            && !split_on
            && self
                .display_ext
                .as_ref()
                .zip(self.walk.as_ref())
                .is_some_and(|(ext, (walk, _))| ext.is_infantry(&super::xr::sim_view(walk)));
        let lan_split = split_on && self.netplay.is_some() && !self.autopilot;
        // Which branch takes this frame's pads (`split::frame_pads`): the round's end
        // comes ahead of the popups, as an offline round's end holds the game like
        // one (`round_end_held`) yet split pads still come and go under it.
        let round_over = self
            .walk
            .as_ref()
            .is_some_and(|(walk, _)| walk.sim.outcome.is_some());
        use super::split::FramePads;
        let pad = match super::split::frame_pads(self.paused, lan_split, popup_up, round_over) {
            FramePads::LanMenu => {
                // A LAN round runs on under the Game Menu (issue #194 B20): the players
                // who did not open it keep playing on their own pads; the menu's driver
                // (and the keyboard, when it drives the menu) stands still.
                self.sample_split_pads();
                split_sampled = true;
                view_away = self.away_flags();
                let driver = self
                    .pause_owner
                    .filter(|_| !self.lan_menu_by_free_keyboard());
                let keys = self.pause_keyboard_drives();
                if keys {
                    self.kbm.drop_taps();
                }
                if let Some(split) = self.split.as_mut() {
                    let keyboard = split.seats.keyboard_player();
                    for i in 0..split.pads.len() {
                        if Some(i) == driver || (keys && keyboard == Some(i)) {
                            game::pause::hold_for_resume(&mut split.inputs[i].resume_gate);
                            split.pads[i] = PadState::default();
                            if let Some(l) = split.looks.get_mut(i) {
                                *l = PadState::default();
                            }
                        }
                    }
                }
                // The first player's pad: the session makes it neutral while paused
                // (`frame_pad`), so it is taken from the seats here.
                self.split
                    .as_ref()
                    .and_then(|s| s.pads.first().copied())
                    .unwrap_or_default()
            }
            FramePads::Paused => {
                self.kbm.drop_taps();
                game::pause::hold_for_resume(&mut self.resume_gate);
                if let Some(split) = self.split.as_mut() {
                    for p in &mut split.inputs {
                        game::pause::hold_for_resume(&mut p.resume_gate);
                    }
                }
                PadState::default()
            }
            FramePads::RoundEnd => {
                // Results and the banner use menu_edges only. Continue the
                // scene with a neutral pad so the D-pad never gives orders.
                self.kbm.drop_taps();
                // Split: pads still come and go, so a player whose pad returns during
                // the stats is seated and gets their own pages (issue #194 B9).
                if split_on && !self.autopilot {
                    self.seat_split_pads();
                    view_away = self.away_flags();
                }
                PadState::default()
            }
            FramePads::Popup => {
                self.kbm.drop_taps();
                // The press that closes a popup is not also a jump:
                // whatever is still down waits for its release.
                game::pause::hold_for_resume(&mut self.resume_gate);
                PadState::default()
            }
            FramePads::Play if split_on && !self.autopilot => {
                // Each player's own pad (`split.rs`); the first one is this frame's.
                self.sample_split_pads();
                split_sampled = true;
                view_away = self.away_flags();
                if let Some(bb) = self.blackbox.as_mut() {
                    bb.stick(self.stick_sample.0, self.stick_sample.1);
                }
                self.split
                    .as_ref()
                    .map_or(PadState::default(), |s| s.pads[0])
            }
            FramePads::Play => {
                let walk = &self.walk.as_ref().expect("battle walk").0;
                let on_foot = walk.player_on_foot();
                let space = walk.space_battle();
                let pad = match self.autopilot {
                    true => autopilot_pad(self.walk.as_ref().map_or(0, |w| w.0.sim.tick)),
                    false => {
                        let controls = walk.flight_controls(self.profile.settings.flight_controls);
                        let look = if controls.is_some() {
                            1.0
                        } else {
                            walk.pad_look_for_seat(self.profile.settings.pad_look_sensitivity)
                        };
                        let pad = self.sample_pad(look, on_foot && !space);
                        if let Some(bb) = self.blackbox.as_mut() {
                            bb.stick(self.stick_sample.0, self.stick_sample.1);
                        }
                        let pad = self
                            .display_ext
                            .as_ref()
                            .filter(|_| self.netplay.is_none())
                            .map_or(pad, |ext| {
                                let walk = &self.walk.as_ref().expect("battle walk").0;
                                ext.seat_sticks(&super::xr::sim_view(walk), pad, look)
                            });
                        let pad = match controls {
                            Some(_) => self.kbm.flyer_pad(
                                self.walk
                                    .as_ref()
                                    .expect("battle walk")
                                    .0
                                    .map_flight_sticks(self.profile.settings.flight_controls, pad)
                                    .expect("flight controls selected"),
                            ),
                            None => self.kbm.pad(pad),
                        };
                        let pad = self
                            .display_ext
                            .as_ref()
                            .filter(|_| self.netplay.is_none())
                            .map_or(pad, |ext| {
                                let walk = &self.walk.as_ref().expect("battle walk").0;
                                ext.transform_pad(&super::xr::sim_view(walk), pad)
                            });
                        game::pause::resume_pad(&mut self.resume_gate, pad)
                    }
                };
                let walk = &self.walk.as_ref().expect("battle walk").0;
                if let Some(ext) = self.display_ext.as_ref().filter(|_| ext_infantry) {
                    ext.apply_sprint_latch(&super::xr::sim_view(walk), &mut self.sprint_latch, pad)
                } else {
                    walk.apply_sprint_latch(&mut self.sprint_latch, pad)
                }
            }
        };
        if !split_on && self.view_toggle.pressed(&pad) && !ext_infantry {
            let s = &mut self.profile.settings;
            s.viewpoint = s.viewpoint.toggled();
            if let Err(e) = self.profile.save() {
                eprintln!("profile autosave failed: {e:#}");
            }
        }
        // Split: each player's own viewpoint is stamped with the sim's pads.
        let pad = if split_on {
            pad
        } else if ext_infantry {
            game::viewpoint::Viewpoint::First.stamp(pad)
        } else {
            self.profile.settings.viewpoint.stamp(pad)
        };
        // The scoreboard is held on Select / View (never with the
        // seat chord) or Tab, read as the key (LAN §5b, #182).
        game::kbm::step_scoreboard(&mut self.score_hold, &self.kbm, &pad, dt);
        // Split: each player's board is held on their own pad (issue #194 B9).
        if split_on {
            self.step_split_score_holds(split_sampled, dt);
        }
        // A LAN round: the pad is neutral while paused (the sim
        // runs on), and carries a confirmed Respawn (issue #168).
        // Split: the first player's pad is neutral only when they drive the menu
        // (`lan_split` above sampled everyone else's).
        let paused_now = self.paused
            && !(lan_split
                && (self.pause_owner.is_some_and(|o| o != 0) || self.lan_menu_by_free_keyboard()));
        let pad = match self.netplay.as_mut() {
            Some(n) => n.frame_pad(pad, paused_now),
            None => pad,
        };
        let paused = self.paused;
        // Split: the Game Menu names its owner by profile name: the opener, or
        // whoever it passed to once the opener's pad is gone.
        let paused_by = self.paused_by_line(menu_owner, menu_driver);
        // Split: the Splitscreen page's rows by player name (issue #194 B22).
        let split_names = self
            .split
            .as_ref()
            .filter(|_| split_on)
            .map(|s| self.split_seat_names(&s.seats))
            .unwrap_or_default();
        // Split: the mouse is the keyboard player's; with nobody on it, or the menu
        // someone else's, its clicks and wheel do nothing there.
        let pause_pointer_ok = !split_on || split_keyboard && self.pause_keyboard_drives();
        let (walk, cube) = self.walk.as_mut().unwrap();
        // A FIRE press fires where the reticle was drawn.
        let mut pad = walk.blend.stamp(pad);
        if ext_infantry {
            pad.fire_lag = 0;
        }
        if paused && binding_menu {
            // The controls editor consumed the frame's menu input above.
        } else if paused {
            if self.netplay.is_none() && !self.audio.as_ref().is_some_and(|a| a.game_paused()) {
                if let Some(sl) = self.sounds.as_mut() {
                    sl.stop_loops();
                }
            }
            let mut model = ui::menu::MenuModel {
                class_picker_available: false,
                bindings: None,
                class_choices: self.pause_menu.class_picker_model(walk),
                // A LAN round: the opener's own slot's (issue #194).
                cheats: match self.netplay.as_mut() {
                    Some(n) => {
                        n.cheat_entries(walk, super::menu_actions::opener_slot(walk, menu_owner))
                    }
                    None => walk.sim.cheats.entries().to_vec(),
                },
                assist_intensity: walk.sim.assist_intensity,
                difficulty: game::shell_ia::ia_level(self.profile.settings.difficulty),
                effects_volume: self.profile.settings.effects_volume,
                dialogue_volume: self.profile.settings.dialogue_volume,
                fps_counter: ui::menu::FpsCounter::from_index(self.profile.settings.fps_counter),
                network_meter: self.profile.settings.network_meter,
                player_name: self.profile.name.clone(),
                player_name_editable: false,
                team_size_pct: walk.team_size_pct,
                reinforcements_pct: walk.reinforcement_pct,
                population_note: game::conquest_defaults::menu_note(
                    walk.team_size_pct,
                    walk.reinforcement_pct,
                ),
                // A guest's battle size is the host's (issue #168).
                team_size_off: walk.conquest_defaults.is_none()
                    || self.netplay.as_ref().is_some_and(|n| !n.is_host()),
                fov: walk.fov,
                base_fov_deg: game::walk::chase_fov_y().to_degrees(),
                music_volume: walk
                    .music
                    .as_ref()
                    .map_or(self.profile.settings.music_volume, |m| m.volume),
                mouse_sensitivity: self.profile.settings.mouse_sensitivity,
                pad_look_sensitivity: self.profile.settings.pad_look_sensitivity,
                rumble_strength: self.profile.settings.rumble_strength,
                rumble_on_fire: self.profile.settings.rumble_on_fire,
                career_awards_disabled: !self.profile.settings.career_awards,
                rc_flight_controls: self.profile.settings.flight_controls
                    == input::FlightControls::RcMode2,
                invert_y: self.profile.settings.invert_y,
                graphics_quality: game::graphics_tier::menu_quality(&self.profile.settings),
                graphics_left_out: game::graphics_left_out::left_out(
                    &self.profile.settings,
                    self.renderer.as_ref(),
                ),
                terrain_lod: self.profile.settings.terrain_lod,
                hard_shadows: self.profile.settings.hard_shadows,
                scene_softness: self.profile.settings.scene_softness,
                auto_quality: self.profile.settings.auto_quality,
                window_mode: self.display.shown(self.profile.settings.window_mode),
                exclusive_fullscreen: self.display.exclusive,
                input_icons_label: self.profile.settings.input_icons.label(),
                icons,
                first_person: self.profile.settings.viewpoint.is_first(),
                cursor: self.pause_menu.cursor,
                page: Some(self.pause_menu.page),
                popup: self.pause_menu.confirm,
                restart_available: self.current.is_some() || self.active_campaign.is_some(),
                texts: game::pause::texts(&self.feed),
                // Split: Respawn is the opener's own.
                respawn_label: match menu_owner.filter(|o| *o > 0) {
                    Some(o) => walk.with_local(o, |w| game::pause::respawn_label(w, &self.feed)),
                    None => game::pause::respawn_label(walk, &self.feed),
                },
                in_shell: None,
                paused_by: paused_by.clone(),
                // Issue #194: a split match's Options has the Splitscreen page.
                split: self.split.as_ref().filter(|_| split_on).map(|s| {
                    super::menu_actions::split_menu(
                        &self.profile.settings.splitscreen,
                        super::menu_actions::seated_of(&s.seats),
                    )
                }),
                split_names: split_names.clone(),
                outcome_line: walk.sim.outcome.map(|w| match w {
                    core::sim::OUTCOME_DRAW => "Time up — both teams win".to_string(),
                    _ => format!(
                        "Round over — {} wins",
                        walk.teams[usize::from(w.min(1))].faction
                    ),
                }),
                shared_rows: false,
                own_cheats: self.netplay.is_some(),
            };
            if self
                .active_gc_round
                .as_ref()
                .is_some_and(|r| r.metagame_rules)
            {
                let warn = self.feed.text_by_hash(
                    game::classdb::fnv1a_lowercase("ifs.pause.warn_quit_meta"),
                    ui::menu::WARN_QUIT_META_FALLBACK,
                );
                model = model.with_metagame_rules(Some(warn));
            }
            // Split: a player after the first sees their own settings (issue #194 B10).
            if let (Some(o), Some(s)) = (menu_owner, self.split.as_ref()) {
                let settings =
                    super::split::seat_settings(&self.profile, &self.split_profiles, &s.seats, o);
                let name = self
                    .split_profiles
                    .get(s.seats.seat_number(o))
                    .and_then(Option::as_ref)
                    .map(|p| p.name.as_str());
                super::menu_actions::opener_model(&mut model, walk, settings, name, o);
                // The view the opener plays in now, whatever their profile holds.
                if let Some(input) = s.inputs.get(o) {
                    model.first_person = input.viewpoint().is_first();
                }
            }
            const ADJUST: u32 = game::kbm::MENU_ADJUST_LEFT | game::kbm::MENU_ADJUST_RIGHT;
            const PAGE: u32 = game::kbm::MENU_L1 | game::kbm::MENU_R1;
            let adjust = edges
                | self
                    .pause_repeat
                    .step(self.prev_menu_buttons & (ADJUST | PAGE), dt);
            let page_right = match adjust & PAGE {
                game::kbm::MENU_L1 => Some(false),
                game::kbm::MENU_R1 => Some(true),
                _ => None,
            };
            // The D-pad's and arrows' presses: a step is not a Morse key.
            let input = ui::menu::MenuInput {
                up: edges & 1 != 0,
                down: edges & 2 != 0,
                left: edges & 4 != 0 && edges & game::kbm::MENU_ADJUST_LEFT == 0,
                right: edges & 8 != 0 && edges & game::kbm::MENU_ADJUST_RIGHT == 0,
                confirm: edges & 16 != 0,
                back: edges & 32 != 0,
            };
            let mut rows_input = game::pause::rows_input(
                input,
                adjust & game::kbm::MENU_ADJUST_LEFT != 0,
                adjust & game::kbm::MENU_ADJUST_RIGHT != 0,
                model.popup.is_some()
                    || model.class_choices.is_some()
                    || matches!(self.pause_menu.page, ui::menu::PausePage::Settings(_)),
            );
            let pointer = self.shell_pointer.take_frame().filter(|_| pause_pointer_ok);
            let wheel = match pause_pointer_ok {
                true => self.shell_pointer.take_wheel(),
                false => {
                    self.shell_pointer.take_wheel();
                    0.0
                }
            };
            let from = model.cursor;
            let target = if native_pause {
                // The menu's own frame: the window, or a LAN round's opener's cell.
                let menu_frame = match (lan_menu_cell, self.renderer.as_ref()) {
                    (Some(c), _) => Some(([c[0] as f32, c[1] as f32], [c[2] as f32, c[3] as f32])),
                    (None, Some(r)) => {
                        let (w, h) = r.size();
                        Some(([0.0, 0.0], [w as f32, h as f32]))
                    }
                    (None, None) => None,
                };
                // A click on a button prompt presses the button it names.
                if let (Some((point, true)), Some((at, _)), Some(view)) =
                    (pointer, menu_frame, self.hud_view.as_ref())
                {
                    use ui::hud_draw::PromptPress;
                    match view.pause_prompt_at([point[0] - at[0], point[1] - at[1]]) {
                        Some(PromptPress::Accept) => rows_input.confirm = true,
                        Some(PromptPress::Back) => rows_input.back = true,
                        _ => {}
                    }
                }
                let target = match (pointer, menu_frame) {
                    (Some((point, true)), Some((at, size))) => ui::pause_draw::target(
                        &model,
                        &self.pause_menu.animation,
                        [point[0] - at[0], point[1] - at[1]],
                        size,
                    ),
                    // A moved pointer selects the row under it.
                    (Some(([x, y], false)), Some((at, size))) => {
                        let moved = Some(([x - at[0], y - at[1]], false));
                        let anim = &self.pause_menu.animation;
                        super::front::hover::hover_menu(&mut model, anim, moved, Some(size));
                        None
                    }
                    _ => None,
                };
                if target.is_none() && wheel != 0.0 {
                    if let Some((_, size)) = menu_frame {
                        ui::pause_draw::scroll(&model, &self.pause_menu.animation, wheel, size);
                    }
                }
                self.pause_menu.animation.advance(dt);
                target
            } else {
                None
            };
            let (cursor, actions) = game::pause::navigate(
                &mut model,
                rows_input,
                target,
                page_right,
                &self.pause_menu.animation,
            );
            let click = game::pause::pause_sound(rows_input, from, cursor, &actions);
            if let (Some(c), Some(sl)) = (click, self.sounds.as_mut()) {
                sl.play_2d(self.audio.as_mut(), c.name());
            }
            // The PS2 matcher runs beside the menu on the same
            // edges (the cursor wiggle while typing is authentic).
            let on_cheats = self.pause_menu.page == ui::menu::PausePage::Cheats;
            let word_line = match self.netplay.as_mut().filter(|_| on_cheats) {
                // A LAN round: the word goes to the host (issue #168), for the
                // opener's own slot (issue #194).
                Some(n) => self.cheats.word(input).map(|w| {
                    let slot = super::menu_actions::opener_slot(walk, menu_owner);
                    n.morse_word(w, slot, walk, &mut self.cheats)
                }),
                None => on_cheats
                    .then(|| self.cheats.feed(input, &mut walk.sim))
                    .flatten(),
            };
            if let Some(line) = word_line {
                if let Some(sl) = self.sounds.as_mut() {
                    sl.rate_mul = self.cheats.sfx_rate();
                    sl.play_2d(
                        self.audio.as_mut(),
                        ui::shell_feel::MenuSound::Accept.name(),
                    );
                }
                eprintln!("{line}");
                self.feed
                    .say(line, ui::hud::message_color::YELLOW, walk.sim.tick);
            }
            self.pause_menu.cursor = cursor;
            let mut quit = false;
            for a in actions {
                if let ui::menu::MenuAction::EditBindings(device, context) = a {
                    // Split: the opener's own profile's layouts (issue #194 B10).
                    self.controls = super::split::controls_for(
                        &self.profile,
                        &self.split_profiles,
                        self.split.as_ref(),
                        menu_owner,
                        device,
                        context,
                    );
                    if self.controls.is_some() {
                        binding_menu = true;
                    } else {
                        self.feed.say(
                            super::split::NO_PROFILE_BINDINGS.to_owned(),
                            ui::hud::message_color::YELLOW,
                            walk.sim.tick,
                        );
                    }
                }
                self.restart_clicked |= a == ui::menu::MenuAction::Restart;
                if let ui::menu::MenuAction::SetWindowMode(m) = a {
                    self.display.requested = Some(m);
                }
                // Split: the opener's own player takes the action (Respawn
                // kills their soldier, not the first player's), and a per-player
                // row writes their own profile; a host row acts as the first
                // player on the host's (issue #194 B10, `menu_actions::acting_local`).
                let opener = super::menu_actions::acting_local(menu_owner, a);
                // A LAN round's cheats are the opener's own slot's (issue #194).
                let lan_opener = super::menu_actions::lan_acting_local(menu_owner, a);
                // A LAN round: a further player's Respawn is asked of their own
                // view in the walk, which the frame puts in their pad
                // (`local_seats::lan_pads`, issue #194 B20); the session's own takes the
                // first player's.
                // A further player's per-player rows write their own profile and
                // slot (`NetplaySession::opener_pause_action`).
                if self.netplay.as_mut().is_some_and(|n| {
                    n.opener_pause_action(
                        walk,
                        a,
                        lan_opener,
                        &mut self.paused,
                        &mut self.pause_menu,
                        &mut self.profile,
                        &mut self.split_profiles,
                        self.split.as_ref().map(|s| &s.seats),
                        &mut self.session,
                    )
                }) {
                    continue;
                }
                let act = |w: &mut game::walk::WalkSim| {
                    apply_pause_action(
                        w,
                        a,
                        &mut self.paused,
                        &mut self.pause_menu,
                        &mut self.cheats,
                        &mut self.profile,
                        &mut self.session,
                        &mut self.kbm,
                        &mut self.split_profiles,
                        self.split.as_mut().map(|s| (&s.seats, &mut s.inputs[..])),
                        opener,
                        self.music_voice.as_mut(),
                    )
                };
                quit |= walk.with_local(opener, act);
                if matches!(a, ui::menu::MenuAction::SetRumble(_)) {
                    super::menu_actions::preview_rumble(
                        self.gilrs.as_mut(),
                        &self.active_pad,
                        &mut self.rumble_effect,
                        &self.profile,
                        &self.split_profiles,
                        self.split.as_mut(),
                        opener,
                    );
                }
            }
            if quit {
                self.quit_clicked = true;
            }
            if !binding_menu {
                let mut after = ui::menu::MenuModel {
                    difficulty: game::shell_ia::ia_level(self.profile.settings.difficulty),
                    effects_volume: self.profile.settings.effects_volume,
                    dialogue_volume: self.profile.settings.dialogue_volume,
                    fps_counter: ui::menu::FpsCounter::from_index(
                        self.profile.settings.fps_counter,
                    ),
                    network_meter: self.profile.settings.network_meter,
                    player_name: self.profile.name.clone(),
                    class_choices: self.pause_menu.class_picker_model(walk),
                    cursor: self.pause_menu.cursor,
                    page: model.page.map(|_| self.pause_menu.page),
                    popup: self.pause_menu.confirm,
                    cheats: match self.netplay.as_mut() {
                        Some(n) => n.cheat_entries(
                            walk,
                            super::menu_actions::opener_slot(walk, menu_owner),
                        ),
                        None => walk.sim.cheats.entries().to_vec(),
                    },
                    assist_intensity: walk.sim.assist_intensity,
                    team_size_pct: walk.team_size_pct,
                    reinforcements_pct: walk.reinforcement_pct,
                    population_note: game::conquest_defaults::menu_note(
                        walk.team_size_pct,
                        walk.reinforcement_pct,
                    ),
                    team_size_off: walk.conquest_defaults.is_none()
                        || self.netplay.as_ref().is_some_and(|n| !n.is_host()),
                    fov: walk.fov,
                    base_fov_deg: game::walk::chase_fov_y().to_degrees(),
                    music_volume: walk
                        .music
                        .as_ref()
                        .map_or(self.profile.settings.music_volume, |m| m.volume),
                    mouse_sensitivity: self.profile.settings.mouse_sensitivity,
                    pad_look_sensitivity: self.profile.settings.pad_look_sensitivity,
                    rumble_strength: self.profile.settings.rumble_strength,
                    rumble_on_fire: self.profile.settings.rumble_on_fire,
                    career_awards_disabled: !self.profile.settings.career_awards,
                    rc_flight_controls: self.profile.settings.flight_controls
                        == input::FlightControls::RcMode2,
                    invert_y: self.profile.settings.invert_y,
                    graphics_quality: game::graphics_tier::menu_quality(&self.profile.settings),
                    graphics_left_out: game::graphics_left_out::left_out(
                        &self.profile.settings,
                        self.renderer.as_ref(),
                    ),
                    terrain_lod: self.profile.settings.terrain_lod,
                    hard_shadows: self.profile.settings.hard_shadows,
                    scene_softness: self.profile.settings.scene_softness,
                    auto_quality: self.profile.settings.auto_quality,
                    window_mode: self.display.shown(self.profile.settings.window_mode),
                    input_icons_label: self.profile.settings.input_icons.label(),
                    first_person: self.profile.settings.viewpoint.is_first(),
                    split: self.split.as_ref().filter(|_| split_on).map(|s| {
                        super::menu_actions::split_menu(
                            &self.profile.settings.splitscreen,
                            super::menu_actions::seated_of(&s.seats),
                        )
                    }),
                    split_names: split_names.clone(),
                    shared_rows: false,
                    ..model
                };
                if self
                    .active_gc_round
                    .as_ref()
                    .is_some_and(|r| r.metagame_rules)
                {
                    let warn = self.feed.text_by_hash(
                        game::classdb::fnv1a_lowercase("ifs.pause.warn_quit_meta"),
                        ui::menu::WARN_QUIT_META_FALLBACK,
                    );
                    after = after.with_metagame_rules(Some(warn));
                }
                if let (Some(o), Some(s)) = (menu_owner, self.split.as_ref()) {
                    let settings = super::split::seat_settings(
                        &self.profile,
                        &self.split_profiles,
                        &s.seats,
                        o,
                    );
                    let name = self
                        .split_profiles
                        .get(s.seats.seat_number(o))
                        .and_then(Option::as_ref)
                        .map(|p| p.name.as_str());
                    super::menu_actions::opener_model(&mut after, walk, settings, name, o);
                    if let Some(input) = s.inputs.get(o) {
                        after.first_person = input.viewpoint().is_first();
                    }
                }
                menu = Some(after);
            }
        }
        let _ = cube;
        BattleInputOut {
            binding_menu,
            menu,
            view_away,
            pad,
            paused,
        }
    }
}
