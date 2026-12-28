//! Battle resource setup, install/teardown lifecycle, pause audio, and gamepad/menu input sampling.

use super::battle::{load_hud_view, squad_icons, upload_world_marker_assets};
use super::helpers::requeue_front;
use super::{
    career, front, loading, make_walk, record_round, round_prep, single_player_name, split,
    start_blackbox, start_matchlog, start_session_stats, stick_full, upload_unit_cube, App,
    BattleSetup, MeshHandle, Renderer, SceneGpu, Screen, WalkSim,
};
use anyhow::Result;
use core::sim::PadState;

impl App {
    /// Build resources in launch order. Shell supplies its newly resolved setup;
    /// direct launch uses the setup already stored on the App.
    pub fn battle_resources(
        &mut self,
        renderer: &mut Renderer,
        scene: &game::assets::Scene,
        setup: Option<&BattleSetup>,
    ) -> Result<(WalkSim, MeshHandle)> {
        self.battle_resources_for(renderer, scene, setup, None, None)
    }

    /// [`App::battle_resources`]; `net`: a LAN round's setup and the local
    /// slot (issue #168): the walk is every peer's build
    /// (`round_setup::build_round`) and nothing local is written into its
    /// sim (cheats, career, assist, look and handicap come from the setup).
    pub fn battle_resources_for(
        &mut self,
        renderer: &mut Renderer,
        scene: &game::assets::Scene,
        setup: Option<&BattleSetup>,
        net: Option<(&game::netplay::RoundSetup, u8)>,
        built: Option<(WalkSim, round_prep::Extras)>,
    ) -> Result<(WalkSim, MeshHandle)> {
        let laps = std::time::Instant::now();
        let setup = setup.unwrap_or(&self.setup);
        let (mut walk, extras) = match (built, net) {
            (Some((walk, extras)), _) => (walk, Some(extras)),
            (None, Some((round, local))) => (
                super::round_setup::build_round(
                    scene,
                    round,
                    &self.missions_dir,
                    &self.assets_dir,
                    local,
                )?,
                None,
            ),
            (None, None) => (make_walk(scene, setup)?, None),
        };
        let walk_ms = laps.elapsed().as_secs_f64() * 1000.0;
        let lockstep = net.is_some();
        let cube = upload_unit_cube(renderer)?;
        self.fx_quad = game::viewer::upload_billboard_quad(renderer).ok();
        self.fx_sprite = game::viewer::upload_fx_sprite(renderer).ok();
        let dir = self.assets_dir.clone();
        self.squad_icons = squad_icons(renderer, &dir);
        self.hud_view = load_hud_view(&dir, renderer);
        self.world_markers = Some(upload_world_marker_assets(renderer, self.hud_view.as_ref()));
        self.bolts = game::bolt_vis::BoltVis::new(&self.assets_dir, &scene.manifest.source_game);
        renderer.set_sky_seed(
            game::classdb::fnv1a_lowercase(&scene.manifest.map) ^ setup.seed.rotate_left(11),
        );
        if let Some(mission) = setup.mission.as_ref() {
            if let Err(error) = game::forest::configure(renderer, scene, Some(mission)) {
                eprintln!("forest: {error:#}");
            }
        }
        // `[ours]` The session's cheats, whatever the setup says (CHEAT2).
        if !lockstep {
            self.cheats.install(&mut walk.sim);
            walk.sim
                .install_medal_career(walk.player, self.profile.career.medals);
            walk.sim
                .set_career_award_bonuses(self.profile.settings.career_awards);
        }
        walk.blend = game::render_blend::Blend::from_env();
        let cpu = std::time::Instant::now();
        // Loaded and decoded on the loading worker (`round_prep`), or here
        // by the same builder. Its levels are set in `start_battle`.
        let x = match extras {
            Some(x) => x,
            None => {
                let sounds = self.sounds.take();
                round_prep::Extras::build(scene, &walk, setup, sounds, &self.assets_dir).0
            }
        };
        self.sounds = x.sounds;
        self.foley = x.foley;
        self.engines = x.engines;
        self.ambience = x.ambience;
        self.feed = x.feed;
        // A worker's feed was built before the single-player career above:
        // its opening medals are read again.
        self.feed.set_opening_medals(&walk);
        self.fx = x.fx;
        self.weather = x.weather;
        // Each further local player's own message feed, whichever way the round loaded (the
        // loading worker's extras carry the round's one feed only): a split player without
        // one has no HUD model, so no HUD and no spawn screen.
        self.split_previews.clear();
        // A new round's sim starts again at tick 0: the further players' rumble (its fire gate is an
        // absolute tick, its last mount a unit of the old round) starts fresh with it.
        self.split_rumble.clear();
        // A LAN round's locals are the session's (issue #194 B20): one feed each.
        let players = match self.netplay.as_ref() {
            Some(n) if self.split_party.is_some() => n.peer.local_count(),
            _ => split::wanted_players(self.split_party.as_ref()),
        };
        self.split_source_game
            .clone_from(&scene.manifest.source_game);
        self.split_feeds = split::extra_feeds(
            &self.assets_dir,
            &scene.manifest.source_game,
            &walk,
            players,
        );
        // A single-player round names its human by the profile, as a LAN
        // round does by the session names (`lan::net_names_to_feed`); the
        // new battle's feeds start from a new table.
        self.names.clear();
        self.names_fed = None;
        // Each round's views start with fresh sight answers, one set for the single view.
        self.name_tags = vec![Default::default()];
        if let Some(name) = single_player_name(lockstep, &self.profile.name) {
            self.names.set([(0, name.as_str())]);
        }
        // `App::feed_names`, by field (`setup` still borrows `self`).
        self.feed.set_player_names(self.names.iter());
        for feed in &mut self.split_feeds {
            feed.set_player_names(self.names.iter());
        }
        self.names_fed = Some(self.names.generation());
        if let Some(sl) = self.sounds.as_mut() {
            sl.rate_mul = self.cheats.sfx_rate();
        }
        let cpu_ms = cpu.elapsed().as_secs_f64() * 1000.0;
        self.blackbox = start_blackbox(scene, &walk, &self.mode, setup, self.sounds.as_mut());
        self.matchlog = start_matchlog(scene, &walk, &self.mode, setup);
        self.session_stats = start_session_stats(
            scene,
            &walk,
            &self.mode,
            setup,
            self.netplay.as_ref().map(|n| n.is_host()),
        );
        let gpu = std::time::Instant::now();
        renderer.set_look(&game::graphics_tier::look_for(
            &self.profile.settings,
            self.tiers.down,
        ));
        self.fx.preload(renderer);
        self.soldier_vis = Some(game::soldier_vis::SoldierVisuals::for_walk(
            renderer,
            &self.assets_dir,
            scene,
            &walk,
        ));
        if let Some(vis) = self
            .soldier_vis
            .as_mut()
            .filter(|_| self.display_ext.is_some())
        {
            vis.load_tracked_arms(renderer);
        }
        self.vehicle_vis = game::viewer::VehicleVisuals::load(
            renderer,
            scene,
            &self.assets_dir,
            &walk.vehicle_geometry,
        );
        if let Some(specs) = super::battle::ctf_flag_specs(setup.mission.as_ref(), &walk, scene) {
            self.vehicle_vis
                .configure_ctf_flags(renderer, scene, &specs);
        }
        self.vehicle_vis
            .set_ctf_flag_classes(super::battle::ctf_flag_classes(
                setup.mission.as_ref(),
                &walk,
                scene,
            ));
        self.vehicle_vis.set_treads(walk.hover_treads.clone());
        let lit_chunks = self.vehicle_vis.load_chunks(
            renderer,
            scene,
            &self.assets_dir,
            &self.fx.chunk_models(),
        );
        self.fx.set_lit_chunks(lit_chunks);
        self.deka_vis =
            game::viewer::DroidekaVisuals::load(renderer, scene, &self.assets_dir, &walk);
        // What the battle can show later, behind the loading (card HITCH).
        self.vehicle_vis.preload(renderer, &walk.sim);
        self.bolts.preload(renderer, &walk);
        if !lockstep {
            walk.sim.assist_intensity = self.profile.settings.assist_intensity;
            walk.sim.pad_look_sensitivity =
                walk.pad_look_for_battle(self.profile.settings.pad_look_sensitivity);
        }
        walk.fov = self.profile.settings.fov_scales();
        if let Some(m) = walk.music.as_mut() {
            m.volume = game::music::volume_from_env(self.profile.settings.music_volume);
        }
        // THE MAINTAINER'S RULE: the aim assist is the PLAYER'S switch — no difficulty
        // tier reads it (the PS2 BF2's Elite clears it, RE §9.3; not ours).
        if !lockstep {
            walk.sim.assist_armed = self.profile.settings.aim_assist;
            walk.sim.team_handicap_on = self.profile.settings.team_handicap_on;
        }
        println!(
            "loading: event_thread walk_ms={walk_ms:.3} cpu_resources_ms={cpu_ms:.3} \
             visuals_ms={:.3}",
            gpu.elapsed().as_secs_f64() * 1000.0
        );
        Ok((walk, cube))
    }

