//! Spawn-screen pointer routing, shell battle launch, and loading-screen state machine.

use super::{
    in_cell, loading, round_prep, spawn_pointer_act, App, Held, Loading, Screen, SpawnPointerAct,
    SpawnTarget,
};
use anyhow::Result;
use render::Camera;

impl App {
    /// The pointer on the spawn screens ([`spawn_pointer_act`]): a pick goes
    /// into the next tick's pad (`Kbm::set_pick`, the sim applies it,
    /// `PadState::pick`), an accept or back as the screens' own bits. The
    /// window writes no sim state.
    pub fn step_spawn_pointer(&mut self, dt: f32) {
        let scale = self
            .hud_view
            .as_ref()
            .and_then(game::hud_feed::HudView::spawn_map_scale);
        self.step_spawn_pointer_at(dt, scale);
    }

    /// [`App::step_spawn_pointer`] with the spawn map drawn at the Map
    /// element's `map_scale` (`None`: no HUD pass draws the map, so the
    /// pointer finds no post there).
    pub fn step_spawn_pointer_at(&mut self, dt: f32, map_scale: Option<glam::Vec3>) {
        let view = self.split_cells().and_then(|cells| {
            let k = self.keyboard_seat();
            cells.get(k).map(|cell| (k, *cell))
        });
        self.step_spawn_pointer_in(dt, map_scale, view);
    }

