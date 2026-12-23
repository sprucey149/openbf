//! Shell frame redraw loop, Galactic Conquest command dispatch, Instant Action, and shell settings.

use super::{
    campaign, galactic, galaxy, gc_save_name, hover, party_seated, profiles, setting_sound,
    shell_click_sound,
    stall::{self, Part},
    App, Camera, Controls, FrontShell, PausePage, Screen,
};
use galaxy::visible::{galaxy_use, GalaxyUse};
use ui::shell_feel::MenuSound;

impl App {
    /// Instant Action opens: built at its first Enter, then kept. The options
    /// the profile also holds are the current profile's each time.
    pub(super) fn open_instant_action(&mut self, front: &mut FrontShell) {
        match front.ia.as_mut() {
            Some(ia) => ia.enter(),
            None => {
                front.ia = Some(game::shell_ia::instant_action(
                    &self.assets_dir,
                    &self.missions_dir,
                    self.profile.settings.difficulty,
                    game::shell_ia::group_maps_setting(),
                ))
            }
        }
        if let Some(ia) = front.ia.as_mut() {
            ia.options.num_bots = self.profile.settings.team_size_pct as i32;
            ia.options.con_numbots = self.profile.settings.team_size_pct as i32;
            ia.options.con_mult = self.profile.settings.reinforcement_pct as i32;
            ia.options.difficulty = game::shell_ia::ia_level(self.profile.settings.difficulty);
        }
        front.ia_open = true;
    }

