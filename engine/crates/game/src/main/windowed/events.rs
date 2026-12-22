//! Native window lifecycle and event dispatch for the application.

#[path = "events/battle_input.rs"]
mod battle_input;
#[path = "events/battle_step.rs"]
mod battle_step;
#[path = "events/render.rs"]
mod render_pass;

use super::spawn_feedback::draw_snapshot_notice;
use super::tick_hook::{TickHook, TickState};
use super::{
    apply_pause_action, autopilot_pad, career, front, hud_model_for_view, lan, menu_actions, mouse,
    note_sounds, rain_splashes, record_round, spawn_model, split, start_take, stats_pages,
    walk_draws, window_attributes, window_size_env, world_objective_draws, xr, App, Arc,
    CloseReason, DrawCmd, PadState, Screen, CLEAR,
};
use core::fmath::FloatExt;

// The six low menu-edge bits (`game::kbm::menu_key` / `menu_bits`): D-pad and
// arrows, Cross, Back and Start. `game::kbm` names the higher shoulder / face
// bits (MENU_L1, MENU_SQUARE, MENU_DETAILS, ...) but not these, so event
// dispatch names them here instead of repeating magic numbers.
const MENU_UP: u32 = 1;
const MENU_DOWN: u32 = 2;
const MENU_CONFIRM: u32 = 16;
const MENU_BACK: u32 = 32;
const MENU_START: u32 = 64;

/// The in-battle scoreboard of `walk` (LAN §5b, `game::round_stats::scoreboard`):
/// every human by the feed's names (`App.names`: the profile, the split seats'
/// profiles or the LAN session names; issue #194 B4), and a LAN round gives
/// them a ping; single player has no Ping column.
fn scoreboard_model(
    walk: &game::walk::WalkSim,
    feed: &game::event_feed::EventFeed,
    titles: [String; 2],
    net: Option<&lan::NetplaySession>,
) -> ui::scoreboard::Scoreboard {
    let roster = net.map(|n| n.roster()).unwrap_or_default();
    scoreboard_of(walk, feed, titles, net.map(|_| roster.as_slice()))
}

/// [`scoreboard_model`] from the roster alone (`None` off LAN), for tests.
pub(super) fn scoreboard_of(
    walk: &game::walk::WalkSim,
    feed: &game::event_feed::EventFeed,
    titles: [String; 2],
    roster: Option<&[game::netplay::lobby::LobbyPlayer]>,
) -> ui::scoreboard::Scoreboard {
    use ui::scoreboard::Ping;
    let sim = &walk.sim;
    let net = roster;
    let roster = roster.unwrap_or_default();
    let unit = |i: usize| feed.unit_name(sim, sim.handle(i));
    let ping = |slot: u8| match roster.iter().find(|p| p.slot == slot) {
        Some(p) => p.ping_ms.map_or(Ping::Host, Ping::Ms),
        None => Ping::None,
    };
    let ping: Option<&dyn Fn(u8) -> Ping> = net.map(|_| &ping as &dyn Fn(u8) -> Ping);
    game::round_stats::scoreboard(sim, feed.round(), walk.player, &unit, titles, ping)
}

/// The drawn view back after the draw lists: a LAN peer's prediction and
/// blend, or the single-player blend (issue #168).
fn draw_out(netplay: &mut Option<lan::NetplaySession>, walk: &mut game::walk::WalkSim) {
    match netplay.as_mut() {
        Some(n) => n.view.draw_out(walk),
        None => walk.blend_out(),
    }
}

impl App {
    /// One console line per change of the window's size, display scale or
    /// frame size (issue #168: both Windows guests of the first VPN
    /// playtest saw the menus off their art; the next report says what
    /// their windows were). Called only once the renderer has its size
    /// (opened, resized, a frame), never from a scale change itself, whose
    /// new inner size would print against the frame before its resize.
    fn note_window_size(&mut self, why: &str) {
        let (Some(w), Some(r)) = (&self.window, &self.renderer) else {
            return;
        };
        let inner = w.inner_size();
        let now = (inner.width, inner.height, w.scale_factor(), r.size());
        if self.window_note != Some(now) {
            self.window_note = Some(now);
            println!(
                "window: {why}: inner {}x{}, scale {:.2}, frame {}x{}",
                now.0, now.1, now.2, now.3 .0, now.3 .1
            );
        }
    }
}