    /// [`App::step_spawn_pointer_at`] for the keyboard player's view: `None` the single view
    /// (the window), `Some((k, cell))` split, local player `k`'s spawn pages laid out in `cell`
    /// (`game::split_ui::cell_frame`). The step runs with player `k`'s view swapped in as the
    /// walk's own (`WalkSim::swap_local_view`), so it reads their spawn stage and posts; their
    /// picks and taps go into the keyboard's pad, which is theirs (`split.rs`). A pointer outside
    /// the cell, or a player who is away, does nothing.
    pub fn step_spawn_pointer_in(
        &mut self,
        dt: f32,
        map_scale: Option<glam::Vec3>,
        view: Option<(usize, game::split_layout::Cell)>,
    ) {
        let k = view.map_or(0, |v| v.0);
        if k == 0 {
            if self.step_spawn_pointer_view(dt, map_scale, view) {
                self.note_pointer_spawn();
            }
            return;
        }
        let seated = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| k < w.local_count() && !w.is_suspended(k));
        if !seated {
            self.spawn_clicks.step(dt);
            let _ = self.shell_pointer.take_frame();
            return;
        }
        let swap = |a: &mut App| {
            if let Some((w, _)) = a.walk.as_mut() {
                w.swap_local_view(k);
            }
        };
        swap(self);
        let accepted = self.step_spawn_pointer_view(dt, map_scale, view);
        swap(self);
        // Issue #128's hand-back reads the keyboard player with the walk unswapped.
        if accepted {
            self.note_pointer_spawn();
        }
    }

    /// One pointer step on the spawn pages of the walk's own player (swapped in when split);
    /// `true` when the pointer accepted a spawn screen (the caller notes it for issue #128).
    pub fn step_spawn_pointer_view(
        &mut self,
        dt: f32,
        map_scale: Option<glam::Vec3>,
        view: Option<(usize, game::split_layout::Cell)>,
    ) -> bool {
        use core::sim::{buttons, SideChoice, SpawnStage};
        self.spawn_clicks.step(dt);
        if self.paused {
            return false;
        }
        // Issue #182: behind the teammate view the spawn screens are hidden;
        // a click steps to the next teammate (presentation only). Split: only a click in
        // the keyboard player's own cell.
        if let Some((walk, _)) = self.walk.as_mut().filter(|(w, _)| w.spectating()) {
            if let Some((pos, true)) = self.shell_pointer.take_frame() {
                if view.is_none_or(|(_, cell)| in_cell(pos, cell).is_some()) {
                    walk.spectate_cycle(1);
                }
            }
            self.spawn_clicks.clear();
            return false;
        }
        let Some((walk, _)) = self.walk.as_ref() else {
            return false;
        };
        // The player's unit even while dead behind the screens, as the
        // spawn page reads it (`Sim::unit` sees only a live one, which put
        // every click on team 1's posts).
        let me = walk.sim.units.get(walk.player.index as usize);
        let slot = me.map_or(0, |u| u.spec.player_slot.map_or(0, usize::from));
        let team = me.map_or(0, |u| u.team);
        let stage = walk.sim.spawn_stage.get(slot).copied().unwrap_or_default();
        if self.spawn_clicks.prev_stage != Some(stage) {
            self.spawn_clicks.prev_stage = Some(stage);
            self.spawn_clicks.clear();
        }
        if stage == SpawnStage::Accepted {
            return false;
        }
        let Some((pos, click)) = self.shell_pointer.take_frame() else {
            return false;
        };
        let size = self.renderer.as_ref().map_or([640.0, 480.0], |r| {
            let (w, h) = r.size();
            [w as f32, h as f32]
        });
        // Split: the keyboard player's spawn pages are laid out in their own cell
        // (`game::split_ui::cell_frame`), not the window; `pos` goes into the cell's pixels.
        let (pos, frame) = match view {
            Some((_, cell)) => {
                let Some(p) = in_cell(pos, cell) else {
                    return false;
                };
                let hud_k = self.profile.settings.splitscreen.hud_size.k();
                (p, game::split_ui::cell_frame(cell, hud_k))
            }
            None => (pos, ui::hud_draw::Frame::window(size)),
        };
        // The class line-up stands on the 4:3 band (the window itself when not split).
        let band = frame.proj;
        let preview = match view {
            Some((k, _)) if k > 0 => self.split_previews.get(k - 1),
            _ => Some(&self.spawn_preview),
        };
        let (over, selected) = match stage {
            SpawnStage::Side => (
                ui::spawn_draw::side_row_at_in(pos, &frame, 3).map(SpawnTarget::Side),
                walk.sim.side_choice.get(slot).map(|c| {
                    SpawnTarget::Side(match c {
                        SideChoice::Team1 => 0,
                        SideChoice::Team2 => 1,
                        SideChoice::Auto => 2,
                    })
                }),
            ),
            SpawnStage::Map => {
                let over = match (&walk.minimap, map_scale) {
                    (Some(minimap), Some(scale)) => {
                        let map = minimap.spawn_model(walk, slot);
                        let posts = walk.sim.player_spawn_posts(team);
                        ui::hud_map::hit_spawn_post_in(&map, scale, &posts, pos, &frame, 28.0)
                    }
                    _ => None,
                };
                (
                    over.map(SpawnTarget::Post),
                    walk.sim.spawn_post_selected(slot).map(SpawnTarget::Post),
                )
            }
            SpawnStage::Class | SpawnStage::Alive => (
                preview
                    .and_then(|p| {
                        p.class_at([pos[0] - band[0], pos[1] - band[1]], [band[2], band[3]])
                    })
                    .map(SpawnTarget::Class),
                walk.sim
                    .spawn_class_choice(slot, team)
                    .map(|c| SpawnTarget::Class(c as u8)),
            ),
            SpawnStage::Accepted => return false,
        };
        let over = match click {
            true => self.spawn_clicks.double(pos).or(over),
            false => over,
        };
        // A pick still waiting for its tick, or sent and not yet shown by
        // the sim, is the selection the player sees next.
        let sent = self.spawn_clicks.sent(selected);
        let selected = self
            .kbm
            .pending_pick()
            .map(SpawnTarget::of_pick)
            .or(sent)
            .or(selected);
        let help = self
            .hud_view
            .as_ref()
            .filter(|_| click && !self.cheats.hud_hidden)
            .and_then(|v| match view {
                Some((k, _)) => v.spawn_help_at_in(k, pos, &frame),
                None => v.spawn_help_at(pos, size),
            });
        let hover_picks = matches!(stage, SpawnStage::Side | SpawnStage::Map);
        let settled = self.spawn_clicks.settled();
        let act = spawn_pointer_act(hover_picks, over, selected, help, click, settled);
        if click {
            let picked = match act {
                Some(SpawnPointerAct::Pick(target)) => Some(target),
                _ => None,
            };
            self.spawn_clicks.clicked(picked, pos);
        }
        let Some(act) = act else {
            return false;
        };
        let accepted = matches!(act, SpawnPointerAct::Accept(_));
        let sound = match act {
            SpawnPointerAct::Pick(target) => {
                self.kbm.set_pick(target.pick());
                self.spawn_clicks.send(target);
                click.then_some(ui::shell_feel::MenuSound::Select)
            }
            SpawnPointerAct::Accept(target) => {
                if let Some(target) = target {
                    self.kbm.set_pick(target.pick());
                    self.spawn_clicks.send(target);
                }
                self.kbm.tap_bits(buttons::SPAWN_ACCEPT);
                Some(ui::shell_feel::MenuSound::Accept)
            }
            SpawnPointerAct::Back => {
                self.kbm.tap_bits(buttons::SPAWN_BACK);
                Some(ui::shell_feel::MenuSound::Exit)
            }
        };
        if let (Some(sound), Some(sl)) = (sound, self.sounds.as_mut()) {
            sl.play_2d(self.audio.as_mut(), sound.name());
        }
        accepted
    }

    /// Fly-cam: left stick moves (yaw-relative), right stick looks, triggers
    /// fly down/up, south button = speed boost.
    pub fn drive_fly_camera(&mut self, dt: f32) {
        let Some(g) = &mut self.gilrs else { return };
        let was = self.active_pad.id;
        let map = &self.profile.settings.controller_bindings;
        if input::pump_tracking(g, &mut self.active_pad) {
            self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
            self.gameplay_stick.select(None);
            self.stick_range.reset();
        } else if self.active_pad.id != was {
            self.pad_warning = input::active_pad_warning(g, map, &self.active_pad);
        }
        let Some((_, pad)) = input::active_gamepad(g, &self.active_pad) else {
            return;
        };
        let dead = |v: f32| if v.abs() < 0.15 { 0.0 } else { v };
        let lx = dead(pad.value(gilrs::Axis::LeftStickX));
        let ly = dead(pad.value(gilrs::Axis::LeftStickY));
        let rx = dead(pad.value(gilrs::Axis::RightStickX));
        let ry = dead(pad.value(gilrs::Axis::RightStickY));
        let up = input::trigger_value(&pad, gilrs::Button::RightTrigger2);
        let down = input::trigger_value(&pad, gilrs::Button::LeftTrigger2);
        let boost = if pad.is_pressed(gilrs::Button::South) {
            4.0
        } else {
            1.0
        };

        const LOOK_SPEED: f32 = 2.2;
        const MOVE_SPEED: f32 = 60.0;
        self.cam.yaw -= rx * LOOK_SPEED * dt;
        self.cam.pitch = (self.cam.pitch + ry * LOOK_SPEED * dt).clamp(-1.55, 1.55);
        let fwd = self.cam.forward();
        let right = self.cam.right();
        self.cam.position +=
            (fwd * ly + right * lx + glam::Vec3::Y * (up - down)) * (MOVE_SPEED * boost * dt);
    }

    /// Back to the shell's screens (the Instant Action screen keeps its
    /// playlist and options in `FrontShell`).
    pub fn init_shell(&mut self) {
        // Issue #194: back on the shell, by any way (a left battle, a load that failed), the
        // seats' profiles return to their seats, moved, as the battle left them.
        if let Some(front) = self.front.as_mut() {
            front.give_back_seat_profiles(&mut self.split_profiles);
        }
        self.screen = Screen::Shell;
        self.sync_grab();
    }

    /// Launch the pending Galactic Conquest battle from `self.active_gc`.
    pub fn start_gc_battle(&mut self) {
        // LAN: the host launches it as a LAN round; a guest waits for it.
        if self.netplay.is_some() {
            if self.netplay.as_ref().is_some_and(|n| n.is_host()) {
                self.host_launch_gc_battle();
            }
            return;
        }
        let Some((battle, splitscreen)) = self
            .active_gc
            .as_ref()
            .and_then(|gc| Some((gc.next_battle()?, gc.splitscreen)))
        else {
            return;
        };
        let (map_key, setup) = match super::round_setup::gc_setup(
            &self.missions_dir,
            &self.assets_dir,
            &battle,
            false,
        ) {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("galactic battle setup failed: {e:#}");
                if let Some(f) = self.front.as_mut() {
                    f.menus.galactic.status_message = Some(format!("Battle could not start: {e}"));
                }
                return;
            }
        };
        let mode = match battle.kind {
            galactic::BattleKind::Space => "ass".to_owned(),
            galactic::BattleKind::Ground => "con".to_owned(),
        };
        self.playlist.clear();
        self.current = None;
        self.active_campaign = None;
        if !splitscreen {
            self.split_party = None;
        }
        self.active_gc_round = setup.gc.clone();
        if self.begin_loading_key(&map_key, mode, None) {
            if splitscreen {
                self.lend_split_profiles();
            }
        } else {
            self.active_gc_round = None;
            if let Some(f) = self.front.as_mut() {
                f.menus.galactic.status_message =
                    Some("This Galactic Conquest map could not load.".to_owned());
            }
            self.init_shell();
        }
    }

    /// Launch Rise of the Empire campaign mission `index` after its opening movies.
    pub fn start_campaign(&mut self, index: usize) {
        if self.netplay.is_some() {
            return;
        }
        let Some(entry) = ui::campaign::RISE_OF_THE_EMPIRE.get(index) else {
            return;
        };
        self.playlist.clear();
        self.current = None;
        self.split_party = None;
        self.active_campaign = Some(index);
        if !self.begin_loading_key(entry.map, "campaign".to_owned(), None) {
            self.active_campaign = None;
            if let Some(f) = self.front.as_mut() {
                f.menus.campaign_notice =
                    Some("This mission could not load. The log says why.".to_owned());
            }
            self.init_shell();
        }
    }

    /// The playlist's next row to the loading screen; `false` when none is
    /// left.
    pub fn next_round(&mut self) -> bool {
        while let Some(row) = self.playlist.pop_front() {
            if self.begin_loading(row) {
                self.lend_split_profiles();
                return true;
            }
        }
        false
    }

    /// Issue #194: every split round that starts loading takes P2-P4's Ready profiles from
    /// their seats (`SPLITSCREEN.md` 18.1 item 1: the next match or map takes them again);
    /// [`App::init_shell`] gives them back whichever way the round ends.
    pub fn lend_split_profiles(&mut self) {
        if self.split_party.is_none() {
            return;
        }
        if let Some(front) = self.front.as_mut() {
            front.lend_seat_profiles(&mut self.split_profiles);
        }
    }

    /// Shell → loading screen (BF1 sequence + beep), then the battle of
    /// `row`; `false` when its map is not baked.
    pub fn begin_loading(&mut self, row: ui::shell::Launch) -> bool {
        let mode = row.mode.subst().to_owned();
        let key = game::mods_runtime::select_world_variant(
            &row.key,
            &mode,
            &row.armies,
            row.era.as_deref(),
            42u32.wrapping_add(self.profile.career.rounds),
            false,
        );
        self.begin_loading_key(&key, mode, Some(row))
    }

    /// What the round build reads, taken now (`round_prep::RoundJob`): the
    /// row's armies, the Session Options, the profile's seed and tier, and a
    /// LAN round's setup with this peer's slot.
    pub fn round_job(
        &self,
        key: &str,
        mode: &str,
        row: Option<&ui::shell::Launch>,
    ) -> round_prep::RoundJob {
        round_prep::RoundJob {
            missions_dir: self.missions_dir.clone(),
            assets_dir: self.assets_dir.clone(),
            name: key.to_owned(),
            mode: mode.to_owned(),
            row_armies: row.map_or_else(
                || ["all".to_owned(), "imp".to_owned()],
                |r| r.armies.clone(),
            ),
            era: row.and_then(|r| r.era.clone()),
            session: self.session,
            seed: 42u32.wrapping_add(self.profile.career.rounds),
            difficulty: self.profile.settings.difficulty,
            net: self
                .netplay
                .as_ref()
                .and_then(|n| Some((n.loading.clone()?, n.peer.local_slot))),
            campaign_index: (mode == "campaign")
                .then_some(self.active_campaign)
                .flatten(),
            gc_battle: self
                .active_gc_round
                .as_ref()
                .and_then(|_| self.active_gc.as_ref().and_then(|gc| gc.next_battle())),
        }
    }

    /// [`App::begin_loading`] by map key and mode (`row`: the playlist row,
    /// none for a LAN round, issue #168).
    pub fn begin_loading_key(
        &mut self,
        key: &str,
        mode: String,
        row: Option<ui::shell::Launch>,
    ) -> bool {
        if self.netplay.is_some() && mode.eq_ignore_ascii_case("campaign") {
            return false;
        }
        // The shell music and planet backdrop stop with the shell.
        if let Some(f) = self.front.as_mut() {
            f.stop_music();
            f.clear_gal();
        }
        let maps = game::assets::discover_maps(&self.assets_dir);
        let Some((name, _, dir)) = maps.into_iter().find(|(k, ..)| *k == key) else {
            eprintln!("playlist: {key} is not baked; skipped");
            self.note_load_failure(
                row.as_ref().map_or(key, |r| r.label.as_str()),
                "this map is not baked",
            );
            return false;
        };
        // The CPU parse and the round's CPU side (the walk, the sounds and
        // the CPU-only resources) overlap playback on the worker; the GPU
        // upload and the single-player installs stay here (LAN §10.5).
        let job = self.round_job(key, &mode, row.as_ref());
        let parsed = game::classdb::parsed::keep();
        let worker = match loading::prepare_round(dir, mode.clone(), Some(job)) {
            Ok(worker) => worker,
            Err(e) => {
                eprintln!("loading worker: {e:#}");
                self.note_load_failure(
                    row.as_ref().map_or(key, |r| r.label.as_str()),
                    &format!("the loading worker did not start: {e:#}"),
                );
                return false;
            }
        };
        let art_started = std::time::Instant::now();
        let display = self
            .overlay
            .as_ref()
            .map_or_else(loading::Display::default, |overlay| {
                loading::Display::load(&self.assets_dir, key, overlay.ctx())
            });
        println!(
            "loading: presentation_assets_ms={:.3}",
            art_started.elapsed().as_secs_f64() * 1000.0
        );
        self.mode = mode;
        self.current = row;
        // The launch edge was already drained by the shell. Seed held raw pad
        // codes too: a held accept (including an unbound button) is not new.
        self.seed_loading_pads();
        self.clear_loading_input();
        let cues = (self.audio.is_some() && display.sample(std::time::Duration::ZERO).is_some())
            .then(|| loading::Cues::load(&self.assets_dir));
        // Only the LAN host skips, for everyone (issue #168); a guest's
        // presses do nothing.
        let playback = if self.netplay.as_ref().is_some_and(|n| !n.is_host()) {
            loading::Playback::no_skip()
        } else {
            loading::Playback::default()
        };
        let started = std::time::Instant::now();
        println!("loading: begin map={name} mode={}", self.mode);
        let beat = loading::Heartbeat::start(&name, started, worker.done_flag());
        self.loading = Some(Loading {
            map_name: name,
            started,
            beat,
            playback,
            display,
            worker,
            ready: None,
            shown: false,
            cues,
            held: None,
            _parsed: parsed,
        });
        self.screen = Screen::Loading;
        self.sync_grab();
        true
    }

    /// Poll CPU work and paint independently of the presentation clock. A skip
    /// keeps drawing until CPU data is ready. GPU upload and setup still block
    /// the event thread at the explicitly timed final boundary.
    ///
    /// A LAN round start (issue #168, `lan.rs` module rules) has the same
    /// minimum; only the host skips it, for every peer. At its end the
    /// battle is installed behind the last image (`Loaded` goes out) and
    /// shown at the host's start. A join or a rejoin enters as soon as it
    /// is built.
    pub fn redraw_loading(&mut self) -> Result<()> {
        self.step_loading(true)
    }

    /// The event loop's own step of a loading that gets no redraws (a
    /// hidden or minimised window): after [`loading::STALL`] without a
    /// frame, the worker is polled and the loading advances unpainted, so a
    /// result (or a failure) is never left waiting for a redraw.
    pub fn loading_unpainted(&mut self) -> Result<()> {
        let now = std::time::Instant::now();
        let due = matches!(self.screen, Screen::Loading)
            && self.loading.as_mut().is_some_and(|l| {
                let due = loading::unpainted_due(
                    l.started,
                    l.beat.last_paint,
                    l.beat.last_unpainted,
                    now,
                );
                if due {
                    l.beat.last_unpainted = Some(now);
                }
                due
            });
        if due {
            self.step_loading(false)?;
        }
        Ok(())
    }

    /// [`App::redraw_loading`]; `paint`: draw the frame (false: the
    /// unpainted step of [`App::loading_unpainted`], which still counts as
    /// the presentation's first frame).
    pub fn step_loading(&mut self, paint: bool) -> Result<()> {
        self.pump_loading_pads();
        // The host's `Start` (and every other session event) first.
        self.net_idle();
        // The session's events may have ended this loading (the lobby, a
        // newer round's loading, the waiting screen): that screen is drawn
        // next, with the session still polled there.
        if !matches!(self.screen, Screen::Loading) {
            return Ok(());
        }
        // A session that ended has no start to wait for: its battle shows
        // the banner and leaves, as a running one does.
        let net = self.netplay.as_ref().map(|n| {
            let start = match n.ended {
                Some(_) => Some(std::time::Instant::now()),
                None => n.start_at(),
            };
            (n.peer.joining(), start)
        });
        let Some(l) = self.loading.as_mut() else {
            if self.netplay.is_some() {
                self.net_to_lobby(None);
            } else {
                self.init_shell();
            }
            return Ok(());
        };
        if let Some(result) = l.worker.poll() {
            match result {
                Ok(prepared) => l.ready = Some(prepared),
                Err(e) => {
                    eprintln!("failed to prepare {}: {e:#}", l.map_name);
                    let map = self.loading_label();
                    self.finish_loading();
                    self.note_load_failure(&map, &format!("{e:#}"));
                    self.loading_failed();
                    return Ok(());
                }
            }
        }
        let elapsed = l.started.elapsed();
        // The host's skip goes to every guest; a guest's ends with it.
        if let Some(n) = self.netplay.as_mut() {
            if n.peer.is_host() {
                if l.playback.skipped() && n.peer.skip_loading(&mut n.link) {
                    println!(
                        "loading: host skipped for everyone round={}",
                        n.peer.round_id()
                    );
                }
            } else if n.peer.loading_skipped() && !l.playback.skipped() {
                l.playback.host_skipped(elapsed);
                println!("loading: the host skipped round={}", n.peer.round_id());
            }
        }
        let time = l.playback.time(elapsed);
        let frame = l.display.sample(time);
        let presented =
            l.playback
                .can_enter(elapsed, l.display.duration(), l.shown, l.ready.is_some());
        let next = loading::next(
            net,
            presented,
            l.shown && l.ready.is_some(),
            l.held.is_some(),
            std::time::Instant::now(),
        );
        let prompt = l.playback.prompt(elapsed);
        if let (Some(audio), Some(cues)) = (&mut self.audio, &mut l.cues) {
            cues.update(
                audio,
                if l.playback.skipped() {
                    None
                } else {
                    frame.as_ref()
                },
            );
        }
        let notice = &mut self.load_notice;
        if let (true, Some(r), Some(overlay), Some(window)) =
            (paint, &mut self.renderer, &mut self.overlay, &self.window)
        {
            let now = std::time::Instant::now();
            let paint = overlay.begin(window, |ctx| {
                l.display
                    .draw(ctx, &l.map_name, time, frame.as_ref(), prompt);
                notice.draw(ctx, now, game::session_log::path());
            });
            if let Err(e) = r.render_with_overlay(
                &Camera::default(),
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, view, size| overlay.paint(&paint, dev, q, enc, view, size)),
            ) {
                self.finish_loading();
                return Err(e.into());
            }
            l.beat.painted(std::time::Instant::now());
        }
        if next == loading::Next::Enter {
            let map = self.loading_label();
            let mut l = self.finish_loading().expect("loading round");
            let prepared = l.ready.take().expect("ready CPU scene");
            println!(
                "loading: cpu_parse_ms={:.3} presentation_wall_ms={:.3}",
                prepared.cpu_ms,
                l.started.elapsed().as_secs_f64() * 1000.0
            );
            // The heartbeat keeps going through the upload (`l` lives on).
            l.beat.set_phase(loading::Phase::Upload);
            if let Err(e) = self.start_battle(l.map_name.clone(), prepared) {
                eprintln!("failed to start {}: {e:#}", l.map_name);
                self.note_load_failure(&map, &format!("{e:#}"));
                self.loading_failed();
            }
        } else if next == loading::Next::Hold {
            self.hold_battle();
        } else if next == loading::Next::Show {
            self.show_held();
        } else if let Some(l) = self.loading.as_mut() {
            l.shown = true;
        }
        Ok(())
    }

    /// A LAN round start's presentation is over: the battle is installed
    /// (`Loaded` goes out) and held behind the last image.
    pub fn hold_battle(&mut self) {
        let Some(l) = self.loading.as_mut() else {
            return;
        };
        let prepared = l.ready.take().expect("ready CPU scene");
        let name = l.map_name.clone();
        l.beat.set_phase(loading::Phase::Upload);
        println!(
            "loading: cpu_parse_ms={:.3} presentation_wall_ms={:.3}",
            prepared.cpu_ms,
            l.started.elapsed().as_secs_f64() * 1000.0
        );
        match self.install_battle(name.clone(), prepared) {
            Ok((setup, walk, cube, gpu)) => {
                if let Some(l) = self.loading.as_mut() {
                    l.beat.set_phase(loading::Phase::Held);
                    l.held = Some(Held {
                        setup,
                        walk,
                        cube,
                        gpu,
                        at: std::time::Instant::now(),
                    });
                }
            }
            Err(e) => {
                eprintln!("failed to start {name}: {e:#}");
                self.finish_loading();
                self.loading_failed();
            }
        }
    }

    /// The host's start: the held battle is shown and its first frame steps
    /// tick 0's bundle. A press made during the hold stays quarantined.
    pub fn show_held(&mut self) {
        let Some(held) = self.loading.as_mut().and_then(|l| l.held.take()) else {
            return;
        };
        let l = self.finish_loading().expect("loading round");
        let now = std::time::Instant::now();
        if let Some(n) = self.netplay.as_mut() {
            n.peer.begin_play();
            let late = n.start_at().map_or(0.0, |t| {
                now.saturating_duration_since(t).as_secs_f64() * 1000.0
            });
            let lead = n.start.map_or(0.0, |(_, w)| w * 1000.0);
            println!(
                "loading: net hold_ms={:.3} presentation_wall_ms={:.3} start_lead_ms={lead:.3} \
                 start_late_ms={late:.3}",
                now.saturating_duration_since(held.at).as_secs_f64() * 1000.0,
                now.saturating_duration_since(l.started).as_secs_f64() * 1000.0,
            );
        }
        self.enter_battle(held.setup, held.walk, held.cube, held.gpu);
        self.net_names_to_feed();
    }

    pub fn finish_loading(&mut self) -> Option<Loading> {
        let mut l = self.loading.take()?;
        l.cues = None;
        // A held battle that is not shown (the lobby, a newer round) goes
        // with its scene.
        if l.held.take().is_some() {
            if let Some(r) = self.renderer.as_mut() {
                r.clear_scene();
            }
        }
        self.loading_edges.quarantine();
        self.loading_pad_blocked = self.any_pad_button_down();
        self.clear_loading_input();
        Some(l)
    }

    /// The loading's map for a notice: its playlist row's label, or the
    /// map's name.
    pub fn loading_label(&self) -> String {
        self.current.as_ref().map_or_else(
            || {
                self.loading
                    .as_ref()
                    .map_or_else(String::new, |l| l.map_name.clone())
            },
            |r| r.label.clone(),
        )
    }

    /// A single-player load of `map` failed for `reason`: say so on screen
    /// (`load_notice`). A LAN round has its own refusal texts.
    pub fn note_load_failure(&mut self, map: &str, reason: &str) {
        if self.netplay.is_none() {
            self.load_notice.push(map, reason);
        }
    }

    pub fn loading_failed(&mut self) {
        pak::set_overlay_scope(None);
        if let Some(r) = self.renderer.as_mut() {
            r.clear_scene();
        }
        // A LAN round that cannot be built here: the host is told (so its
        // barrier does not wait) and the lobby waits for the next.
        if self.netplay.is_some() {
            self.net_round_failed("This round could not be built here".into());
            return;
        }
        self.current = None;
        if !self.next_round() {
            self.init_shell();
        }
    }
}