    /// Shell frame: the PS2 front screens (card BSHLA), the Instant Action
    /// screen or the settings page; navigate, maybe launch, draw.
    pub fn redraw_shell(&mut self, dt: f32) {
        // LAN Galactic Conquest runs on these pages (`lan_gc`): the session's
        // events first, and its end.
        if self.netplay.is_some() {
            self.net_idle();
            if !matches!(self.screen, Screen::Shell) {
                return;
            }
            if let Some(why) = self
                .netplay
                .as_ref()
                .filter(|n| n.ended_done())
                .map(|n| n.ended.as_ref().map(|(t, _)| t.clone()))
            {
                self.active_gc = None;
                self.leave_lobby(why);
                return;
            }
        }
        let mut edges = self.menu_edges();
        let mut front = self
            .front
            .take()
            .unwrap_or_else(|| FrontShell::new(&self.assets_dir));
        let (party_pads, party_presses) = self.poll_party_pads(&mut front, dt);
        if front.menus.page == ui::shell_ps2::Page::Credits {
            // The UI page owns navigation (any skip leaves for Singleplayer
            // with its own Exit cue); `Crawl` stays the game-side renderer it
            // invokes. With no crawl bake, leave the page rather than draw a
            // blank shell.
            if front.credits.is_none() {
                front.menus.open_page(ui::shell_ps2::Page::Singleplayer);
            } else {
                // ifs_credits plays no music of its own: the shell's
                // `shell_soundtrack` (ifs_start) carries on under the crawl.
                if front.active_gal_music {
                    front.stop_music();
                }
                self.step_shell_music(&mut front, dt);
                let _ = self.shell_pointer.take_wheel();
                let click = self.shell_pointer.take_frame().is_some_and(|(_, c)| c);
                // OURS: a click also skips, as Cross / Triangle / Start do.
                // replace: none, maintainer decision 2026-11-20.
                front.menus.step(
                    ui::menu::MenuInput {
                        confirm: edges & 16 != 0 || click,
                        back: edges & 32 != 0,
                        ..Default::default()
                    },
                    edges & 64 != 0,
                    dt,
                );
                let left = front.menus.page != ui::shell_ps2::Page::Credits;
                let done = left || front.credits.as_mut().is_none_or(|c| c.advance(dt));
                let mut failed = false;
                if !done {
                    if let (Some(r), Some(overlay), Some(window), Some(crawl)) = (
                        &mut self.renderer,
                        &mut self.overlay,
                        &self.window,
                        front.credits.as_mut(),
                    ) {
                        let paint = overlay.begin(window, |ctx| crawl.draw(ctx));
                        if let Err(error) = r.render_with_overlay(
                            &Camera::default(),
                            &[],
                            [0.0, 0.0, 0.0, 1.0],
                            Some(&mut |dev, q, enc, target, size| {
                                overlay.paint(&paint, dev, q, enc, target, size);
                            }),
                        ) {
                            eprintln!("render: {error:#}");
                            failed = true;
                        }
                    }
                }
                if failed {
                    self.request_close(super::CloseReason::Error);
                }
                if done {
                    // OURS: the menus start their own take afresh, not the
                    // one the crawl played over. replace: none, maintainer
                    // decision 2026-11-20.
                    front.credits = None;
                    front.stop_music();
                }
                self.front = Some(front);
                return;
            }
        }
        // A held arm presses again (menuref: from 0.62 s, every 0.167 s).
        edges |= front.repeat.step(self.prev_menu_buttons & 15, dt);
        let mut input = ui::menu::MenuInput {
            up: edges & 1 != 0,
            down: edges & 2 != 0,
            left: edges & 4 != 0,
            right: edges & 8 != 0,
            confirm: edges & 16 != 0,
            back: edges & 32 != 0,
        };
        let mut start = edges & 64 != 0;
        // A text box has the keyboard (issue #168): its Backspace is not
        // Back; Up and Down still move between the rows.
        if front.text_focus {
            input = ui::menu::MenuInput {
                up: input.up,
                down: input.down,
                ..Default::default()
            };
            start = false;
        }
        // The mods still mounting (`boot`): the title waits, and only Back
        // (quit) acts.
        let loading = self.step_mod_boot(&mut front);
        if let Some(line) = &loading {
            front.menus.prompt.clone_from(line);
            input = ui::menu::MenuInput {
                back: input.back,
                ..Default::default()
            };
            start = false;
        }
        if front.view.is_none() {
            if let Some(r) = &self.renderer {
                front.view = game::hud_feed::HudView::for_renderer(&self.assets_dir, r)
                    .map_err(|e| {
                        eprintln!("shell: no BF2 HUD bake ({e:#}); the menus are not drawn")
                    })
                    .ok();
            }
        }
        // Hover acts only on fresh pointer motion or a click (`Pointer`).
        let wheel = self.shell_pointer.take_wheel();
        let pointer = self.shell_pointer.take_frame();
        let click = pointer.is_some_and(|(_, c)| c) && loading.is_none();
        if let (Some((point, _)), Some((w, h)), Some(view)) = (
            pointer,
            self.renderer.as_ref().map(|r| r.size()),
            front.view.as_ref(),
        ) {
            if !front.ia_open
                && front.settings.is_none()
                && self.controls.is_none()
                && front.mp.is_none()
                && front.picker.is_none()
                && front.save_name.is_none()
                && front.cutscenes.is_empty()
            {
                if let Some(row) = view.shell_row_at(&front.menus, point, [w as f32, h as f32]) {
                    // Issue #228: a pointer move to a new row plays the
                    // move sound, as the pause menu does.
                    let from = front.menus.stack().map(|s| s.focus);
                    if front.menus.focus_row(row) {
                        if let Some(from) = from {
                            front.menus.cues.list_move(from, row);
                        }
                    }
                    input.confirm |= click;
                } else if click {
                    if front.menus.page == ui::shell_ps2::Page::CampaignBattle {
                        input.confirm = true;
                    } else {
                        start |= view.shell_prompt_at(&front.menus, point, [w as f32, h as f32]);
                    }
                }
            }
        }
        if let (Some((point, true)), Some(renderer)) = (pointer, self.renderer.as_ref()) {
            let picker = front.picker.is_some();
            let main = front.menus.page == ui::shell_ps2::Page::Main
                && !front.ia_open
                && front.settings.is_none()
                && self.controls.is_none();
            if self.profile_store.is_some() && (picker || main) {
                let (w, h) = renderer.size();
                input.back |= ui::shell_ps2::profiles::back_at(point, [w as f32, h as f32], picker);
            }
        }
        // A click on a bottom button prompt presses the button it names. The LAN
        // forms and the Players screen (each seat's own prompts) keep their own.
        let on_gc_screen = front.menus.page == ui::shell_ps2::Page::GalacticConquest
            && !front.ia_open
            && front.settings.is_none()
            && self.controls.is_none()
            && front.picker.is_none()
            && front.save_name.is_none();
        let prompt = pointer
            .filter(|_| {
                click
                    && front.mp.is_none()
                    && front.cutscenes.is_empty()
                    && (front.menus.page != ui::shell_ps2::Page::Players || front.picker.is_some())
            })
            .and_then(|(point, _)| front.view.as_ref()?.prompt_at(point));
        if !on_gc_screen {
            use ui::hud_draw::PromptPress;
            match prompt {
                Some(PromptPress::Accept) => input.confirm = true,
                Some(PromptPress::Back) => input.back = true,
                Some(PromptPress::Misc) => edges |= game::kbm::MENU_SQUARE,
                Some(PromptPress::Help) | None => {}
            }
        }
        let mut launch = None;
        // Both branches of the movie step below assign it.
        let launch_campaign;
        let mut launch_gc = false;
        let mut quit = false;
        let mut settings_model = None;
        let mut controls_model = None;
        let stack_frame = !front.ia_open
            && self.controls.is_none()
            && (front.settings.is_none() || front.save_name.is_some())
            && front.mp.is_none()
            && front.cutscenes.is_empty();
        let mut mp_done = None;
        if !stack_frame {
            front.menus.tick(dt);
        }
        if front.mp.is_some() {
            // Square (Space) forgets a recent game; not while typing.
            let forget = edges & game::kbm::MENU_SQUARE != 0 && !front.text_focus;
            mp_done = self.step_mp(&mut front, input, forget, dt);
        } else if let Some(ia) = front.ia.as_mut().filter(|_| front.ia_open) {
            let view = front.view.as_ref();
            let command = self.step_instant(view, ia, input, edges, wheel, pointer, click, dt);
            match command {
                Some(ui::shell::IaCommand::Back) => front.ia_open = false,
                Some(ui::shell::IaCommand::Launch(rows)) => launch = Some((rows, ia.options)),
                Some(ui::shell::IaCommand::Prefs) => {
                    let options = ia.options;
                    self.keep_session_prefs(&options);
                }
                None => {}
            }
            // The screen's own clicks (menuref sound table); Back to
            // Singleplayer clicks as that stack's re-Enter (`uncover`).
            for s in ia.take_clicks() {
                front.menus.cues.play(s);
            }
        } else if self.controls.is_some() {
            if let Some(sound) = self.step_controls(input) {
                front.cue(sound);
            }
            let icons = self.current_icons();
            controls_model = self.controls_model(icons);
            let native = front.view.as_ref().is_some_and(|v| v.can_draw_pause());
            let size = self.renderer.as_ref().map(|r| {
                let (w, h) = r.size();
                [w as f32, h as f32]
            });
            let anim = &front.settings_animation;
            let shown = controls_model.as_ref().filter(|_| native);
            let row = hover::hovered(shown, anim, pointer, size);
            if let Some(sound) = self.focus_control_row(row) {
                front.cue(sound);
                controls_model = self.controls_model(icons);
            }
            let click = pointer.and_then(|(point, down)| down.then_some(point));
            if let Some(row) = game::pause::binding_list_frame(
                controls_model.as_ref().filter(|_| !input.back && native),
                &mut front.settings_animation,
                wheel,
                click,
                size,
                dt,
            ) {
                if let Some(sound) = self.activate_control_row(row) {
                    front.cue(sound);
                }
                controls_model = self.controls_model(icons);
            }
        } else if let Some((page, cursor)) = front.settings.filter(|_| front.save_name.is_none()) {
            let icons = self.current_icons();
            let settings = &self.profile.settings;
            let mut model = ui::menu::MenuModel {
                assist_intensity: settings.assist_intensity,
                difficulty: game::shell_ia::ia_level(settings.difficulty),
                effects_volume: settings.effects_volume,
                dialogue_volume: settings.dialogue_volume,
                fps_counter: ui::menu::FpsCounter::from_index(settings.fps_counter),
                network_meter: settings.network_meter,
                player_name: self.profile.name.clone(),
                player_name_editable: self.can_rename_profile(&front),
                team_size_pct: settings.team_size_pct,
                reinforcements_pct: settings.reinforcement_pct,
                population_note: game::conquest_defaults::menu_note(
                    settings.team_size_pct,
                    settings.reinforcement_pct,
                ),
                fov: settings.fov_scales(),
                base_fov_deg: game::walk::chase_fov_y().to_degrees(),
                music_volume: settings.music_volume,
                rumble_strength: settings.rumble_strength,
                rumble_on_fire: settings.rumble_on_fire,
                career_awards_disabled: !settings.career_awards,
                mouse_sensitivity: settings.mouse_sensitivity,
                pad_look_sensitivity: settings.pad_look_sensitivity,
                rc_flight_controls: settings.flight_controls == input::FlightControls::RcMode2,
                invert_y: settings.invert_y,
                graphics_quality: game::graphics_tier::menu_quality(settings),
                graphics_left_out: game::graphics_left_out::left_out(
                    settings,
                    self.renderer.as_ref(),
                ),
                terrain_lod: settings.terrain_lod,
                hard_shadows: settings.hard_shadows,
                scene_softness: settings.scene_softness,
                auto_quality: settings.auto_quality,
                window_mode: self.shown_window_mode(),
                exclusive_fullscreen: self.display.exclusive,
                input_icons_label: settings.input_icons.label(),
                icons,
                first_person: settings.viewpoint.is_first(),
                cursor,
                page: Some(page),
                in_shell: Some(String::new()),
                // Issue #194: the Splitscreen page (the Splitscreen mode list's row), for the
                // Players screen's seats.
                split: (page == PausePage::Settings(ui::menu::SettingsPage::Splitscreen)).then(
                    || {
                        super::menu_actions::split_menu(
                            &settings.splitscreen,
                            party_seated(front.party.owners()),
                        )
                    },
                ),
                split_names: self.party_seat_names(&front.party),
                ..Default::default()
            };
            front.settings_animation.advance(dt);
            let native = front.view.as_ref().is_some_and(|v| v.can_draw_pause());
            let pointer_hit = if native && click && !input.back {
                pointer.and_then(|(point, _)| {
                    let (w, h) = self.renderer.as_ref()?.size();
                    ui::pause_draw::target(
                        &model,
                        &front.settings_animation,
                        point,
                        [w as f32, h as f32],
                    )
                })
            } else {
                None
            };
            if wheel != 0.0 && native {
                if let Some((w, h)) = self.renderer.as_ref().map(|r| r.size()) {
                    ui::pause_draw::scroll(
                        &model,
                        &front.settings_animation,
                        wheel,
                        [w as f32, h as f32],
                    );
                }
            }
            let size = self
                .renderer
                .as_ref()
                .map(|r| [r.size().0 as f32, r.size().1 as f32]);
            if native && hover::hover_menu(&mut model, &front.settings_animation, pointer, size) {
                front.cue(MenuSound::Select);
            }
            let (cursor, acts) = if let Some(hit) = pointer_hit {
                let result = ui::pause_draw::click(&mut model, &front.settings_animation, hit);
                if let Some(sound) = result.1.first().copied().and_then(shell_click_sound) {
                    front.cue(sound);
                }
                result
            } else {
                let result = ui::menu::navigate(&model, input);
                if let Some(sound) = result
                    .1
                    .contains(&ui::menu::MenuAction::Denied)
                    .then_some(MenuSound::Error)
                    .or_else(|| setting_sound(&model, input, result.0))
                    .or_else(|| result.1.first().copied().and_then(shell_click_sound))
                {
                    front.cue(sound);
                }
                result
            };
            front.settings = Some((page, cursor));
            for a in acts {
                self.apply_shell_setting(&mut front, a);
            }
            settings_model =
                front
                    .settings
                    .filter(|_| self.controls.is_none())
                    .map(|(page, cursor)| ui::menu::MenuModel {
                        cursor,
                        page: Some(page),
                        difficulty: game::shell_ia::ia_level(self.profile.settings.difficulty),
                        effects_volume: self.profile.settings.effects_volume,
                        dialogue_volume: self.profile.settings.dialogue_volume,
                        fps_counter: ui::menu::FpsCounter::from_index(
                            self.profile.settings.fps_counter,
                        ),
                        rumble_strength: self.profile.settings.rumble_strength,
                        rumble_on_fire: self.profile.settings.rumble_on_fire,
                        career_awards_disabled: !self.profile.settings.career_awards,
                        rc_flight_controls: self.profile.settings.flight_controls
                            == input::FlightControls::RcMode2,
                        fov: self.profile.settings.fov_scales(),
                        first_person: self.profile.settings.viewpoint.is_first(),
                        graphics_quality: game::graphics_tier::menu_quality(&self.profile.settings),
                        graphics_left_out: game::graphics_left_out::left_out(
                            &self.profile.settings,
                            self.renderer.as_ref(),
                        ),
                        hard_shadows: self.profile.settings.hard_shadows,
                        auto_quality: self.profile.settings.auto_quality,
                        split: model.split.map(|_| {
                            super::menu_actions::split_menu(
                                &self.profile.settings.splitscreen,
                                party_seated(front.party.owners()),
                            )
                        }),
                        split_names: self.party_seat_names(&front.party),
                        ..model
                    });
        } else if !front.cutscenes.is_empty() {
            if input.confirm || input.back || start || click {
                front.skip_cutscene();
            }
        } else if front.save_name.is_some() {
            self.step_save_name(
                &mut front,
                profiles::FrameInput {
                    menu: input,
                    start,
                    edges,
                    dt,
                    pointer,
                    wheel,
                },
            );
        } else if front.menus.page == ui::shell_ps2::Page::Players && front.picker.is_none() {
            self.step_players(&mut front, party_pads, party_presses, pointer, wheel, dt);
        } else if !self.step_profiles(
            &mut front,
            profiles::FrameInput {
                menu: input,
                start,
                edges,
                dt,
                pointer,
                wheel,
            },
        ) {
            self.sync_campaign_menu_state(&mut front, edges);
            let gc_seats = self.gc_local_seats(&front);
            let on_gc = front.menus.page == ui::shell_ps2::Page::GalacticConquest;
            if on_gc {
                // The GC paths below step the screens without the shell's own frame.
                front.menus.tick(dt);
            }
            // The pointer on a GC screen (hover focuses, a click confirms), from the screens
            // as last drawn.
            let size = self.renderer.as_ref().map(|r| {
                let (w, h) = r.size();
                [w as f32, h as f32]
            });
            if let (true, Some(size)) = (on_gc, size) {
                // The wheel moves a GC value stack's view, as on the shell's own stacks.
                ui::shell_ps2::galactic::gc_scroll(&front.menus, &front.gc_anims, wheel, size);
            }
            let gc_target = match (on_gc, pointer, size, front.view.as_ref()) {
                (true, Some((point, _)), Some(size), Some(view)) => {
                    front.menus.galactic.hover_body = None;
                    view.gc_target_at(&front.menus, &front.gc_anims, point, size)
                        .or_else(|| prompt.filter(|_| on_gc_screen).map(Into::into))
                }
                _ => None,
            };
            let cmd = if let Some((owners, ids)) = gc_seats {
                // Several players here (splitscreen, a LAN machine with further players;
                // section 4.9): each seat's own pad, not the merged edges.
                let keys =
                    self.key_menu_edges | front.party_key_repeat.step(self.prev_key_menu & 15, dt);
                let mut presses = galactic::gc_seat_presses(&owners, &ids, &party_presses, keys);
                // The mouse acts for the keyboard's seat (section 4.9).
                let local = galactic::gc_keyboard_seat(&owners);
                let mouse_seat = galactic::gc_seat_id(&ids, local);
                let mut menu_cmd = None;
                match gc_target {
                    Some(ui::shell_ps2::galactic::GcTarget::ViewMenu { seat, row }) => {
                        if seat == mouse_seat {
                            menu_cmd = front.menus.point_galactic_view_menu(seat, row, click);
                        }
                    }
                    Some(target) => presses.extend(galactic::gc_pointer_press(
                        &mut front.menus.galactic,
                        self.active_gc.as_ref(),
                        mouse_seat,
                        local,
                        target,
                        click,
                    )),
                    None => {}
                }
                let cmd =
                    galactic::step_gc_seats(&mut front.menus, self.active_gc.as_ref(), &presses);
                menu_cmd.or(cmd)
            } else if on_gc {
                // One player here: no seat of its own to open a view-only menu.
                front.menus.galactic.view_menus.clear();
                let mut extra = galactic::gc_extra_input(edges);
                // The wheel zooms the map, a notch at a time (L2 / R2).
                if wheel.abs() >= 1.0 {
                    extra.zoom_in |= wheel > 0.0;
                    extra.zoom_out |= wheel < 0.0;
                }
                if let Some(target) = gc_target {
                    let p = ui::shell_ps2::galactic::press_for(
                        &mut front.menus.galactic,
                        target,
                        click,
                    );
                    let (a, b) = (&mut input, p.input);
                    a.up |= b.up;
                    a.down |= b.down;
                    a.left |= b.left;
                    a.right |= b.right;
                    a.confirm |= b.confirm;
                    a.back |= b.back;
                    start |= p.start;
                    extra.delete |= p.extra.delete;
                    extra.end_turn |= p.extra.end_turn;
                    extra.prev_fleet |= p.extra.prev_fleet;
                    extra.next_fleet |= p.extra.next_fleet;
                    extra.help |= p.extra.help;
                    extra.select_body = extra.select_body.or(p.extra.select_body);
                }
                front.menus.step_galactic_with_extra(input, start, extra)
            } else {
                front.menus.step(input, start, dt)
            };
            self.save_campaign_menu_state(&mut front);
            match cmd {
                Some(ui::shell_ps2::ShellCommand::InstantAction) => {
                    self.open_instant_action(&mut front);
                }
                Some(
                    cmd @ (ui::shell_ps2::ShellCommand::StartCampaignNewGame
                    | ui::shell_ps2::ShellCommand::EditCampaignSaveName
                    | ui::shell_ps2::ShellCommand::WriteCampaignSave
                    | ui::shell_ps2::ShellCommand::LoadCampaignSave
                    | ui::shell_ps2::ShellCommand::DeleteCampaignSave
                    | ui::shell_ps2::ShellCommand::LaunchCampaignMission { .. }),
                ) => self.campaign_command(&mut front, cmd),
                Some(ui::shell_ps2::ShellCommand::Settings(page)) => {
                    front.settings = Some((PausePage::Settings(page), 0));
                    front.settings_root = PausePage::Settings(page);
                }
                // Issue #194 B19: opened from the Splitscreen mode list, the
                // session takes the Players screen's seats along.
                Some(ui::shell_ps2::ShellCommand::HostGame) => {
                    self.split_party = (front.menus.multiplayer_split && front.party.can_start())
                        .then(|| front.party.owners().clone());
                    front.mp = Some(super::lobby::MpPage::host());
                }
                Some(ui::shell_ps2::ShellCommand::JoinGame) => {
                    self.split_party = (front.menus.multiplayer_split && front.party.can_start())
                        .then(|| front.party.owners().clone());
                    front.mp = Some(super::lobby::MpPage::join(self.recent_rows()));
                }
                Some(ui::shell_ps2::ShellCommand::Quit) => quit = true,
                Some(ui::shell_ps2::ShellCommand::OpenGalacticConquest) => {
                    self.open_galactic_conquest(&mut front);
                }
                // The GC menu's Options row: the shared Options pages over the GC screens
                // (the GC page stays, so a LAN campaign carries on under them).
                Some(ui::shell_ps2::ShellCommand::Galactic(
                    ui::shell_ps2::galactic::GcUiCommand::OpenOptions,
                )) => {
                    front.settings = Some((PausePage::Options, 0));
                    front.settings_root = PausePage::Options;
                }
                Some(ui::shell_ps2::ShellCommand::Galactic(
                    ui::shell_ps2::galactic::GcUiCommand::NameSave { replace },
                )) => self.open_gc_save_name(&mut front, gc_save_name::GcNaming::Save { replace }),
                Some(ui::shell_ps2::ShellCommand::Galactic(
                    ui::shell_ps2::galactic::GcUiCommand::RenameSave { save_id },
                )) => self.open_gc_save_name(&mut front, gc_save_name::GcNaming::Rename(save_id)),
                Some(ui::shell_ps2::ShellCommand::Galactic(gc_cmd)) => {
                    launch_gc |= self.dispatch_gc_command(&mut front, gc_cmd);
                }
                None => {}
            }
        }
        // The AI's turn playing out on the map (front/gc_replay.rs).
        if front.menus.page == ui::shell_ps2::Page::GalacticConquest && !front.menus.covered {
            if let Some(gc) = self.active_gc.as_mut() {
                let save_dir =
                    galactic::saves_dir(&game::profile::data_dir(), &self.profile.gc_folder());
                launch_gc |= matches!(
                    gc.tick_replay(&mut front.menus.galactic, dt, &save_dir),
                    galactic::GcCommandResult::LaunchBattle
                );
            }
            // Every seat ready on the sides screen: its start timer (front/gc_sides.rs).
            let sides = front.menus.tick_galactic_sides(dt);
            if let Some(ui::shell_ps2::ShellCommand::Galactic(c)) = sides {
                launch_gc |= self.dispatch_gc_command(&mut front, c);
            }
        }
        let end_movie = self.step_gc_end_movie(&mut front, dt);
        let mut has_movie = false;
        if let Some(shown) = end_movie {
            has_movie = shown;
            launch_campaign = None;
        } else if !front.cutscenes.is_empty() {
            let (shown, launch) = self.step_shell_cutscene(
                &mut front,
                dt,
                false,
                self.profile.settings.dialogue_volume,
            );
            has_movie = shown;
            launch_campaign = launch;
        } else {
            front.movie_audio = None;
            launch_campaign = front.pending_campaign.take();
            let launching = launch.is_some() || launch_campaign.is_some() || launch_gc;
            let on_planet_music = !launching
                && (front.menus.over_planet()
                    || front.menus.page == ui::shell_ps2::Page::GalacticConquest)
                && !front.ia_open
                && front.settings.is_none()
                && self.controls.is_none()
                && front.mp.is_none()
                && front.picker.is_none()
                && front.gal_music.is_some();
            if on_planet_music {
                if !front.active_gal_music {
                    front.stop_music();
                    front.active_gal_music = true;
                }
                if let (Some((gain, takes)), Some(audio)) = (&front.gal_music, self.audio.as_mut())
                {
                    let level = self.profile.settings.music_volume;
                    if level <= 0.0 {
                        front.music = None;
                    } else if front.music.is_none() || front.music_replay {
                        front.music_replay = false;
                        front.music = audio
                            .play_stream(
                                takes[0].clone(),
                                game::sounds::level_db(*gain * level),
                                true,
                            )
                            .map_err(|e| eprintln!("campaign music: {e:#}"))
                            .ok();
                    }
                }
            } else {
                if front.active_gal_music {
                    front.stop_music();
                }
                if !launching {
                    self.step_shell_music(&mut front, dt);
                }
            }
            let movie_name = if launching { "" } else { front.menus.movie() };
            if movie_name.is_empty() {
                if let Some(m) = front.movie.as_mut() {
                    m.stop();
                }
                has_movie = false;
            } else if let Some(m) = front.movie.as_mut() {
                // A copy without the page's movie (the PC has no planet
                // transitions, the Xbox no geo1tran1) shows the sub-menus'
                // loop rather than a black backdrop.
                let movie_name = if m.has(movie_name) {
                    movie_name
                } else {
                    ui::shell_ps2::MOVIE_SUB
                };
                m.play(movie_name);
                if let Some((rgba, w, h)) = m.frame(dt) {
                    if let Some(v) = front.view.as_mut() {
                        v.set_movie_frame(rgba, w, h);
                    }
                }
                has_movie = m.shown;
            }
        }
        let launching = launch.is_some() || launch_campaign.is_some() || launch_gc;
        front.menus.covered = front.ia_open
            || front.settings.is_some()
            || self.controls.is_some()
            || front.mp.is_some()
            || front.picker.is_some()
            || front.save_name.is_some()
            || !front.cutscenes.is_empty()
            || launching;
        // The IA screen has its own backdrop and no movie (§1.1); Session
        // Options keep `shell_sub_left`.
        let ia = front
            .ia
            .as_ref()
            .filter(|_| front.ia_open && front.settings.is_none() && self.controls.is_none());
        let movie_shown = has_movie && ia.is_none_or(|ia| ia.page != ui::shell::Page::Missions);
        let icons = self.current_icons();
        let mut control_clicked = None;
        let mut setting_clicked = Vec::new();
        let mut pending_mp = None;
        let on_gc = front.menus.page == ui::shell_ps2::Page::GalacticConquest;
        if on_gc {
            // A new GC screen replays the shell's entrance as well as its stacks'.
            if front.gc_anims.advance(&front.menus.galactic, dt) {
                front.menus.on_page = 0.0;
            }
        }
        if let (Some(r), Some(overlay), Some(window)) =
            (&mut self.renderer, &mut self.overlay, &self.window)
        {
            let (w, h) = r.size();
            let native_options = front.view.as_ref().is_some_and(|v| v.can_draw_pause());
            let galaxy_use = galaxy_use(
                front.menus.page,
                front.menus.galactic.uses_galaxy_scene(),
                front.menus.covered,
            );
            if on_gc && !front.menus.covered {
                // The galaxy's markers in the window's physical pixels, the HUD pass's own.
                front.menus.galactic.overlay = match (
                    front
                        .galaxy_view
                        .as_ref()
                        .filter(|_| galaxy_use == GalaxyUse::Show),
                    self.active_gc.as_ref().and_then(|gc| gc.shown_state()),
                ) {
                    (Some(gv), Some(state)) => {
                        gv.build_ui_overlay(state, &front.menus.galactic, [w as f32, h as f32])
                    }
                    _ => Default::default(),
                };
            }
            if let Some(v) = front.view.as_mut() {
                v.set_icons(icons);
                match ia {
                    Some(ia) => v.update_instant(&front.menus, ia, movie_shown, [w, h]),
                    None => {
                        if let Some(picker) = front.picker.as_ref().or(front.save_name.as_ref()) {
                            v.update_shell_profiles(&front.menus, has_movie, picker, [w, h]);
                        } else if let Some(model) = controls_model
                            .as_ref()
                            .or(settings_model.as_ref())
                            .filter(|_| native_options)
                        {
                            v.update_shell_options(
                                &front.menus,
                                has_movie,
                                model,
                                &front.settings_animation,
                                [w, h],
                            );
                        } else if on_gc {
                            v.update_shell_galactic(
                                &front.menus,
                                has_movie,
                                &front.gc_anims,
                                [w, h],
                            );
                        } else {
                            v.update_shell(&front.menus, has_movie, [w, h]);
                        }
                    }
                }
            }
            let warning = self.pad_warning.as_deref();
            let notice = &mut self.load_notice;
            let mp = &mut front.mp;
            let mut mp_draw = None;
            let paint = overlay.begin(window, |ctx| {
                if let Some(page) = mp.as_mut() {
                    mp_draw = Some(super::lobby::draw_mp(ctx, page));
                }
                ui::menu::draw_fps_counter(
                    ctx,
                    ui::menu::FpsCounter::from_index(self.profile.settings.fps_counter),
                    self.frame_seconds,
                );
                if let Some(m) = settings_model.as_ref().filter(|_| !native_options) {
                    setting_clicked = ui::menu::draw_menu(ctx, m);
                }
                if let Some(bindings) = controls_model
                    .as_ref()
                    .filter(|_| !native_options)
                    .and_then(|m| m.bindings.as_ref().map(|bindings| (m.cursor, bindings)))
                {
                    let (cursor, bindings) = bindings;
                    control_clicked = ui::menu::draw_controls(
                        ctx,
                        &bindings.labels,
                        cursor,
                        bindings.capture,
                        bindings.message.as_deref(),
                    );
                }
                if let Some(w) = warning {
                    ui::hud::draw_pad_warning(ctx, w);
                }
                notice.draw(ctx, std::time::Instant::now(), game::session_log::path());
            });
            front.text_focus = mp_draw.is_some_and(|d| d.text_focus);
            if let Some(d) = mp_draw {
                pending_mp = Some(d);
            }
            let (cam, planet_draws, planet_skinned) = if galaxy_use == GalaxyUse::Show {
                if front.gal.take().is_some() {
                    r.clear_scene();
                    r.set_particles(Vec::new());
                }
                front.gal_load_failed = false;
                if front.galaxy_view.is_none() && !front.galaxy_load_failed {
                    front.galaxy_view = stall::timed(Part::GalaxyLoad, || {
                        galaxy::GalaxyView::load(&self.assets_dir, r)
                    });
                    front.galaxy_load_failed = front.galaxy_view.is_none();
                }
                if let Some(gv) = front.galaxy_view.as_mut() {
                    gv.show(r);
                }
                if let (Some(gv), Some(state)) = (
                    front.galaxy_view.as_mut(),
                    self.active_gc.as_ref().and_then(|gc| gc.shown_state()),
                ) {
                    let mode = galaxy::GalaxyView::mode_for_ui(&front.menus.galactic);
                    gv.set_camera_mode(mode);
                    stall::timed(Part::GalaxyLoad, || gv.preload_player_units(state, r));
                    gv.set_showcase(
                        galaxy::GalaxyView::showcase_for_ui(&front.menus.galactic, state),
                        r,
                    );
                    let (w, h) = r.size();
                    gv.set_viewport([w as f32, h as f32]);
                    // [ours] Mouse edge pan, on the galaxy map only (galaxy/pan.rs).
                    if front.menus.galactic.screen
                        == ui::shell_ps2::galactic::GcScreen::GalaxyOverview
                    {
                        gv.edge_pan(self.shell_pointer.pos().filter(|_| self.focused), dt);
                    }
                    (r.time, r.water_time) = render::advance_clocks(r.time, r.water_time, dt);
                    let frame = gv.advance_with_lanes(state, &front.menus.galactic, dt);
                    r.set_point_lights(frame.lights);
                    r.set_particles(frame.particles);
                    (frame.camera, frame.draws, frame.skinned)
                } else {
                    (Camera::default(), Vec::new(), Vec::new())
                }
            } else {
                front.galaxy_load_failed = false;
                if galaxy_use == GalaxyUse::Hide {
                    if let Some(gv) = front.galaxy_view.as_mut() {
                        gv.hide(r);
                    }
                } else if front.galaxy_view.take().is_some() {
                    r.clear_scene();
                    r.set_particles(Vec::new());
                }
                let (cam, draws) = campaign::planet_for_frame(&mut front, &self.assets_dir, r, dt);
                (cam, draws, Vec::new())
            };
            let view = &mut front.view;
            let drawn = stall::timed(Part::Render, || {
                r.render_frame(
                    &cam,
                    &planet_draws,
                    &planet_skinned,
                    [0.0, 0.0, 0.0, 1.0],
                    Some(&mut |dev, q, enc, target, size| {
                        if let Some(v) = view.as_mut() {
                            v.paint(dev, q, enc, target, size);
                        }
                        overlay.paint(&paint, dev, q, enc, target, size)
                    }),
                )
            });
            if let Err(e) = drawn {
                eprintln!("render: {e}");
                self.request_close(super::CloseReason::Error);
            }
        }
        if let Some(sound) = control_clicked.and_then(|row| self.activate_control_row(row)) {
            front.cue(sound);
        }
        if let Some(d) = pending_mp {
            mp_done = mp_done.or_else(|| self.after_mp_draw(&mut front, d));
        }
        for action in setting_clicked {
            if let Some(s) = shell_click_sound(action) {
                front.cue(s);
            }
            self.apply_shell_setting(&mut front, action);
        }
        // A page of the port's own closed: the screen under it is entered
        // again (its exit click, its entrance).
        let covered = front.ia_open
            || front.settings.is_some()
            || self.controls.is_some()
            || front.mp.is_some();
        if front.was_covered && !covered {
            front.menus.uncover();
        }
        front.was_covered = covered;
        if let Some(sounds) = front.sounds.as_mut() {
            let s = &self.profile.settings;
            sounds.set_user_volumes(s.effects_volume, s.dialogue_volume);
        }
        front.play_cues(self.audio.as_mut(), dt);
        // The GC advisor: what the campaign and its screens asked for this frame.
        if front.menus.page == ui::shell_ps2::Page::GalacticConquest {
            if let Some(gc) = self.active_gc.as_mut() {
                gc.observe_voice(&front.menus.galactic);
                front.gc_voice.ask(gc.take_voice());
            }
        }
        {
            let s = &self.profile.settings;
            front
                .gc_voice
                .step(self.audio.as_mut(), dt, s.effects_volume, s.dialogue_volume);
        }
        if launch_gc {
            front.gc_voice.drop_queue();
        }
        // Issue #194: an Instant Action launched over the Splitscreen mode list plays with the
        // Players screen's seats, in their order; any other launch plays alone.
        let split_launch = (front.menus.page == ui::shell_ps2::Page::SplitModes
            && front.party.can_start())
        .then(|| front.party.owners().clone());
        let gc_split_launch = (front.menus.galactic.from_split && front.party.can_start())
            .then(|| front.party.owners().clone());
        self.front = Some(front);
        if quit {
            self.request_close(super::CloseReason::Quit);
        }
        if let Some((rows, options)) = launch {
            self.split_party = split_launch;
            self.start_playlist(rows, options);
        }
        if let Some(index) = launch_campaign {
            self.start_campaign(index);
        }
        if launch_gc {
            if let Some(party) = gc_split_launch {
                self.split_party = Some(party);
            }
            self.start_gc_battle();
        }
        if let Some(done) = mp_done {
            self.mp_done(done);
        }
        self.gc_lan_after_shell();
    }