impl winit::application::ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if self.window.is_some() || self.closing {
            return;
        }
        // Issue #172: the saved display mode, unless a size is forced.
        self.display.exclusive = super::display::exclusive_supported(event_loop);
        self.display.forced = window_size_env().is_some();
        let mode = self.shown_window_mode();
        let fullscreen = super::display::fullscreen_for(
            mode,
            event_loop
                .primary_monitor()
                .or_else(|| event_loop.available_monitors().next()),
            self.display.exclusive,
        );
        let window = Arc::new(
            event_loop
                .create_window(game::icon::identify(
                    window_attributes(window_size_env(), fullscreen),
                    &self.data_dir,
                ))
                .expect("create window"),
        );
        self.display_opened(mode);
        self.idle = Some(super::idle::IdleInhibit::new(&window));
        let mut renderer = match self.renderer_for_window(window.clone()) {
            Ok(renderer) => {
                crate::extensions_host::clear_startup_error(&self.data_dir);
                renderer
            }
            Err(error) => {
                self.failure = Some(error);
                self.window = None;
                event_loop.exit();
                return;
            }
        };
        self.overlay = Some(ui::overlay::EguiOverlay::new(
            &window,
            renderer.device(),
            renderer.surface_format(),
        ));
        // Every egui text in the menu face (`ui::typography`).
        if let Some(overlay) = &self.overlay {
            let face = game::hud_feed::menu_face(&self.assets_dir);
            ui::typography::face::install(overlay.ctx(), &face);
        }
        window.set_cursor(winit::window::CursorIcon::Default);
        if let Some(overlay) = &mut self.overlay {
            overlay.set_window_cursor(mouse::menu_cursor(event_loop, window.scale_factor()));
            if let Some((rgba, side, hot)) = mouse::software_cursor(window.scale_factor()) {
                overlay.set_software_cursor(rgba, side, hot);
            }
        }
        self.focused = window.has_focus();
        let Some(map) = self.map.clone() else {
            // Shell start: no map yet; a LAN launch waits for its round.
            if self.netplay.is_some() {
                self.screen = Screen::NetWait;
            } else {
                self.begin_shell();
            }
            self.window = Some(window);
            self.renderer = Some(renderer);
            self.note_window_size("opened");
            self.last = std::time::Instant::now();
            return;
        };
        game::assets::scope_overlays_to_map(&map);
        let preload = game::assets::prefetch::load_key(&map, &self.mode);
        let warm = std::thread::Builder::new()
            .name("loading-prefetch".into())
            .spawn({
                let key = preload.clone();
                move || game::assets::prefetch::warm(&key)
            });
        let sound_banks = self
            .setup
            .mission
            .as_ref()
            .map(|m| m.sound.clone())
            .unwrap_or_default();
        self.sounds = game::sounds::SoundLib::load_with_fallback(&map, &sound_banks);
        self.sync_audio_levels();
        self.music_voice = None;
        if let Some(sl) = &self.sounds {
            println!(
                "sound library loaded ({})",
                if sl.has("all_weap_inf_rifle_fire") || sl.has("rep_weap_inf_rifle_fire") {
                    "weapon set present"
                } else {
                    "weapon set partial"
                }
            );
        }
        let layers = self
            .setup
            .mission
            .as_ref()
            .map(|m| m.layers.clone())
            .unwrap_or_default();
        let kills = self
            .setup
            .mission
            .as_ref()
            .map(|m| m.scene_kills().to_vec())
            .unwrap_or_default();
        if let Ok(n) = warm.map(|h| h.join().unwrap_or(0)) {
            println!("loading: prefetch key={preload} decoded={n}");
        }
        let _preload = game::assets::prefetch::record(&preload);
        let _parsed = game::classdb::parsed::keep();
        match super::super::battle::load_and_upload_with_layers(
            &mut renderer,
            &map,
            &self.mode,
            &layers,
            &kills,
        ) {
            Ok((gpu, scene)) => {
                if self.walk_requested {
                    let (walk, cube) = match self.battle_resources(&mut renderer, &scene, None) {
                        Ok(resources) => resources,
                        Err(error) => {
                            eprintln!("failed to start battle: {error:#}");
                            self.request_close(super::CloseReason::Error);
                            return;
                        }
                    };
                    if let Err(e) = self.profile.save() {
                        eprintln!("profile autosave failed: {e:#}");
                    }
                    println!(
                        "profile '{}': {} rounds, {} kills / {} deaths",
                        self.profile.name,
                        self.profile.career.rounds,
                        self.profile.career.kills,
                        self.profile.career.deaths
                    );
                    let mut walk = walk;
                    let lan_seats = self.lan_split_seats(&walk);
                    self.split = super::split::seat(
                        &mut walk,
                        self.setup.mission.as_ref(),
                        lan_seats.as_deref(),
                        self.profile.settings.viewpoint,
                        self.split_party.as_ref(),
                    );
                    self.say_split_seat_failed(&walk);
                    self.install_seat_profiles(&mut walk);
                    self.name_split_players(&walk);
                    self.walk = Some((walk, cube));
                    self.start_frame_record();
                }
                self.gpu = Some(gpu);
            }
            Err(e) => {
                eprintln!("failed to load map: {e:#}");
                self.request_close(super::CloseReason::Error);
                return;
            }
        }
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.note_window_size("opened");
        self.last = std::time::Instant::now();
    }

    /// A close asked for during the events (a Quit, a failure, the
    /// console's close) runs here, once the events are handled.
    fn about_to_wait(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        if super::close::console_close_requested() {
            self.request_close(super::CloseReason::Console);
        }
        // A loading whose window gets no redraws still advances.
        if !self.closing && self.close_pending.is_none() {
            if let Err(error) = self.loading_unpainted() {
                eprintln!("render: {error:#}");
                self.request_close(super::CloseReason::Error);
            }
        }
        if let Some(reason) = self.close_pending.take() {
            self.close_now(event_loop, reason);
        }
    }

    fn exiting(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop) {
        self.idle = None;
        self.release_mouse();
    }

    fn device_event(
        &mut self,
        _event_loop: &winit::event_loop::ActiveEventLoop,
        _device: winit::event::DeviceId,
        event: winit::event::DeviceEvent,
    ) {
        if let winit::event::DeviceEvent::MouseMotion { delta } = event {
            self.last_input.raw_motion(delta.0, delta.1);
            self.kbm.motion(delta.0, delta.1);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        _id: winit::window::WindowId,
        event: winit::event::WindowEvent,
    ) {
        use winit::event::WindowEvent;
        if self.closing {
            return;
        }
        // First, before any screen's own key handling can take the event.
        if matches!(event, WindowEvent::CloseRequested) {
            self.close_now(event_loop, super::CloseReason::Window);
            return;
        }
        if game::input_icons::is_keyboard_or_mouse_use(&event) {
            self.icon_device.keyboard_or_mouse();
        }
        self.last_input.window_event(&event);
        // Issue #172: loading owns every other key.
        if matches!(self.screen, Screen::Loading) && self.display_hotkey(&event) {
            return;
        }
        if self.loading_window_event(&event) {
            return;
        }
        if self.profile_keyboard(&event) {
            return;
        }
        self.sync_binding_context();
        if self.capture_keyboard(&event) {
            if let WindowEvent::KeyboardInput { event, .. } = &event {
                if !event.state.is_pressed() {
                    if let winit::keyboard::PhysicalKey::Code(code) = event.physical_key {
                        self.keys_held &= !game::kbm::menu_key(code);
                        // Through the chord rule, so a Command, waiting or
                        // swallowed key released here leaves no state behind.
                        self.kbm.key_released(code, std::time::Instant::now());
                    }
                }
            }
            return;
        }
        if self.display_hotkey(&event) {
            return;
        }
        if let (Some(o), Some(w)) = (&mut self.overlay, &self.window) {
            let _ = o.on_window_event(w, &event);
        }
        if let WindowEvent::ScaleFactorChanged { scale_factor, .. } = &event {
            if let Some(overlay) = &mut self.overlay {
                overlay.set_window_cursor(mouse::menu_cursor(event_loop, *scale_factor));
                if let Some((rgba, side, hot)) = mouse::software_cursor(*scale_factor) {
                    overlay.set_software_cursor(rgba, side, hot);
                }
            }
        }
        self.mouse_window_event(&event);
        match event {
            WindowEvent::Focused(false) => {
                self.rumble_effect = None;
                self.keys_held = 0;
                self.keys_tapped = 0;
                self.prev_menu_buttons = 0;
            }
            // F9: the playtest black box writes its snapshot (dev mode).
            WindowEvent::KeyboardInput {
                event:
                    winit::event::KeyEvent {
                        physical_key:
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::F9),
                        state: winit::event::ElementState::Pressed,
                        repeat: false,
                        ..
                    },
                ..
            } => self.snapshot_requested = self.blackbox.is_some(),
            WindowEvent::KeyboardInput {
                event:
                    winit::event::KeyEvent {
                        physical_key:
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::F10),
                        state: winit::event::ElementState::Pressed,
                        repeat: false,
                        ..
                    },
                ..
            } if self.display_ext.is_some() => {
                if let Some(ext) = self.display_ext.as_mut() {
                    ext.recenter();
                }
            }
            // F7: the LAN net meter (issue #168; also Options → Network meter).
            WindowEvent::KeyboardInput {
                event:
                    winit::event::KeyEvent {
                        physical_key:
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::F7),
                        state: winit::event::ElementState::Pressed,
                        repeat: false,
                        ..
                    },
                ..
            } => {
                let s = &mut self.profile.settings;
                s.network_meter = !s.network_meter;
                if let Err(e) = self.profile.save() {
                    eprintln!("profile autosave failed: {e:#}");
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    winit::event::KeyEvent {
                        physical_key: winit::keyboard::PhysicalKey::Code(code),
                        state,
                        repeat,
                        ..
                    },
                ..
            } => {
                let bit = game::kbm::menu_key(code);
                if state == winit::event::ElementState::Pressed {
                    self.keys_held |= bit;
                    // The system's key repeat steps the arrows, never a
                    // confirm or a back; the shell repeats a held arrow at
                    // the PS2's rate itself (`ui::shell_feel::HoldRepeat`).
                    let shell = matches!(self.screen, Screen::Shell | Screen::Lobby);
                    let steps =
                        bit < 16 || bit & (game::kbm::MENU_NAV_UP | game::kbm::MENU_NAV_DOWN) != 0;
                    if !repeat || (steps && !shell) {
                        self.keys_tapped |= bit;
                    }
                } else {
                    self.keys_held &= !bit;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
                self.display_resized();
                self.note_window_size("resized");
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.begin_display_ext_frame() {
                    self.failure = Some(error);
                    event_loop.exit();
                    return;
                }
                // A scale change without a resize shows at its next frame.
                self.note_window_size("scale changed");
                let elapsed = self.last.elapsed().as_secs_f32();
                let dt = elapsed.fmin(0.1);
                self.last = std::time::Instant::now();
                let last_shell_ms = self.last_shell_ms.take();
                if matches!(self.screen, Screen::Loading) {
                    self.frame_seconds = 0.0;
                } else if self.frame_seconds == 0.0 {
                    self.frame_seconds = elapsed;
                } else {
                    self.frame_seconds +=
                        (elapsed - self.frame_seconds) * (elapsed * 3.0).fmin(1.0);
                }
                self.sync_audio_levels();
                self.queue_battle_movies();
                // The renderer's animation clock, for UV-scrolling materials
                // (a map's water). Wrapped so `uv + velocity * time` keeps
                // its f32 precision in a long session — see Renderer::time.
                let frozen = self.frozen();
                if let Some(r) = self.renderer.as_mut() {
                    (r.time, r.water_time) = render::advance_clocks(r.time, r.water_time, dt);
                    if matches!(self.screen, Screen::Battle) && !frozen {
                        let atmo = r.atmosphere_time.unwrap_or(0.0) + f64::from(dt);
                        r.atmosphere_time = Some(atmo);
                    }
                }

                if let Some(mode) = self.display.requested.take() {
                    self.set_window_mode(mode);
                }
                self.sync_grab();
                self.sync_pause_audio();
                let awake = super::idle::wants_idle_inhibit(self.in_battle(), self.paused);
                if let Some(idle) = self.idle.as_mut() {
                    idle.set(awake);
                }
                if matches!(self.screen, Screen::Shell) {
                    self.redraw_shell_timed(dt, elapsed, last_shell_ms);
                    self.finish_redraw(event_loop);
                    return;
                }
                if matches!(self.screen, Screen::Lobby) {
                    if let Err(error) = self.redraw_lobby(dt) {
                        eprintln!("render: {error:#}");
                        self.request_close(super::CloseReason::Error);
                        return;
                    }
                    self.finish_redraw(event_loop);
                    return;
                }
                if matches!(self.screen, Screen::NetWait) {
                    if let Err(error) = self.redraw_net_wait() {
                        eprintln!("render: {error:#}");
                        self.request_close(super::CloseReason::Error);
                        return;
                    }
                    self.finish_redraw(event_loop);
                    return;
                }
                if matches!(self.screen, Screen::Loading) {
                    if let Err(error) = self.redraw_loading() {
                        eprintln!("render: {error:#}");
                        self.request_close(super::CloseReason::Error);
                        return;
                    }
                    self.finish_redraw(event_loop);
                    return;
                }
                if self.battle_movie_pending() {
                    if let Err(error) = self.redraw_battle_movie(dt) {
                        eprintln!("render: {error:#}");
                        self.request_close(super::CloseReason::Error);
                    } else {
                        self.finish_redraw(event_loop);
                    }
                    return;
                }

                // Issue #168: the LAN session's events before the battle
                // frame borrows the walk (a new round leaves for loading).
                if self.netplay.is_some() {
                    self.net_idle();
                    if !matches!(self.screen, Screen::Battle) {
                        self.finish_redraw(event_loop);
                        return;
                    }
                    if self.netplay.as_ref().is_some_and(|n| n.ended_done()) {
                        self.quit_clicked = true;
                    }
                }
                if let Some(p) = self.frame_profile.as_mut() {
                    p.begin();
                }
                let mut extra: Vec<DrawCmd> = Vec::new();
                let mut skinned: Vec<render::SkinnedDrawCmd> = Vec::new();
                let mut see = game::camera_collide::SeeThrough::default();
                // The loaded map's own clear colour (its fog, where it authors
                // fog); the shell and the pre-map screens keep the default.
                let clear = self.gpu.as_ref().map_or(CLEAR, |g| g.clear);
                let mut hud: Option<ui::hud::HudModel> = None;
                let mut credits_handoff = false;
                let mut spawn: Option<ui::spawn::SpawnModel> = None;
                // A death camera or a dead rider's held seat view is up.
                let icons = self.current_icons();
                // Debug splitscreen (`--local-players`, issue #194): the views' cells in the
                // window. `None` for every ordinary game, and then no line below changes.
                let split_cells = self.split_cells();
                let split_on = split_cells.is_some();
                let split_keyboard = self
                    .split
                    .as_ref()
                    .is_some_and(|s| s.seats.keyboard_player().is_some());
                // The local player on the keyboard and mouse (0 when not split): the mouse's look
                // preview below is view 0's only when it is theirs.
                let keyboard_seat = self.keyboard_seat();
                // Players whose controller is gone: their cells show the notice, and nothing of
                // theirs is read (`WalkSim::is_suspended`).
                let mut view_away: Vec<bool> = self.away_flags();
                // Split: each player's own HUD model, by local index (`None` for a player who
                // is away). Presentation only; the scoring feed is `self.feed` alone.
                let mut split_models: Vec<Option<ui::hud::HudModel>> = Vec::new();
                // Split: whether each view's spawn screens are up (issue #194 B8: no name tags
                // there), by local index; view 0's is `spawn` itself.
                let mut split_spawn_up: Vec<bool> = Vec::new();
                let view_aspect = split_cells
                    .as_ref()
                    .map(|c| c[0][2] as f32 / c[0][3].max(1) as f32);
                // Split: what the HUD models project onto, the cell's 4:3 band
                // (`game::split_layout::ui_rect`, the part of the widened field the unwidened
                // camera covers; `ui::hud_draw::Frame::cell`'s `proj`), not the cell, which
                // `view_aspect` stays for `fit_fov_y`.
                let band_aspect = split_cells.as_ref().map(|c| {
                    let band = game::split_layout::ui_rect(c[0]);
                    band[2] as f32 / band[3].max(1) as f32
                });
                let mut menu: Option<ui::menu::MenuModel> = None;
                let mut edges = if self.walk.is_some() {
                    self.menu_edges()
                } else {
                    0
                };
                // Split at the round's end: each player's own menu edges, for their own stats
                // pages (issue #194 B9). Empty otherwise. Read every split frame so a button
                // held as the round ends is not a fresh press on its first frame.
                let seat_edges = if split_on {
                    let edges = self.seat_menu_edges();
                    let ended = self
                        .walk
                        .as_ref()
                        .is_some_and(|(w, _)| w.sim.outcome.is_some());
                    if ended {
                        edges
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                let campaign_browser = self.netplay.is_none()
                    && self.walk.as_ref().is_some_and(|(w, _)| {
                        w.campaign.is_some()
                            && w.sim.outcome.is_none()
                            && w.sim.units[w.player.index as usize].alive
                    });
                if !campaign_browser {
                    self.campaign_map = None;
                }
                if campaign_browser && !self.paused {
                    let popup = self
                        .walk
                        .as_ref()
                        .and_then(|(w, _)| w.campaign.as_ref())
                        .is_some_and(|c| c.popup().is_some());
                    let close = game::kbm::MENU_MAP | MENU_START | MENU_BACK;
                    if self.campaign_map.is_some() && edges & close != 0 {
                        self.campaign_map = None;
                        if popup {
                            if let Some(c) =
                                self.walk.as_mut().and_then(|(w, _)| w.campaign.as_mut())
                            {
                                c.close_popup();
                            }
                        }
                        self.kbm.clear_look();
                        edges &= !close;
                    } else if !popup && edges & game::kbm::MENU_MAP != 0 {
                        if let Some(c) = self.walk.as_ref().and_then(|(w, _)| w.campaign.as_ref()) {
                            self.campaign_map = Some(
                                c.objectives()
                                    .iter()
                                    .rposition(|o| o.state == 2)
                                    .unwrap_or(0),
                            );
                            self.kbm.clear_look();
                        }
                    } else if !popup {
                        if let (Some(selected), Some(c)) = (
                            self.campaign_map.as_mut(),
                            self.walk.as_mut().and_then(|(w, _)| w.campaign.as_mut()),
                        ) {
                            if edges & MENU_UP != 0 {
                                *selected = selected.saturating_sub(1);
                            }
                            if edges & MENU_DOWN != 0 {
                                *selected =
                                    (*selected + 1).min(c.objectives().len().saturating_sub(1));
                            }
                            if edges & (MENU_CONFIRM | game::kbm::MENU_DETAILS) != 0 {
                                c.show_details(*selected);
                                edges &= !(MENU_CONFIRM | game::kbm::MENU_DETAILS);
                            } else if edges & (game::kbm::MENU_SQUARE | game::kbm::MENU_HINTS) != 0
                            {
                                c.show_hint();
                                edges &= !(game::kbm::MENU_SQUARE | game::kbm::MENU_HINTS);
                            }
                        }
                    }
                }
                if let Some(sounds) = self.sounds.as_mut() {
                    sounds.advance_menu_clock(elapsed);
                }
                // Split: Start from an unseated pad opens nothing; the opener owns the menu.
                let opener = split_on.then(|| self.pause_opener(self.key_menu_edges & 64 != 0));
                let start = edges & 64 != 0 && (self.paused || !matches!(opener, Some(None)));
                if self.walk.is_some() && self.controls.is_none() && start {
                    if !self.pause_menu.class_picker {
                        self.paused = !self.paused;
                        if self.paused {
                            self.pause_owner = opener.flatten();
                            // Esc with nobody on the keyboard: it opens the menu as the lowest
                            // seat still here (`split::free_keyboard_opener`), the keyboard keeps
                            // driving it, and the menu says the keyboard did.
                            let by_keys = self.key_menu_edges & 64 != 0
                                && self
                                    .split
                                    .as_ref()
                                    .is_some_and(|s| s.seats.keyboard_player().is_none());
                            self.pause_opened_by = self.pause_owner.map(|o| (o, by_keys));
                        }
                    }
                    self.pause_menu.reset();
                    self.shell_pointer.take_frame();
                    self.shell_pointer.take_wheel();
                    // Start opens the pause menu with the accept click
                    // (menuref "In battle").
                    if self.paused {
                        if let Some(sl) = self.sounds.as_mut() {
                            sl.play_2d(
                                self.audio.as_mut(),
                                ui::shell_feel::MenuSound::Accept.name(),
                            );
                        }
                    }
                }
                if !self.paused {
                    self.pause_owner = None;
                    self.pause_opened_by = None;
                }
                self.sync_grab();
                self.sync_pause_audio();
                // Split draws the same Game Menu as single player, over the whole window
                // (`game::split_ui`).
                let native_pause = self.hud_view.as_ref().is_some_and(|v| v.can_draw_pause());
                // Split: each player's own prompt icons, and the menu's are its opener's.
                let split_icons = if split_on {
                    self.split_icons()
                } else {
                    Vec::new()
                };
                // Split: the Game Menu's opener, whose profile its rows edit, and its driver now,
                // whose pad drives it and whose icons it shows (they differ once the opener's pad
                // is gone, `split::menu_driver`).
                let menu_owner = self
                    .pause_opened_by
                    .map(|(o, _)| o)
                    .or(self.pause_owner)
                    .filter(|_| split_on && self.paused);
                let menu_driver = self.pause_owner.filter(|_| split_on && self.paused);
                // Split: the mouse is the keyboard player's; the egui fallback menu's clicks
                // count only when the keyboard drives the menu (issue #194 B10).
                let egui_pointer_ok = !split_on || split_keyboard && self.pause_keyboard_drives();
                // Split: the Game Menu's opener (the keyboard's player when the menu opened some
                // other way, a lost focus).
                let split_pause_owner = self.pause_owner.unwrap_or_else(|| self.keyboard_seat());
                // A LAN round's Game Menu covers only its opener's cell (issue #194 B20).
                let lan_menu_view = self.lan_menu_view();
                let lan_menu_cell = lan_menu_view
                    .and_then(|v| split_cells.as_ref().and_then(|c| c.get(v).copied()));
                let icons = match menu_driver.and_then(|o| split_icons.get(o)) {
                    Some(i) if self.paused => *i,
                    _ => icons,
                };
                let mut binding_menu = self.controls.is_some();
                if binding_menu {
                    let pointer = self.shell_pointer.take_frame();
                    // A click on a button prompt presses the button it names.
                    let prompt = pointer
                        .filter(|(_, click)| *click && native_pause)
                        .and_then(|(point, _)| self.hud_view.as_ref()?.pause_prompt_at(point));
                    let pressed = |p| prompt == Some(p);
                    let input = ui::menu::MenuInput {
                        up: edges & 1 != 0,
                        down: edges & 2 != 0,
                        confirm: edges & 16 != 0 || pressed(ui::hud_draw::PromptPress::Accept),
                        back: edges & 32 != 0 || pressed(ui::hud_draw::PromptPress::Back),
                        ..Default::default()
                    };
                    let mut sound = self.step_controls(input);
                    let wheel = self.shell_pointer.take_wheel();
                    // The list's view eases every frame it is open: the
                    // paused branch below is skipped while it is.
                    let model = self
                        .controls_model(icons)
                        .filter(|_| !input.back && native_pause);
                    let size = self.renderer.as_ref().map(|r| {
                        let (w, h) = r.size();
                        [w as f32, h as f32]
                    });
                    let anim = &self.pause_menu.animation;
                    let row = super::front::hover::hovered(model.as_ref(), anim, pointer, size);
                    let hover = self.focus_control_row(row);
                    sound = hover.or(sound);
                    let model = if hover.is_some() {
                        self.controls_model(icons)
                            .filter(|_| !input.back && native_pause)
                    } else {
                        model
                    };
                    let click = pointer.and_then(|(point, down)| down.then_some(point));
                    if let Some(row) = game::pause::binding_list_frame(
                        model.as_ref(),
                        &mut self.pause_menu.animation,
                        wheel,
                        click,
                        size,
                        dt,
                    ) {
                        sound = self.activate_control_row(row).or(sound);
                    }
                    if let (Some(sound), Some(lib)) = (sound, self.sounds.as_mut()) {
                        lib.play_2d(self.audio.as_mut(), sound.name());
                    }
                    menu = self.controls_model(icons);
                }
                let mut stereo_view = None;
                // A mission popup holds single player (`FUN_0038c7a0` sets
                // `DAT_00600b44`) until the player presses to continue
                // (`FUN_0038cb28`); the frame's audio runs on under it.
                let campaign_popup_up = self.netplay.is_none()
                    && self.walk.as_ref().is_some_and(|(w, _)| {
                        w.sim.outcome.is_none()
                            && w.campaign.as_ref().is_some_and(|c| c.popup().is_some())
                    });
                let popup_up =
                    campaign_popup_up || self.campaign_map.is_some() || self.round_end_held();
                if campaign_popup_up && !self.paused && edges & 16 != 0 {
                    if let Some((w, _)) = self.walk.as_mut() {
                        if let Some(c) = w.campaign.as_mut() {
                            c.dismiss_popup(&mut w.sim);
                        }
                    }
                    if let Some(sl) = self.sounds.as_mut() {
                        sl.play_2d(
                            self.audio.as_mut(),
                            ui::shell_feel::MenuSound::Accept.name(),
                        );
                    }
                }
                // Split: every player's own pad was sampled this frame (their boards follow it).
                let camera = if self.walk.is_some() {
                    let battle_input::BattleInputOut {
                        binding_menu: next_binding_menu,
                        menu: next_menu,
                        view_away: next_view_away,
                        pad,
                        paused,
                    } = self.step_battle_input(battle_input::BattleInputArgs {
                        dt,
                        edges,
                        icons,
                        binding_menu,
                        menu,
                        view_away,
                        lan_menu_cell,
                        menu_driver,
                        menu_owner,
                        native_pause,
                        popup_up,
                        split_keyboard,
                        split_on,
                    });
                    binding_menu = next_binding_menu;
                    menu = next_menu;
                    view_away = next_view_away;
                    let battle_step::BattleStepOut {
                        camera,
                        extra: next_extra,
                        skinned: next_skinned,
                        see: next_see,
                        hud: next_hud,
                        spawn: next_spawn,
                        credits_handoff: next_credits_handoff,
                        split_models: next_split_models,
                        split_spawn_up: next_split_spawn_up,
                        stereo_view: next_stereo_view,
                        view_away: next_view_away,
                    } = self.step_battle_sim(battle_step::BattleStepArgs {
                        dt,
                        elapsed,
                        edges,
                        seat_edges: &seat_edges,
                        icons,
                        band_aspect,
                        view_aspect,
                        keyboard_seat,
                        split_cells: &split_cells,
                        split_keyboard,
                        split_on,
                        popup_up,
                        pad,
                        paused,
                        extra,
                        skinned,
                        credits_handoff,
                        split_models,
                        split_spawn_up,
                        stereo_view,
                        view_away,
                    });
                    extra = next_extra;
                    skinned = next_skinned;
                    see = next_see;
                    hud = next_hud;
                    spawn = next_spawn;
                    credits_handoff = next_credits_handoff;
                    split_models = next_split_models;
                    split_spawn_up = next_split_spawn_up;
                    stereo_view = next_stereo_view;
                    view_away = next_view_away;
                    camera
                } else {
                    self.drive_fly_camera(dt);
                    self.cam
                };
                let menu = if binding_menu {
                    self.controls_model(icons)
                } else {
                    menu
                };
                let menu = menu.filter(|_| self.paused);
                let native_pause = native_pause && menu.is_some();
                if let Some(quad) = self.fx_quad {
                    extra.extend(self.fx.draws(quad, self.fx_sprite, &camera));
                    if let Some((walk, _)) = &self.walk {
                        // The view's own squad (issue #173: slot 0 drew the
                        // host's squad markers on a LAN guest's screen).
                        let slot = walk.sim.units[walk.player.index as usize]
                            .spec
                            .player_slot
                            .unwrap_or(0);
                        extra.extend(game::squad_vis::squad_draws(
                            &walk.sim,
                            slot,
                            quad,
                            self.squad_icons.0,
                            self.squad_icons.1,
                            &camera,
                        ));
                    }
                }

                let frozen = self.frozen();
                // Split: the cells of players who have left their stats pages, with the names
                // the round still waits for (issue #194).
                let split_waiting = match split_cells.as_ref() {
                    Some(cells) => self.split_waiting(cells, &view_away),
                    None => Vec::new(),
                };
                self.render_battle_frame(render_pass::BattleRenderArgs {
                    event_loop,
                    elapsed,
                    dt,
                    camera,
                    clear,
                    credits_handoff,
                    campaign_popup_up,
                    egui_pointer_ok,
                    extra,
                    skinned,
                    see,
                    hud,
                    spawn,
                    icons,
                    split_cells,
                    split_on,
                    view_away,
                    split_models,
                    split_spawn_up,
                    menu,
                    native_pause,
                    split_icons,
                    menu_owner,
                    split_pause_owner,
                    lan_menu_view,
                    lan_menu_cell,
                    stereo_view,
                    frozen,
                    split_waiting,
                });
            }
            _ => {}
        }
    }
}
