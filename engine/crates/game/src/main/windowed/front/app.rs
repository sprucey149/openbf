//! App-side shell battle movies, controls editor capture/stepping, and shell music playback.

use super::{
    App, Binding, Camera, Capture, FrontShell, Layout, CANCEL_HOLD, CONTROL_COMMAND_ROWS,
    PAD_BUTTONS,
};
use ui::shell_feel::MenuSound;

impl App {
    /// The Players screen's seats' names for the Splitscreen page's rows (issue #194 B22,
    /// `MenuModel::split_names`): P1 the current profile, a further seat its Ready or lent
    /// profile, through the single-player name filter; `None` for an open, picking or unnamed
    /// seat.
    pub fn party_seat_names(
        &self,
        party: &game::local_seats::Party<gilrs::GamepadId>,
    ) -> [Option<String>; 4] {
        use game::local_seats::SeatProfile;
        std::array::from_fn(|seat| {
            let name = match party.profile(seat) {
                SeatProfile::Host => Some(self.profile.name.as_str()),
                SeatProfile::Ready(p) => Some(p.name.as_str()),
                SeatProfile::Lent(_) => self.split_profiles[seat].as_ref().map(|p| p.name.as_str()),
                SeatProfile::Open | SeatProfile::Picking(_) => None,
            };
            name.and_then(|n| super::single_player_name(false, n))
        })
    }

    pub fn queue_battle_movies(&mut self) {
        if !self.in_battle() || self.netplay.is_some() {
            return;
        }
        let clips = self
            .walk
            .as_mut()
            .and_then(|(walk, _)| walk.campaign.as_mut())
            .map_or_else(Vec::new, |campaign| campaign.take_movies());
        if !clips.is_empty() {
            self.front
                .get_or_insert_with(|| FrontShell::new(&self.assets_dir))
                .cutscenes
                .extend(clips);
        }
    }

    pub fn battle_movie_pending(&self) -> bool {
        self.in_battle() && self.front.as_ref().is_some_and(|f| !f.cutscenes.is_empty())
    }