    /// Initialize Galactic Conquest session state when entering `Page::GalacticConquest`.
    pub fn open_galactic_conquest(&mut self, front: &mut FrontShell) {
        let from_split = front.menus.galactic.from_split;
        let save_dir = galactic::saves_dir(&game::profile::data_dir(), &self.profile.gc_folder());
        match galactic::GcSession::load_from_assets(&self.assets_dir, from_split) {
            Ok(mut session) => {
                if from_split {
                    let names = self.party_seat_names(&front.party);
                    let seated = party_seated(front.party.owners());
                    let mut seats = Vec::new();
                    for seat in 0..4u8 {
                        if seated[seat as usize] {
                            let name = names[seat as usize]
                                .clone()
                                .unwrap_or_else(|| format!("P{}", seat + 1));
                            seats.push(ui::shell_ps2::galactic::GcSeatAssignment {
                                seat,
                                name,
                                side: 0,
                                editable: true,
                                ready: false,
                            });
                        }
                    }
                    if !seats.is_empty() {
                        front.menus.galactic.seats = seats;
                    }
                } else {
                    front.menus.galactic.seats = vec![ui::shell_ps2::galactic::GcSeatAssignment {
                        seat: 0,
                        name: if self.profile.name.is_empty() {
                            "P1".into()
                        } else {
                            self.profile.name.clone()
                        },
                        side: 0,
                        editable: true,
                        ready: false,
                    }];
                }
                session.refresh_saves(&save_dir);
                front.menus.galactic.scenario_difficulty =
                    galactic::gc_tier_from_profile(self.profile.settings.difficulty);
                front
                    .menus
                    .galactic
                    .set_screen(ui::shell_ps2::galactic::GcScreen::ScenarioSelect);
                front.menus.galactic.status_message = None;
                session.sync_ui(&mut front.menus.galactic);
                session.show_ai_turns = true;
                self.active_gc = Some(session);
            }
            Err(e) => {
                eprintln!("galactic conquest unavailable: {e}");
                front.menus.galactic.status_message =
                    Some(format!("Galactic Conquest unavailable: {e}"));
                self.active_gc = None;
            }
        }
    }