    /// Load the map + build the battle with the shell's settings.
    pub fn start_battle(&mut self, name: String, prepared: loading::Prepared) -> Result<()> {
        let (setup, walk, cube, gpu) = self.install_battle(name, prepared)?;
        self.enter_battle(setup, walk, cube, gpu);
        // The new round's feed names its humans from the first tick.
        self.net_names_to_feed();
        Ok(())
    }

    /// [`App::start_battle`] up to the battle's first frame: the upload, the
    /// resources and a LAN round's `round_built` (its `Loaded`).
    pub fn install_battle(
        &mut self,
        name: String,
        prepared: loading::Prepared,
    ) -> Result<(BattleSetup, WalkSim, MeshHandle, SceneGpu)> {
        let renderer = self
            .renderer
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("no renderer"))?;
        let upload_started = std::time::Instant::now();
        let scene = prepared.scene;
        let _preload = game::assets::prefetch::record(&game::assets::prefetch::load_key(
            &scene.dir, &self.mode,
        ));
        // Both sides of the upload are printed as they happen, so a log
        // that stops between them points at the GPU (the heartbeat goes on
        // with `phase=gpu-upload`).
        println!("loading: gpu upload begins map={name}");
        let gpu = super::battle::upload_battle_scene(renderer, &scene, &prepared.load)?;
        let upload_ms = upload_started.elapsed().as_secs_f64() * 1000.0;
        println!("loading: gpu upload done map={name} upload_ms={upload_ms:.3}");
        let setup_started = std::time::Instant::now();
        let round = prepared.round;
        if round.is_none() {
            self.sounds = game::sounds::SoundLib::load(&scene.dir);
            self.sync_audio_levels();
        }
        self.music_voice = None;
        // A LAN round (issue #168) is the host's setup, built alike on every peer.
        let net_round = self.netplay.as_mut().and_then(|n| n.loading.take());
        let local_slot = self.netplay.as_ref().map_or(0, |n| n.peer.local_slot);
        let (setup, built) = match round {
            Some(r) => {
                println!("loading: worker {}", r.laps);
                (r.setup, Some((r.walk, r.extras)))
            }
            None => {
                let setup = self.serial_setup(&name, net_round.as_ref())?;
                (setup, None)
            }
        };
        // Release the renderer field borrow while installing the other App resources.
        let mut renderer = self.renderer.take().expect("loaded renderer");
        let resources = self.battle_resources_for(
            &mut renderer,
            &scene,
            Some(&setup),
            net_round.as_ref().map(|r| (r, local_slot)),
            built,
        );
        self.renderer = Some(renderer);
        let (mut walk, cube) = resources?;
        self.sync_audio_levels();
        match self.netplay.as_mut() {
            // `build_round` opened the screens and seated the humans.
            Some(n) => n.round_built(&mut walk),
            None => super::battle::open_spawn_screens(&mut walk, setup.mission.as_ref()),
        }
        println!(
            "loading: upload_ms={upload_ms:.3} setup_ms={:.3}",
            setup_started.elapsed().as_secs_f64() * 1000.0
        );
        self.quality_map =
            game::quality_governor::map_label(&scene.dir, &scene.manifest.map, setup.xl);
        Ok((setup, walk, cube, gpu))
    }

    /// The shell's or a LAN round's setup, built on the event thread (a
    /// loading without a round job).
    pub fn serial_setup(
        &self,
        name: &str,
        net_round: Option<&game::netplay::RoundSetup>,
    ) -> Result<BattleSetup> {
        // The mission whose pair was picked (Republic against CIS runs the
        // map's Clone Wars script), the player's army on its own team there;
        // a cross-era pair runs the map's default mission (card ERAM).
        // The playlist row's armies (its era, or `[ours]` a cross-era pair).
        let row_armies = self.current.as_ref().map_or_else(
            || ["all".to_owned(), "imp".to_owned()],
            |r| r.armies.clone(),
        );
        if net_round.is_none() && self.netplay.is_none() && self.mode == "campaign" {
            if let Some(entry) = self
                .active_campaign
                .and_then(|i| ui::campaign::RISE_OF_THE_EMPIRE.get(i))
            {
                return super::round_setup::campaign_setup(
                    &self.missions_dir,
                    &self.assets_dir,
                    entry,
                    42u32.wrapping_add(self.profile.career.rounds),
                    self.profile.settings.difficulty,
                );
            }
        }
        match net_round {
            Some(round) => {
                super::round_setup::battle_setup(round, &self.missions_dir, &self.assets_dir)
            }
            None => super::round_setup::shell_setup(
                &self.missions_dir,
                &self.assets_dir,
                name,
                &self.mode,
                &row_armies,
                self.current.as_ref().and_then(|r| r.era.as_deref()),
                &self.session,
                42u32.wrapping_add(self.profile.career.rounds),
                self.profile.settings.difficulty,
            ),
        }
    }

    /// A battle's first frame is next: the frame record starts over and the
    /// black box writes it into its snapshots (card HITCH).
    pub fn start_frame_record(&mut self) {
        // The governor keeps the level it learned and warms up again.
        self.governor.restart();
        if let Some(p) = self.frame_profile.as_mut() {
            p.reset();
            if let Some(bb) = self.blackbox.as_mut() {
                bb.frame_record(p.record());
            }
        }
    }

    /// The black box's `exit` snapshot, written before the battle goes, and
    /// the frame record's summary line.
    pub fn blackbox_exit(&mut self) {
        if let Some(h) = self.frame_profile.as_ref().and_then(|p| p.hitches()) {
            println!("frame record: {}", h.summary());
        }
        if let (Some(bb), Some((walk, _))) = (self.blackbox.as_mut(), self.walk.as_ref()) {
            bb.write("exit", Some(walk), true);
        }
        self.blackbox = None;
        self.snapshot_requested = false;
        self.snapshot_notice = None;
        // Card DPRX: a battle left before its outcome still writes its log.
        if let (Some(m), Some((walk, _))) = (self.matchlog.as_mut(), self.walk.as_ref()) {
            if let Some(p) = m.write(&walk.sim, "quit") {
                println!("matchlog: wrote {}", p.display());
            }
        }
        self.matchlog = None;
        // A battle left before its outcome still writes its session stats.
        if let (Some(s), Some((walk, _))) = (self.session_stats.as_mut(), self.walk.as_ref()) {
            if let Some(p) = s.write(walk, self.feed.round(), Some(&self.feed), "quit") {
                println!("{}", s.wrote_line(&p));
            }
        }
        self.session_stats = None;
    }

    pub fn game_audio_paused(&self) -> bool {
        // Tutorial narration continues while an objective popup is shown.
        // From the round's end movie on the battle is silent (`RoundEnd::silenced`).
        let ended = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.silenced()));
        self.in_battle()
            && (self.paused && self.netplay.is_none() || ended || self.battle_movie_pending())
    }

    /// The battle's clock is stopped: paused in single player. A LAN round
    /// never stops (issue #168): its pause menu overlays a running battle.
    pub fn frozen(&self) -> bool {
        self.in_battle()
            && self.netplay.is_none()
            && (self.paused
                || self.campaign_map.is_some()
                || self.battle_movie_pending()
                || self.round_end_held()
                || self
                    .walk
                    .as_ref()
                    .is_some_and(|(w, _)| w.campaign.as_ref().is_some_and(|c| c.popup().is_some())))
    }

    /// A decided single-player round holds the world still from the banner
    /// on: BF2's frame driver `FUN_00425840` takes its pause branch (the one
    /// `DAT_00600b44` takes) once the game-over flag `DAT_00600b3c` is up and
    /// the game is not networked, skipping the world step and leaving only
    /// the banner, the stats screens and the audio running (B2 470204-470214;
    /// the flag is raised after the step that decided the round, 470297-470300).
    /// A LAN round steps on, as the PS2's networked branch does.
    pub fn round_end_held(&self) -> bool {
        self.netplay.is_none()
            && self
                .walk
                .as_ref()
                .is_some_and(|(w, _)| w.sim.outcome.is_some())
    }

    /// Pause or resume the game's mixer bus to match [`App::game_audio_paused`].
    /// Run every frame, so every way out of the pause (Resume, a respawn,
    /// leaving the battle) brings the sound back.
    pub fn sync_pause_audio(&mut self) {
        let paused = self.game_audio_paused();
        if let Some(a) = self.audio.as_mut() {
            a.set_game_paused(paused);
        }
        if !paused {
            if let (Some(gc_round), Some((walk, _))) =
                (self.active_gc_round.as_mut(), self.walk.as_mut())
            {
                gc_round.maybe_announce_bonuses(walk);
            }
        }
    }

    /// Restart Mission: the battle in play again from its loading screen, the
    /// rest of the playlist after it and the session's cheats kept. The left
    /// round is recorded as a Quit's is.
    pub fn restart_round(&mut self) {
        if self.active_gc_round.is_some() {
            return;
        }
        if let Some(idx) = self.active_campaign.take() {
            self.leave_battle();
            self.start_campaign(idx);
            return;
        }
        let Some(row) = self.current.clone() else {
            return;
        };
        self.leave_battle();
        requeue_front(&mut self.playlist, row);
        if !self.next_round() {
            self.playlist.clear();
            self.cheats.end();
        }
    }

    /// Back on the shell after a Galactic Conquest battle: apply outcome, autosave,
    /// and reopen `Page::GalacticConquest` on `BattleResult` or `CampaignEnd`.
    pub fn finish_gc_round(
        &mut self,
        gc_round: game::gc_battle::GcRound,
        winning_team: Option<u8>,
        quit_seat: Option<u8>,
    ) {
        let Some(gc) = self.active_gc.as_mut() else {
            return;
        };
        let winner_side = match winning_team {
            Some(t) => gc_round.gc_winner_for_team(t),
            None => {
                // Early quit before round completion counts as defeat for the quitter's side.
                let human_side = gc.human_side_for_quit(quit_seat, gc_round.gc_winner_for_team(0));
                1 - human_side
            }
        };
        let assets_dir = self.assets_dir.clone();
        let save_dir =
            front::galactic::saves_dir(&game::profile::data_dir(), &self.profile.gc_folder());
        let front = self
            .front
            .get_or_insert_with(|| front::FrontShell::new(&assets_dir));
        front.menus.open_page(ui::shell_ps2::Page::GalacticConquest);
        if let Err(e) = gc.apply_battle_outcome(winner_side, &mut front.menus.galactic, &save_dir) {
            eprintln!("galactic outcome apply failed: {e}");
            front.menus.galactic.status_message = Some(format!("Outcome error: {e}"));
        }
    }

    /// Battle → shell (records the round). A LAN session ends with it
    /// (issue #168).
    pub fn leave_battle(&mut self) {
        self.campaign_map = None;
        // Issue #194: each further local player's round goes to their own seat's profile, by the
        // seats as the match had them (snapshotted before the split state ends below).
        let seats = self
            .walk
            .as_ref()
            .map(|(w, _)| {
                split::round_seat_numbers(
                    self.split.as_ref(),
                    self.netplay.as_ref(),
                    self.split_party.as_ref(),
                    w,
                )
            })
            .unwrap_or_default();
        // GC splitscreen: the seat that opened the Game Menu and chose Quit; a battle left early
        // counts as lost for its side (GALACTIC_CONQUEST.md 4.9).
        let gc_quit_seat = self
            .pause_opened_by
            .and_then(|(o, _)| self.split.as_ref().map(|s| s.seats.seat_number(o) as u8));
        // Issue #194: the seats as the match left them go back to the Players screen and to the
        // playlist's next round; the split state itself ends with the walk.
        if let Some(split) = self.split.take() {
            // The keyboard's mouse settings and keys are the host's again.
            self.kbm.follow(&self.profile.settings);
            self.refresh_context_bindings();
            if let Some(party) = self.split_party.as_mut() {
                *party = split.party_back(party);
                if let Some(front) = self.front.as_mut() {
                    front.set_party(party.clone());
                }
            }
        }
        let finished_campaign = self.active_campaign.take();
        // A LAN battle's outcome is the host's to apply (`lobby::net_round_finished`).
        let finished_gc = self
            .active_gc_round
            .take()
            .filter(|_| !self.active_gc.as_ref().is_some_and(|g| g.is_lan()));
        let gc_winning_team = if finished_gc.is_some() && self.round_over {
            self.walk.as_ref().and_then(|(w, _)| w.sim.outcome)
        } else {
            None
        };
        let finished_round = finished_campaign.is_some() && self.round_over;
        let won_campaign = finished_round
            && self
                .walk
                .as_ref()
                .is_some_and(|(w, _)| w.sim.outcome == Some(0));
        // The battle played the mission's end movie before its stats.
        let outro_played = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.movie_played()));
        self.end_movie_voice = None;
        if let Some(front) = self.front.as_mut() {
            front.cutscenes.clear();
            front.movie_audio = None;
            if let Some(m) = front.movie.as_mut() {
                m.stop();
            }
        }
        if let Some(n) = self.netplay.take() {
            n.shutdown();
        }
        self.rumble_effect = None;
        self.rumble_tick = Default::default();
        // The further players' rumble too: its fire gate is a tick of the round just left.
        self.split_rumble.clear();
        self.blackbox_exit();
        if let Some((walk, _)) = self.walk.as_mut() {
            if !self.round_recorded {
                self.round_recorded = true;
                record_round(&mut self.profile, walk, self.feed.battle_stats());
                career::record_split_rounds(
                    &mut self.split_profiles,
                    walk,
                    &self.split_feeds,
                    &seats,
                );
            }
        }
        self.walk = None;
        pak::set_overlay_scope(None);
        self.music_voice = None;
        self.gpu = None;
        // The map's sky and look stay in the renderer otherwise, and the
        // shell's frames draw them behind the movie.
        if let Some(r) = self.renderer.as_mut() {
            r.clear_scene();
        }
        self.hud_view = None;
        self.world_markers = None;
        // Drop every held or playing battle sound so nothing leaks over the shell.
        if let Some(a) = self.audio.as_mut() {
            a.clear_game_bus();
        }
        self.close_overlays();
        self.paused = false;
        self.pause_menu.reset();
        self.kbm.release_keys();
        self.clear_loading_input();
        self.loading_edges.quarantine();
        self.loading_pad_blocked = self.any_pad_button_down();
        self.resume_gate = core::sim::HeldEat::default();
        self.release_mouse();
        if let Some(sl) = self.sounds.as_mut() {
            sl.stop_loops();
        }
        self.sounds = None;
        self.foley = None;
        self.engines = Default::default();
        self.ambience = Default::default();
        self.weather = None;
        if let Some(f) = self.front.as_mut() {
            f.clear_gal();
        }
        self.sync_pause_audio();
        self.init_shell();
        if let Some(idx) = finished_campaign {
            self.finish_campaign_round(idx, won_campaign, finished_round, outro_played);
        }
        if let Some(gc_round) = finished_gc {
            self.finish_gc_round(gc_round, gc_winning_team, gc_quit_seat);
        }
    }

    /// The control prompts' icons this frame.
    pub fn sync_audio_levels(&mut self) {
        let s = &self.profile.settings;
        if let Some(lib) = self.sounds.as_mut() {
            lib.set_user_volumes(s.effects_volume, s.dialogue_volume);
        }
    }

    pub fn current_icons(&mut self) -> ui::input_icons::Icons {
        self.icon_device.sync(self.gilrs.as_ref(), &self.active_pad);
        let settings = &self.profile.settings;
        game::input_icons::with_keyboard(
            game::input_icons::icons(
                self.icon_device.set(settings.input_icons),
                self.context_gamepad
                    .as_ref()
                    .unwrap_or(&settings.controller_bindings),
            ),
            &self.kbm.bindings,
        )
    }

    /// Raw menu buttons this frame as edge bits: 1 up, 2 down, 4 left,
    /// 8 right, 16 confirm (Cross), 32 back (Circle), 64 Start, 128 L1,
    /// 256 R1, 512 Square, 1024 / 2048 a value step left / right.
    pub fn menu_edges(&mut self) -> u32 {
        let mut now = 0u32;
        // Split: every seated player's own pad (by local index) and the keyboard's player.
        let split_live = self.split_on();
        let (seat_pads, keyboard_player): (Vec<Option<gilrs::GamepadId>>, Option<usize>) =
            match self.split.as_ref().filter(|_| split_live) {
                Some(s) => (
                    (0..s.inputs.len()).map(|i| s.seats.pad_of(i)).collect(),
                    s.seats.keyboard_player(),
                ),
                None => (Vec::new(), None),
            };
        self.split_start_seat = None;
        if !split_live {
            self.split_start_prev.clear();
        }
        let mut seat_live: Vec<bool> = Vec::new();
        if let Some(g) = &mut self.gilrs {
            let was = self.active_pad.id;
            let map = &self.profile.settings.controller_bindings;
            if input::pump_tracking(g, &mut self.active_pad) {
                self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
                self.gameplay_stick.select(None);
                self.stick_range.reset();
            } else if self.active_pad.id != was {
                self.pad_warning = input::active_pad_warning(g, map, &self.active_pad);
            }
            if self.loading_pad_blocked {
                loading::suppress_pad_until_release(
                    &mut self.loading_pad_blocked,
                    loading::pad_buttons_down(g),
                );
            }
            // Each seated player's own pad is connected now (after this frame's pump).
            seat_live = seat_pads
                .iter()
                .map(|id| id.is_some_and(|id| g.connected_gamepad(id).is_some()))
                .collect();
            // Split: Start on any seated player's own pad (the active pad is only one of them).
            if split_live {
                let pressed: Vec<bool> = seat_pads
                    .iter()
                    .map(|id| {
                        id.and_then(|id| g.connected_gamepad(id))
                            .is_some_and(|p| p.is_pressed(gilrs::Button::Start))
                    })
                    .collect();
                let edge = split::seat_start_edge(&mut self.split_start_prev, &pressed);
                self.split_start_seat = edge.filter(|_| !self.paused && !self.loading_pad_blocked);
            }
        }
        if split_live && self.paused && self.gilrs.is_some() {
            self.settle_split_menu(keyboard_player, &seat_live);
        }
        let gc_shop = matches!(self.screen, Screen::Shell)
            && self.front.as_ref().is_some_and(|f| {
                f.menus.page == ui::shell_ps2::Page::GalacticConquest
                    && f.menus.galactic.opens_shop()
            });
        let (owner_pad, keyboard_drives) = (self.pause_owner_pad(), self.pause_keyboard_drives());
        // The menu's source pad changed (its owner set, passed on or cleared): this frame's
        // held buttons on the new source are not fresh presses.
        let source_changed = owner_pad != self.prev_menu_owner;
        self.prev_menu_owner = owner_pad;
        if let Some(g) = &mut self.gilrs {
            // Split with the Game Menu open: only its opener's pad drives it.
            let pad = match owner_pad {
                Some(Some(id)) => g.connected_gamepad(id).map(|p| (id, p)),
                Some(None) => None,
                None => input::active_gamepad(g, &self.active_pad),
            };
            if let Some((_, pad)) = pad.filter(|_| !self.loading_pad_blocked) {
                use gilrs::Button;
                let bits = [
                    (Button::DPadUp, 1),
                    (Button::DPadDown, 2),
                    (Button::DPadLeft, 4),
                    (Button::DPadRight, 8),
                    (Button::South, 16),
                    (Button::East, 32),
                    (Button::Start, 64),
                    (Button::Select, game::kbm::MENU_MAP),
                    (Button::LeftTrigger, game::kbm::MENU_L1),
                    (Button::RightTrigger, game::kbm::MENU_R1),
                    (Button::LeftTrigger2, game::kbm::MENU_ZOOM_OUT),
                    (Button::RightTrigger2, game::kbm::MENU_ZOOM_IN),
                    (Button::West, game::kbm::MENU_SQUARE),
                ];
                for (b, bit) in bits {
                    if pad.is_pressed(b) {
                        now |= bit;
                    }
                }
                // Split, unpaused: Start comes from the seats' own pads (above), not this one.
                if split_live && !self.paused {
                    now &= !64;
                }
                if matches!(self.screen, Screen::Shell) && pad.is_pressed(Button::East) {
                    now |= game::kbm::MENU_EAST;
                }
                // The shell's Back is Triangle, as its help line shows
                // (re-bf2-shell §3.4), and the stats pages' (issue #50);
                // Circle too, as everywhere else.
                let stats = self
                    .walk
                    .as_ref()
                    .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.stats.is_some()));
                if pad.is_pressed(Button::North) {
                    if self.campaign_map.is_some()
                        && self.walk.as_ref().is_some_and(|(w, _)| {
                            w.campaign.as_ref().is_some_and(|c| c.popup().is_none())
                        })
                    {
                        now |= game::kbm::MENU_DETAILS;
                    }
                    // Held North is remembered everywhere; it backs out of
                    // the ground pause menu only on its own fresh press
                    // (`kbm::menu_edges`).
                    now |= game::kbm::MENU_NORTH;
                    // On the galaxy screens North opens the purchase menu (section 4.13);
                    // Circle stays their Back.
                    if gc_shop {
                        now |= game::kbm::MENU_SHOP;
                    } else if matches!(self.screen, Screen::Shell) || stats {
                        now |= 32;
                    }
                }
                // The left stick presses the same arms as the D-pad.
                let stick = input::stick_arms(
                    pad.value(gilrs::Axis::LeftStickX),
                    pad.value(gilrs::Axis::LeftStickY),
                    game::kbm::stick_latch(self.prev_menu_buttons),
                );
                now |= stick;
                // The stick's Left / Right are the pause menu's value steps.
                if stick & 4 != 0 {
                    now |= game::kbm::MENU_ADJUST_LEFT;
                }
                if stick & 8 != 0 {
                    now |= game::kbm::MENU_ADJUST_RIGHT;
                }
            }
        }
        if self.active_pad.id.is_none() {
            self.reset_control_device();
        }
        let shell = matches!(self.screen, Screen::Shell);
        if let Some(ext) = &self.display_ext {
            let btns = ext.menu_buttons();
            if btns.pause {
                now |= 64;
            }
            if btns.back {
                now |= 32;
            }
            if btns.east {
                now |= game::kbm::MENU_EAST;
            }
            if btns.confirm {
                now |= 16;
            }
        }
        let held = if keyboard_drives { self.keys_held } else { 0 };
        let typing = self
            .front
            .as_ref()
            .is_some_and(|f| f.text_focus || f.name_typing());
        let letters = matches!(self.screen, Screen::Shell | Screen::Lobby) && !typing;
        let key_bits = |keys: u32| {
            let letter_bits = match letters {
                true => game::kbm::letter_menu_bits(keys),
                false => 0,
            };
            game::kbm::menu_bits(keys, shell) | letter_bits
        };
        let keys_now = key_bits(held);
        now |= keys_now;
        let tapped = std::mem::take(&mut self.keys_tapped);
        let tapped = key_bits(if keyboard_drives { tapped } else { 0 });
        self.key_menu_edges = game::kbm::menu_edges(keys_now, self.prev_key_menu, tapped, false);
        if self.paused {
            self.key_menu_edges |= game::kbm::nav_edges(self.key_menu_edges);
        }
        self.prev_key_menu = keys_now;
        let north_backs = self.paused;
        let prev = if source_changed {
            now
        } else {
            self.prev_menu_buttons
        };
        let mut edges = game::kbm::menu_edges(now, prev, tapped, north_backs);
        self.prev_menu_buttons = now;
        if self.paused {
            edges |= game::kbm::nav_edges(edges);
        }
        if self.split_start_seat.is_some() {
            edges |= 64;
        }
        edges
    }

    /// The keyboard's table follows the player who holds the keyboard (split: any seat the
    /// Players screen gave it), the first player's pad table follows the first player.
    pub fn sync_binding_context(&mut self) {
        let seat = self.keyboard_seat();
        let (keyboard, gamepad) = match self.walk.as_mut() {
            Some((walk, _)) => {
                let first = game::control_layout::current_of(walk, 0);
                let keyboard = match seat {
                    0 => first,
                    k => game::control_layout::current_of(walk, k),
                };
                (keyboard, first)
            }
            None => (None, None),
        };
        if keyboard != self.binding_context || gamepad != self.gamepad_context {
            self.binding_context = keyboard;
            self.gamepad_context = gamepad;
            self.refresh_context_bindings();
        }
    }

    pub fn refresh_context_bindings(&mut self) {
        // The keys are the keyboard player's own (split: their seat's profile), the first
        // player's pad table the host's.
        let kb_settings = self.keyboard_settings();
        let keyboard = game::control_layout::context_bindings(self.binding_context, kb_settings);
        let scoreboard_key = game::control_layout::scoreboard_key(kb_settings);
        let settings = &self.profile.settings;
        self.kbm.scoreboard_key = scoreboard_key;
        self.kbm.swap_context(
            &keyboard,
            game::control_layout::look_scale(self.binding_context),
        );
        self.context_gamepad = self
            .gamepad_context
            .and_then(|context| game::control_layout::context_gamepad(context, settings));
    }

    /// Sample the active gamepad into a sim PadState (walk mode); `look` is
    /// the right stick's look sensitivity. `learned`: the soldier's stick is
    /// scaled by the pad's learned range (on foot in a ground mode);
    /// otherwise the fixed [`input::STICK_FULL`] keeps vehicle, flyer and
    /// space input as it was.
    pub fn sample_pad(&mut self, look: f32, learned: bool) -> PadState {
        let Some(g) = &mut self.gilrs else {
            self.gameplay_stick.select(None);
            self.stick_range.reset();
            return PadState::default();
        };
        let was = self.active_pad.id;
        let map = &self.profile.settings.controller_bindings;
        if input::pump_tracking(g, &mut self.active_pad) {
            self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
            // A disconnect/reconnect can reuse the same gilrs ID between frames.
            self.gameplay_stick.select(None);
            self.stick_range.reset();
        } else if self.active_pad.id != was {
            self.pad_warning = input::active_pad_warning(g, map, &self.active_pad);
        }
        if self.loading_pad_blocked
            && loading::suppress_pad_until_release(
                &mut self.loading_pad_blocked,
                loading::pad_buttons_down(g),
            )
        {
            return PadState::default();
        }
        match input::active_gamepad(g, &self.active_pad) {
            Some((id, pad)) => {
                if self.gameplay_stick.controller != Some(id) {
                    self.stick_range.reset();
                }
                self.gameplay_stick.select(Some(id));
                let raw = [
                    pad.value(gilrs::Axis::LeftStickX),
                    pad.value(gilrs::Axis::LeftStickY),
                ];
                self.stick_range.feed(raw[0], raw[1]);
                let full = stick_full(&self.stick_range, learned);
                self.stick_sample = (raw, full);
                let (state, arms) = input::pad_from_gamepad_with_arms(
                    &pad,
                    self.context_gamepad
                        .as_ref()
                        .unwrap_or(&self.profile.settings.controller_bindings),
                    self.gameplay_stick.arms,
                    look,
                    full,
                );
                self.gameplay_stick.arms = arms;
                state
            }
            None => {
                self.gameplay_stick.select(None);
                self.stick_range.reset();
                self.stick_sample = ([0.0; 2], [0.0; 2]);
                PadState::default()
            }
        }
    }
}