    pub fn redraw_battle_movie(&mut self, dt: f32) -> anyhow::Result<()> {
        let edges = self.menu_edges();
        self.kbm.drop_taps();
        self.kbm.clear_look();
        game::pause::hold_for_resume(&mut self.resume_gate);
        let Some(front) = self.front.as_mut() else {
            return Ok(());
        };
        if (edges & (16 | 32 | 64 | game::kbm::MENU_NORTH)) != 0
            && front.movie.as_ref().is_some_and(|m| m.shown)
        {
            front.skip_cutscene();
        }
        let (frame, shown) = front.step_cutscene_movie(
            dt,
            self.audio.as_mut(),
            self.profile.settings.dialogue_volume,
        );
        if let (Some(r), Some(hud)) = (self.renderer.as_mut(), self.hud_view.as_mut()) {
            if let Some((rgba, w, h)) = frame {
                hud.set_movie_frame(rgba, w, h);
            }
            let (w, h) = r.size();
            hud.update_cutscene([w, h], shown);
            r.render_with_overlay(
                &Camera::default(),
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, target, size| hud.paint(dev, q, enc, target, size)),
            )?;
        }
        Ok(())
    }
    /// Session Options were left (`push_prefs`): AI Difficulty is the
    /// profile's tier, saved.
    pub fn keep_session_prefs(&mut self, options: &ui::shell::SessionOptions) {
        self.profile.settings.difficulty = game::shell_ia::port_difficulty(options.difficulty);
        self.profile.settings.team_size_pct = options.con_numbots as u32;
        self.profile.settings.reinforcement_pct = options.con_mult as u32;
        if let Err(e) = self.profile.save() {
            eprintln!("profile autosave failed: {e:#}");
        }
    }

    /// Close Options, the Controls editor and the name keyboard: left open
    /// under a battle or the lobby they would take its keys unseen. A change
    /// not finished with Back is dropped.
    pub(in crate::windowed) fn close_overlays(&mut self) {
        self.controls = None;
        if let Some(front) = self.front.as_mut() {
            front.settings = None;
            front.save_name = None;
            front.gc_naming = None;
            front.renaming_profile = None;
            front.name_input = Default::default();
        }
    }

    pub fn activate_control_row(&mut self, row: usize) -> Option<MenuSound> {
        let controls = self.controls.as_mut()?;
        if controls.capture.is_some() {
            return None;
        }
        controls.cursor = row;
        match row {
            0 => {
                if let Some(first) = controls.missing() {
                    controls.cursor = CONTROL_COMMAND_ROWS + first;
                    controls.message = Some("Assign every action before leaving this page".into());
                    return Some(MenuSound::Error);
                }
                let controls = self.controls.take()?;
                if controls.original == controls.layout.complete() {
                    return Some(MenuSound::Exit);
                }
                // Issue #194 (B10): a split player's page writes their own seat's profile.
                let seat = controls.seat;
                let profile = match seat {
                    0 => Some(&mut self.profile),
                    _ => self.split_profiles.get_mut(seat).and_then(Option::as_mut),
                };
                let Some(profile) = profile else {
                    return Some(MenuSound::Exit);
                };
                let settings = &mut profile.settings;
                match controls.layout {
                    Layout::Keyboard(items) => {
                        let mut saved: Vec<_> = items.into_iter().flatten().collect();
                        if controls.context == ui::menu::ControlContext::General
                            && saved
                                == game::control_layout::keyboard_defaults(
                                    ui::menu::ControlContext::General,
                                    &settings.keyboard_bindings,
                                )
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                        {
                            saved.clear();
                        }
                        settings.keyboard_layouts.set(controls.context, saved);
                    }
                    Layout::Gamepad(items) => {
                        let mut saved: Vec<_> = items.into_iter().flatten().collect();
                        if controls.context == ui::menu::ControlContext::General
                            && saved
                                == game::control_layout::gamepad_defaults(
                                    ui::menu::ControlContext::General,
                                    &settings.controller_bindings,
                                )
                                .into_iter()
                                .flatten()
                                .collect::<Vec<_>>()
                        {
                            saved.clear();
                        }
                        settings.gamepad_layouts.set(controls.context, saved);
                    }
                }
                if let Err(e) = profile.save() {
                    eprintln!("profile autosave failed: {e:#}");
                }
                if seat != 0 {
                    // Their pad table is rebuilt from the new layouts on its next sample.
                    if let Some(split) = self.split.as_mut() {
                        let n = split.inputs.len();
                        if let Some(k) =
                            (0..n).find(|&k| super::split::profile_seat(&split.seats, k) == seat)
                        {
                            split.inputs[k].relayout();
                        }
                    }
                }
                self.refresh_context_bindings();
                self.kbm.release_keys();
                self.sprint_latch = input::SprintLatch::default();
                Some(MenuSound::Exit)
            }
            1 => {
                controls.layout = if controls.keyboard() {
                    Layout::Keyboard(game::control_layout::keyboard_defaults(
                        controls.context,
                        &game::kbm::Bindings::default(),
                    ))
                } else {
                    Layout::Gamepad(game::control_layout::gamepad_defaults(
                        controls.context,
                        &input::Mapping::default(),
                    ))
                };
                controls.original.clear();
                controls.message = Some("Default bindings restored".into());
                Some(MenuSound::Accept)
            }
            _ => {
                if row >= CONTROL_COMMAND_ROWS + controls.len() {
                    return None;
                }
                controls.message = None;
                controls.capture = Some(Capture {
                    row: row - CONTROL_COMMAND_ROWS,
                    ready: false,
                    controller: None,
                    candidate: None,
                });
                Some(MenuSound::Accept)
            }
        }
    }

    pub fn reset_control_device(&mut self) {
        if let Some(capture) = self.controls.as_mut().and_then(|c| c.capture.as_mut()) {
            if capture.controller.take().is_some() {
                capture.ready = false;
                capture.candidate = None;
            }
        }
    }

    pub fn step_controls(&mut self, input: ui::menu::MenuInput) -> Option<MenuSound> {
        // Split: the pad of the player whose profile the page edits captures, even when the
        // menu has passed to someone else (issue #194 B10, `App::controls_pad`).
        let owner = self.controls_pad();
        let controls = self.controls.as_mut()?;
        let keyboard = controls.keyboard();
        if let Some(capture) = controls.capture.as_mut() {
            let now = std::time::Instant::now();
            if capture
                .candidate
                .is_some_and(|(_, start)| now.duration_since(start) >= CANCEL_HOLD)
            {
                return Some(controls.cancel("Binding change cancelled"));
            }
            if keyboard {
                return None;
            }
            let pad = self.gilrs.as_ref().and_then(|g| match owner {
                Some(Some(id)) => g.connected_gamepad(id).map(|p| (id, p)),
                // Split: the player whose profile this is has no pad; nobody else's captures.
                Some(None) => None,
                None => input::active_gamepad(g, &self.active_pad),
            });
            let Some((id, pad)) = pad else {
                return Some(controls.cancel("Controller disconnected; binding unchanged"));
            };
            if capture.controller != Some(id) {
                capture.controller = Some(id);
                capture.ready = false;
                capture.candidate = None;
            }
            if input::is_down(&pad, gilrs::Button::Start) {
                return Some(controls.cancel("Binding change cancelled"));
            }
            let pressed = PAD_BUTTONS
                .iter()
                .copied()
                .find(|&b| input::is_down(&pad, b));
            if !capture.ready {
                capture.ready = pressed.is_none();
                return None;
            }
            if let Some((Binding::Gamepad(button), _)) = capture.candidate {
                if !input::is_down(&pad, button) {
                    return Some(controls.assign(Binding::Gamepad(button)));
                }
            } else if let Some(button) = pressed {
                capture.candidate = Some((Binding::Gamepad(button), now));
            }
            return None;
        }

        let count = CONTROL_COMMAND_ROWS + controls.len();
        let from = controls.cursor;
        if input.up {
            controls.cursor = (controls.cursor + count - 1) % count;
        }
        if input.down {
            controls.cursor = (controls.cursor + 1) % count;
        }
        let cursor = controls.cursor;
        if input.back || input.confirm {
            return self.activate_control_row(if input.back { 0 } else { cursor });
        }
        (from != cursor).then_some(MenuSound::Select)
    }

    pub(in crate::windowed) fn controls_model(
        &self,
        icons: ui::input_icons::Icons,
    ) -> Option<ui::menu::MenuModel> {
        let controls = self.controls.as_ref()?;
        let mut labels = vec![
            ("Back".into(), String::new()),
            ("Restore defaults".into(), String::new()),
        ];
        // Split: the editing seat's own icon choice on their own pad (issue #194 B10).
        let set = self
            .editor_icon_set(controls.seat)
            .unwrap_or_else(|| self.icon_device.set(self.profile.settings.input_icons));
        let values = match &controls.layout {
            Layout::Keyboard(items) => items
                .iter()
                .map(|t| t.map(game::control_layout::keyboard_name))
                .collect::<Vec<_>>(),
            Layout::Gamepad(items) => items
                .iter()
                .map(|t| t.map(|b| game::control_layout::gamepad_name(b, set)))
                .collect(),
        };
        labels.extend(
            game::control_layout::actions(controls.context, controls.keyboard())
                .into_iter()
                .zip(values)
                .map(|(a, value)| (a.name.into(), value.unwrap_or_else(|| "Unassigned".into()))),
        );
        Some(ui::menu::MenuModel {
            bindings: Some(ui::menu::BindingRows {
                title: controls.context.title(),
                labels,
                capture: controls.capture.is_some(),
                message: controls.message.clone(),
            }),
            cursor: controls.cursor,
            icons,
            ..Default::default()
        })
    }

    pub fn play_binding_sound(&mut self, sound: MenuSound) {
        if matches!(self.screen, super::Screen::Shell) {
            if let Some(front) = self.front.as_mut() {
                front.cue(sound);
            }
        } else if let Some(sounds) = self.sounds.as_mut() {
            sounds.play_2d(self.audio.as_mut(), sound.name());
        }
    }

    pub fn capture_keyboard(&mut self, event: &winit::event::WindowEvent) -> bool {
        use game::kbm::Trigger;
        use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
        use winit::keyboard::{KeyCode, PhysicalKey};
        let Some(controls) = self.controls.as_mut() else {
            return false;
        };
        let keyboard = controls.keyboard();
        let Some(capture) = controls.capture.as_mut() else {
            return false;
        };
        if matches!(event, WindowEvent::Focused(false)) {
            controls.cancel("Binding change cancelled on focus loss");
            return false;
        }
        let (trigger, state) = match event {
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return keyboard;
                };
                if code == KeyCode::Escape && event.state.is_pressed() {
                    let sound = controls.cancel("Binding change cancelled");
                    self.play_binding_sound(sound);
                    return true;
                }
                (Trigger::Key(code), event.state)
            }
            WindowEvent::MouseInput { state, button, .. } => (Trigger::Mouse(*button), *state),
            WindowEvent::MouseWheel { delta, .. } if keyboard => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                if y != 0.0 {
                    let trigger = if y > 0.0 {
                        Trigger::WheelUp
                    } else {
                        Trigger::WheelDown
                    };
                    let sound = controls.assign(Binding::Keyboard(trigger));
                    self.play_binding_sound(sound);
                }
                return true;
            }
            _ => return false,
        };
        if !keyboard {
            return false;
        }
        if state == ElementState::Pressed {
            if capture.candidate.is_none()
                && !matches!(event, WindowEvent::KeyboardInput { event, .. } if event.repeat)
            {
                capture.candidate = Some((Binding::Keyboard(trigger), std::time::Instant::now()));
            }
        } else if let Some((Binding::Keyboard(candidate), start)) = capture.candidate {
            if trigger == candidate {
                capture.candidate = None;
                let sound = if start.elapsed() >= CANCEL_HOLD {
                    controls.cancel("Binding change cancelled")
                } else {
                    controls.assign(Binding::Keyboard(trigger))
                };
                self.play_binding_sound(sound);
            }
        }
        true
    }

    /// The shell music (`ifs_start` sets `shell_soundtrack`, ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§2): a random
    /// take each time with the shell's gap between them, at its gain x the
    /// `shellmusic` bus x the profile's level (re-bf2-menus ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§4.4, menuref
    /// ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â§9.3.9). Every menu screen's frame runs it, the LAN lobby's too
    /// (issue #128), so the takes follow one another for as long as the
    /// menus are up.
    pub fn step_shell_music(&mut self, front: &mut FrontShell, dt: f32) {
        let now = std::time::Instant::now();
        let wall = front
            .music_clock
            .replace(now)
            .map_or(0.0, |t| now.duration_since(t).as_secs_f32());
        let due = front.music_due(dt, wall);
        if let (Some(k), Some((gain, takes)), Some(audio)) =
            (due, &front.music_takes, self.audio.as_mut())
        {
            let level = self.profile.settings.music_volume;
            front.music = None;
            if level > 0.0 {
                front.music = audio
                    .play_stream(
                        takes[k].clone(),
                        game::sounds::level_db(gain * level),
                        false,
                    )
                    .map_err(|e| eprintln!("shell music: {e:#}"))
                    .ok();
            }
        }
    }
}