    /// Dispatch a `GcUiCommand` to `self.active_gc`, returning `true` if a battle should launch.
    pub fn dispatch_gc_command(
        &mut self,
        front: &mut FrontShell,
        cmd: ui::shell_ps2::galactic::GcUiCommand,
    ) -> bool {
        if self.active_gc.is_none() {
            // A LAN campaign that ended is not reopened as a local one.
            if self.netplay.is_some() {
                return false;
            }
            self.open_galactic_conquest(front);
        }
        let Some(gc) = self.active_gc.as_mut() else {
            return false;
        };
        let save_dir = galactic::saves_dir(&game::profile::data_dir(), &self.profile.gc_folder());
        match gc.handle_command(
            cmd,
            &mut front.menus.galactic,
            &save_dir,
            &self.profile.name,
        ) {
            galactic::GcCommandResult::Stay => false,
            galactic::GcCommandResult::LaunchBattle => true,
            // LAN: `gc_lan_after_shell` ends it (host) or leaves the game (guest).
            galactic::GcCommandResult::ReturnToShell if self.netplay.is_some() => {
                front.menus.open_page(ui::shell_ps2::Page::Multiplayer);
                false
            }
            galactic::GcCommandResult::ReturnToShell => {
                let back = if front.menus.galactic.from_split {
                    ui::shell_ps2::Page::SplitModes
                } else {
                    ui::shell_ps2::Page::Singleplayer
                };
                self.active_gc = None;
                front.menus.open_page(back);
                false
            }
        }
    }

    /// One frame of an Instant Action screen's presses: the pad and keys,
    /// the wheel and the pointer (the shell's and the LAN lobby's).
    #[allow(clippy::too_many_arguments)]
    pub(in crate::windowed) fn step_instant(
        &self,
        view: Option<&game::hud_feed::HudView>,
        ia: &mut ui::shell::InstantAction,
        input: ui::menu::MenuInput,
        edges: u32,
        wheel: f32,
        pointer: Option<([f32; 2], bool)>,
        click: bool,
        dt: f32,
    ) -> Option<ui::shell::IaCommand> {
        let mut ia_input = ui::shell::IaInput {
            menu: input,
            l1: edges & game::kbm::MENU_L1 != 0,
            r1: edges & game::kbm::MENU_R1 != 0,
        };
        if wheel != 0.0 {
            // The wheel's own amount, a trackpad's fractions too: the list's
            // view eases there (`ui::scroll`).
            let lines = -wheel;
            let point = self.shell_pointer.pos();
            let size = self.renderer.as_ref().map(|r| r.size());
            let require_hover = self
                .display_ext
                .as_ref()
                .is_some_and(|ext| ext.has_menu_pointer());
            ia.scroll_pointer(
                point,
                size.map(|(w, h)| [w as f32, h as f32]),
                lines,
                require_hover,
            );
        }
        let pointer = if wheel != 0.0 && !click {
            None
        } else {
            pointer
        };
        if let (Some((point, _)), Some((w, h))) =
            (pointer, self.renderer.as_ref().map(|r| r.size()))
        {
            if let Some(target) =
                view.and_then(|view| view.instant_target(ia, point, [w as f32, h as f32]))
            {
                if ia.focus_pointer(target) {
                    ia_input.menu.confirm |= click
                        && !matches!(
                            target,
                            ui::shell::PointerTarget::Option(..)
                                | ui::shell::PointerTarget::ScrollLeft(..)
                                | ui::shell::PointerTarget::ScrollRight(..)
                                | ui::shell::PointerTarget::ScrollOption(..)
                        );
                    if click {
                        match target {
                            ui::shell::PointerTarget::ScrollLeft(delta) => {
                                ia.scroll_left(delta as f32);
                            }
                            ui::shell::PointerTarget::ScrollRight(delta) => {
                                ia.scroll_right(delta as f32);
                            }
                            ui::shell::PointerTarget::ScrollOption(delta) => {
                                ia.scroll_option(delta as f32);
                            }
                            ui::shell::PointerTarget::Option(_, right) => {
                                ia_input.menu.left |= !right;
                                ia_input.menu.right |= right;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        ia.step(ia_input, dt)
    }

    /// One settings page action in the shell: the profile's value, saved;
    /// the music's level follows its slider.
    pub fn apply_shell_setting(&mut self, front: &mut FrontShell, a: ui::menu::MenuAction) {
        use ui::menu::MenuAction;
        let s = &mut self.profile.settings;
        match a {
            MenuAction::OpenClassPicker
            | MenuAction::SetClassTab(_)
            | MenuAction::CloseClassPicker
            | MenuAction::SelectClass(_) => return,
            MenuAction::RequestRespawn
            | MenuAction::CancelPopup
            | MenuAction::Respawn
            | MenuAction::RequestQuit
            | MenuAction::RequestRestart
            | MenuAction::Restart => return,
            MenuAction::OpenPage(page) => {
                front.settings = Some((page, 0));
                return;
            }
            MenuAction::EditBindings(device, context) => {
                self.controls = Some(Controls::new(device, context, &self.profile.settings));
                return;
            }
            MenuAction::Resume | MenuAction::Quit => {
                front.settings = None;
                return;
            }
            MenuAction::ClosePage => {
                let root = front.settings_root;
                front.settings = front.settings.and_then(|(page, _)| {
                    if page == root {
                        return None;
                    }
                    let (parent, row) = page.parent()?;
                    let model = ui::menu::MenuModel {
                        page: Some(parent),
                        ..Default::default()
                    };
                    let cursor = ui::menu::rows(&model).iter().position(|r| *r == row)?;
                    Some((parent, cursor))
                });
                return;
            }
            MenuAction::ToggleCheat(_) => return,
            MenuAction::EditPlayerName => {
                self.open_profile_rename(front);
                return;
            }
            MenuAction::SetDifficulty(v) => {
                s.difficulty = game::shell_ia::port_difficulty(v);
                if let Some(ia) = front.ia.as_mut() {
                    ia.options.difficulty = v;
                }
            }
            MenuAction::SetEffectsVolume(v) => s.effects_volume = v.clamp(0.0, 1.0),
            MenuAction::SetDialogueVolume(v) => s.dialogue_volume = v.clamp(0.0, 1.0),
            MenuAction::SetFpsCounter(v) => s.fps_counter = v as u8,
            MenuAction::SetNetworkMeter(on) => s.network_meter = on,
            MenuAction::SetAutoQuality(on) => s.auto_quality = on,
            MenuAction::SetWindowMode(mode) => {
                self.set_window_mode(mode);
                return;
            }
            MenuAction::SetAssist(v) => {
                s.assist_intensity = game::profile::clamp_assist_intensity(v)
            }
            MenuAction::SetAiCap(c) => s.team_size_pct = c,
            MenuAction::SetReinforcements(c) => s.reinforcement_pct = c,
            MenuAction::SetFov(kind, k) => s.set_fov(kind, k),
            MenuAction::ResetGraphics => s.reset_graphics(),
            MenuAction::Denied => return,
            MenuAction::SetCareerAwards(on) => s.career_awards = on,
            MenuAction::SetRumble(v) => s.rumble_strength = v.clamp(0.0, 1.0),
            MenuAction::ToggleRumbleOnFire => s.rumble_on_fire = !s.rumble_on_fire,
            MenuAction::SetMusic(v) => {
                s.music_volume = v.clamp(game::music::VOLUME_RANGE.0, game::music::VOLUME_RANGE.1);
                // The take playing follows the level; off stops it.
                let gain = if front.active_gal_music {
                    front.gal_music.as_ref()
                } else {
                    front.music_takes.as_ref()
                }
                .map_or(1.0, |(g, _)| *g);
                match front.music.as_mut() {
                    Some(m) if s.music_volume > 0.0 => {
                        m.set_volume(game::sounds::level_db(gain * s.music_volume), 0.05)
                    }
                    Some(_) => front.music = None,
                    None => front.music_replay = s.music_volume > 0.0,
                }
            }
            MenuAction::SetMouseSensitivity(v) => {
                s.mouse_sensitivity = v.clamp(
                    game::kbm::SENSITIVITY_RANGE.0,
                    game::kbm::SENSITIVITY_RANGE.1,
                )
            }
            MenuAction::SetPadLookSensitivity(v) => {
                s.pad_look_sensitivity = game::profile::clamp_pad_look(v)
            }
            MenuAction::ToggleFlightControls => s.flight_controls = s.flight_controls.toggled(),
            MenuAction::ToggleTerrainLod => s.terrain_lod = !s.terrain_lod,
            MenuAction::ToggleHardShadows => s.hard_shadows = !s.hard_shadows,
            MenuAction::ToggleSceneSoftness => s.scene_softness = !s.scene_softness,
            MenuAction::ToggleInvertY => s.invert_y = !s.invert_y,
            MenuAction::SetGraphicsTier(i) => {
                s.set_graphics_tier(game::graphics_tier::GraphicsTier::from_index(i as usize))
            }
            MenuAction::CycleInputIcons(dir) => s.input_icons = s.input_icons.cycled(dir),
            MenuAction::ToggleViewpoint => s.viewpoint = s.viewpoint.toggled(),
            // Issue #194: the Splitscreen page, from the Splitscreen mode list.
            MenuAction::SetSplitTwoPlayer(_)
            | MenuAction::MoveSplitScreen { .. }
            | MenuAction::SetSplitNameTags(_)
            | MenuAction::SetSplitHudSize(_) => {
                super::menu_actions::apply_split_setting(
                    &mut s.splitscreen,
                    a,
                    party_seated(front.party.owners()),
                );
            }
        }
        if matches!(a, MenuAction::SetRumble(_)) {
            game::rumble::preview(
                self.gilrs.as_mut(),
                &self.active_pad,
                &mut self.rumble_effect,
                s.rumble_strength,
            );
        }
        self.kbm.follow(&self.profile.settings);
        self.refresh_context_bindings();
        if let Err(e) = self.profile.save() {
            eprintln!("profile autosave failed: {e:#}");
        }
    }
}
