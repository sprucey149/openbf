//! Lobby App transitions, redraw loop, roster helpers, and host publishing.

use super::front::FrontShell;
use super::lan::{LanArgs, NetLink, NetplaySession};
use super::{App, Camera, MpDone, MpPage, Screen, TestRun};
use anyhow::Result;
use game::netplay::gc as gc_lan;
use game::netplay::lobby::{self as lb, GameNotice, HostInfo, LobbyPhase, LobbyPlayer, LobbyState};
use game::netplay::{ContentManifest, Link, PlayerProfile};
use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::sync::mpsc;
use ui::shell_feel::MenuSound;

impl App {
    /// The shell frame's Multiplayer page: the browser's replies, a lookup
    /// that finished, the presses.
    pub(in crate::windowed) fn step_mp(
        &mut self,
        front: &mut FrontShell,
        input: ui::menu::MenuInput,
        forget: bool,
        _dt: f32,
    ) -> Option<MpDone> {
        let build = game::netplay::build_id();
        let (done, clicks) = match front.mp.as_mut()? {
            MpPage::Host(h) => {
                let d = h.step(input).map(MpDone::Host);
                (d, h.take_clicks())
            }
            MpPage::Join(j) => {
                j.pump_targets();
                if let Some((b, t)) = j.browser.as_mut() {
                    use net::Clock;
                    b.pump(j.clock.now(), t);
                }
                j.hosts_heard(&build);
                if let Some(t) = j.test.as_mut() {
                    use net::Clock;
                    t.pump(j.clock.now(), &build);
                }
                let resolved = j
                    .resolving
                    .as_ref()
                    .and_then(|(text, rx)| match rx.try_recv() {
                        Ok(r) => Some(MpDone::Resolved(text.clone(), r)),
                        Err(mpsc::TryRecvError::Empty) => None,
                        Err(mpsc::TryRecvError::Disconnected) => Some(MpDone::Resolved(
                            text.clone(),
                            Err(std::io::Error::other("lookup failed")),
                        )),
                    });
                if resolved.is_some() {
                    j.resolving = None;
                }
                let d = resolved.or_else(|| j.page.step(input, forget).map(MpDone::Join));
                (d, j.page.take_clicks())
            }
        };
        for c in clicks {
            front.menus.cues.play(c);
        }
        done
    }

    /// A Multiplayer page's click or Enter in a text box: focus the row and
    /// press it.
    pub(in crate::windowed) fn after_mp_draw(
        &mut self,
        front: &mut FrontShell,
        d: ui::lobby::PageDraw,
    ) -> Option<MpDone> {
        if let (Some(i), Some(MpPage::Join(j))) = (d.secondary, front.mp.as_mut()) {
            // A right-click on a recent game forgets it.
            if matches!(j.page.row_ids().get(i), Some(ui::lobby::JoinRow::Recent(_))) {
                j.page.cursor = i;
                let forget = j.page.step(Default::default(), true).map(MpDone::Join);
                for c in j.page.take_clicks() {
                    front.menus.cues.play(c);
                }
                return forget;
            }
        }
        if d.clicked.is_none() && !d.submitted {
            return None;
        }
        let press = ui::menu::MenuInput {
            confirm: true,
            ..Default::default()
        };
        let (done, clicks) = match front.mp.as_mut()? {
            MpPage::Host(h) => {
                if let Some(i) = d.clicked {
                    h.cursor = i;
                    h.focus_text = h.row_ids().get(i) == Some(&ui::lobby::HostRow::Port);
                }
                (h.step(press).map(MpDone::Host), h.take_clicks())
            }
            MpPage::Join(j) => {
                if let Some(i) = d.clicked {
                    j.page.cursor = i;
                }
                (
                    j.page.step(press, false).map(MpDone::Join),
                    j.page.take_clicks(),
                )
            }
        };
        for c in clicks {
            front.menus.cues.play(c);
        }
        done
    }

    /// What a Multiplayer page asked for (after the shell frame).
    pub fn mp_done(&mut self, done: MpDone) {
        use ui::lobby::{HostCommand, JoinCommand};
        match done {
            MpDone::Host(HostCommand::Back) | MpDone::Join(JoinCommand::Back) => {
                if let Some(f) = self.front.as_mut() {
                    f.mp = None;
                    f.text_focus = false;
                }
            }
            MpDone::Host(HostCommand::Start {
                max_players,
                port,
                cheat_policy,
                lag_comp,
                awards,
            }) => {
                let opened = self.host_from_shell(max_players, port, cheat_policy, lag_comp);
                if let Some(n) = self.netplay.as_mut().filter(|_| opened.is_ok()) {
                    n.lobby.awards = awards;
                }
                match opened {
                    Ok(()) => self.enter_lobby(),
                    Err(e) => {
                        if let Some(MpPage::Host(h)) =
                            self.front.as_mut().and_then(|f| f.mp.as_mut())
                        {
                            h.message = Some(format!("Cannot host: {e:#}"));
                        }
                    }
                }
            }
            MpDone::Join(JoinCommand::Forget(i)) => {
                let recent = self.recent_games();
                if recent.forget(i) {
                    recent.save();
                }
                let rows = recent.rows(game::netplay::recent::now_unix());
                if let Some(MpPage::Join(j)) = self.front.as_mut().and_then(|f| f.mp.as_mut()) {
                    j.forgot(i, rows);
                }
            }
            MpDone::Join(JoinCommand::Connect(text)) => {
                if let Some(MpPage::Join(j)) = self.front.as_mut().and_then(|f| f.mp.as_mut()) {
                    self.join_name_hint = j.name_for(&text);
                    let (tx, rx) = mpsc::channel();
                    let lookup = text.clone();
                    // DNS can take seconds: off the frame loop.
                    std::thread::spawn(move || {
                        let _ = tx.send(net::transport::resolve(&lookup, net::DEFAULT_PORT));
                    });
                    j.page.status = Some(format!("Looking up {text}\u{2026}"));
                    j.resolving = Some((text, rx));
                }
            }
            MpDone::Join(JoinCommand::Test(text)) => {
                if let Some(MpPage::Join(j)) = self.front.as_mut().and_then(|f| f.mp.as_mut()) {
                    j.test = Some(TestRun::start(text));
                }
            }
            MpDone::Resolved(text, Err(e)) => {
                if let Some(MpPage::Join(j)) = self.front.as_mut().and_then(|f| f.mp.as_mut()) {
                    j.page.status = Some(format!("Cannot find {text}: {e}"));
                }
            }
            MpDone::Resolved(text, Ok(addr)) => match self.join_from_shell(&text, addr) {
                Ok(()) => self.enter_lobby(),
                Err(e) => {
                    if let Some(MpPage::Join(j)) = self.front.as_mut().and_then(|f| f.mp.as_mut()) {
                        j.page.status = Some(format!("Cannot join {text}: {e:#}"));
                    }
                }
            },
        }
    }

    pub(super) fn lan_args(&self, host: bool) -> LanArgs {
        let mut a = LanArgs::parse(&[], true).expect("defaults parse");
        a.host = host;
        a.assets = self.assets_dir.clone();
        a.missions = self.missions_dir.clone();
        a
    }

    pub(super) fn lan_profile(&self) -> PlayerProfile {
        let mut p = PlayerProfile::from_profile(&self.profile);
        p.name = lb::player_name(&self.profile.name);
        p
    }

    /// The Players screen's further seats as this machine's LAN players
    /// (issue #194 B19), when the Multiplayer page was opened from the
    /// Splitscreen mode list (`App.split_party`): each seated seat 1-3 with
    /// its Ready (or lent) profile, seat order. Empty otherwise.
    fn lan_locals(&self) -> Vec<super::lan::LanLocal> {
        use game::local_seats::SeatProfile;
        let (Some(owners), Some(front)) = (self.split_party.as_ref(), self.front.as_ref()) else {
            return Vec::new();
        };
        (1..input::owners::MAX_LOCAL_PLAYERS)
            .filter(|&seat| owners.is_seated(seat))
            .filter_map(|seat| {
                let p = match front.party.profile(seat) {
                    SeatProfile::Ready(p) => Some(p),
                    SeatProfile::Lent(_) => self.split_profiles[seat].as_ref(),
                    _ => None,
                }?;
                let mut profile = PlayerProfile::from_profile(p);
                profile.name = lb::player_name(&p.name);
                Some(super::lan::LanLocal {
                    seat: seat as u8,
                    name: profile.name.clone(),
                    profile,
                    slot: None,
                })
            })
            .collect()
    }

    /// Host Game's Start Hosting: the session is open, the lobby next.
    pub(super) fn host_from_shell(
        &mut self,
        max_players: u8,
        port: u16,
        cheat_policy: u32,
        lag_comp: bool,
    ) -> Result<()> {
        let mut args = self.lan_args(true);
        args.port = port;
        args.cheats = cheat_policy;
        let mut n = NetplaySession::host(args, self.lan_profile(), max_players, lag_comp)?;
        n.peer.cheat_policy = cheat_policy;
        n.add_host_locals(self.lan_locals());
        println!("lan: {}", n.status);
        self.netplay = Some(n);
        Ok(())
    }

    /// Join Game's Connect: the session is open (the lobby says when the
    /// host answers); the address joins the recent games once the host
    /// accepts ([`App::note_recent_game`]).
    pub(super) fn join_from_shell(&mut self, text: &str, addr: SocketAddr) -> Result<()> {
        let mut args = self.lan_args(false);
        args.addr = Some(text.to_owned());
        let mut n = NetplaySession::join_locals(args, self.lan_profile(), addr, self.lan_locals())?;
        n.status = format!("Connecting to {text}\u{2026}");
        n.recent.name_hint = std::mem::take(&mut self.join_name_hint);
        println!("lan: {}", n.status);
        self.netplay = Some(n);
        Ok(())
    }

    /// This computer's recent games, read (and seeded once from the active
    /// profile's old list) on first use; kept nowhere in tests.
    pub fn recent_games(&mut self) -> &mut game::netplay::recent::RecentGames {
        let legacy = &self.profile.settings.recent_hosts;
        self.recent_games.get_or_insert_with(|| {
            if cfg!(test) {
                game::netplay::recent::RecentGames::in_memory()
            } else {
                let path = game::profile::data_dir().join(game::netplay::recent::FILE_NAME);
                game::netplay::recent::RecentGames::load_or_import(&path, legacy)
            }
        })
    }

    /// Join Game's rows of the recent games.
    pub fn recent_rows(&mut self) -> Vec<ui::lobby::RecentRow> {
        self.recent_games().rows(game::netplay::recent::now_unix())
    }

    /// A guest's recent game (module header): written when the host
    /// accepts (`welcomed`), then kept up to date with the host's name and
    /// the round last played; the file is written only on a change.
    pub fn note_recent_game(&mut self, welcomed: bool) {
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        if n.is_host() || !(welcomed || n.recent.recorded) {
            return;
        }
        let Some(addr) = n.args.addr.clone() else {
            return;
        };
        n.recent.recorded = true;
        let name = n
            .names()
            .get(&0)
            .cloned()
            .unwrap_or_else(|| n.recent.name_hint.clone());
        let map = match n.lobby.state.as_ref().map(|s| &s.phase) {
            Some(LobbyPhase::InRound(label)) => label.clone(),
            _ => String::new(),
        };
        let mode = if map.is_empty() {
            String::new()
        } else {
            n.recent.mode.clone()
        };
        let recent = self.recent_games();
        let mut changed = false;
        if welcomed {
            recent.remember(&addr, &name, game::netplay::recent::now_unix());
            changed = true;
        }
        changed |= recent.update(&addr, &name, &map, &mode);
        if changed {
            recent.save();
        }
    }

    /// The shell hands over to the lobby screen.
    pub fn enter_lobby(&mut self) {
        self.close_overlays();
        if let Some(f) = self.front.as_mut() {
            f.mp = None;
            f.text_focus = false;
        }
        if let Some(n) = self.netplay.as_mut() {
            n.lobby.roster_nav.release();
        }
        self.screen = Screen::Lobby;
        self.sync_grab();
    }

    /// Out of the round in play (or its loading) into the lobby, the
    /// session kept; `line` says why.
    pub fn net_to_lobby(&mut self, line: Option<String>) {
        if self.loading.is_some() {
            self.finish_loading();
        }
        pak::set_overlay_scope(None);
        if self.walk.is_some() {
            let n = self.netplay.take();
            self.leave_battle();
            self.netplay = n;
        }
        if let Some(n) = self.netplay.as_mut() {
            n.peer.leave_round();
            n.loading = None;
            n.view.reset();
            // The player list held the pad when the round began; the lobby
            // comes back with its input free.
            n.lobby.roster_nav.release();
            if let Some(l) = line {
                n.lobby.say(l);
            }
        }
        self.close_overlays();
        self.screen = Screen::Lobby;
        self.sync_grab();
    }

    /// Keep a guest's fork copy of the host's campaign in its own Galactic
    /// Conquest save list (one file per host and campaign, `lan_<host>_<campaign>`,
    /// loadable solo) whenever a new state arrives.
    pub fn save_gc_peer_fork_if_dirty(&mut self) {
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        if n.is_host() || !n.lobby.gc_fork_dirty {
            return;
        }
        n.lobby.gc_fork_dirty = false;
        if cfg!(test) {
            return;
        }
        let Some(peer) = n.lobby.gc_peer.as_ref() else {
            return;
        };
        let host_name = n
            .names()
            .get(&0)
            .cloned()
            .unwrap_or_else(|| "host".to_owned());
        let dir = super::front::galactic::saves_dir(
            &game::profile::data_dir(),
            &self.profile.gc_folder(),
        );
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("lan gc: create fork dir failed: {e}");
            return;
        }
        let own_side = self.active_gc.as_ref().and_then(|g| g.lan_own_side());
        match peer.save_fork_copy(&dir, &host_name, own_side) {
            Ok(path) => {
                n.lobby.gc_last_fork_path = Some(path);
            }
            Err(e) => {
                eprintln!("lan gc: save peer fork copy failed: {e:#}");
            }
        }
    }

    /// Launch the host campaign's queued Galactic Conquest battle as an
    /// ordinary LAN `LoadRound` with `RoundSetup.gc = Some(battle)`, each
    /// human on its seat's side, benching any guest that lacks the map.
    pub fn host_launch_gc_battle(&mut self) {
        let Some((battle, seats)) = self
            .active_gc
            .as_ref()
            .filter(|g| g.is_lan_host())
            .and_then(|g| Some((g.next_battle()?, g.lan_seats())))
        else {
            return;
        };
        if !self.netplay.as_ref().is_some_and(|n| n.is_host()) {
            return;
        }
        let setup_res = {
            let n = self.netplay.as_ref().expect("session");
            n.host_gc_setup(
                &battle,
                &seats,
                &self.assets_dir,
                &self.missions_dir,
                &self.profile,
            )
        };
        let (setup, gc_side_for_team, benched) = match setup_res {
            Ok(v) => v,
            Err(e) => {
                let line = format!("The battle at {} could not start: {e:#}", battle.body);
                if let Some(g) = self.active_gc.as_mut() {
                    g.lan_battle_played();
                }
                if let Some(f) = self.front.as_mut() {
                    f.menus.galactic.status_message = Some(line.clone());
                }
                if let Some(n) = self.netplay.as_mut() {
                    n.lobby.say(line);
                }
                return;
            }
        };
        let label = format!("Galactic Conquest: {}", battle.body);
        {
            let n = self.netplay.as_mut().expect("session");
            for slot in benched {
                let name = n.name_of(slot);
                n.bench(
                    slot,
                    GameNotice::BackToLobby(gc_lan::bench_notice_text(&battle)),
                );
                n.lobby.say(format!("{name} waits for the next round"));
            }
            n.lobby.gc_active_battle = Some((battle.clone(), gc_side_for_team));
            n.lobby.phase = LobbyPhase::InRound(label.clone());
            n.lobby.round_map = Some((setup.map.clone(), label.clone()));
            n.lobby.round_mode = if battle.kind == galactic::BattleKind::Space {
                "Space Assault"
            } else {
                "Conquest"
            }
            .to_owned();
            n.lobby.ready.clear();
            n.lobby.results_at = None;
        }
        self.host_publish();
        let n = self.netplay.as_mut().expect("session");
        match n.host_start(&setup) {
            Ok(setup) => self.net_load(setup),
            Err(e) => {
                n.lobby.gc_active_battle = None;
                n.lobby.phase = LobbyPhase::Choosing;
                n.lobby.say(format!("Cannot start {label}: {e:#}"));
                if let Some(g) = self.active_gc.as_mut() {
                    g.lan_battle_played();
                }
            }
        }
    }

    /// The round's end screens were left (LAN §4.8): to the lobby, ready.
    pub fn net_round_finished(&mut self) {
        let winning_team = self.walk.as_ref().and_then(|(w, _)| w.sim.outcome);
        self.net_to_lobby(None);
        if let Some(n) = self.netplay.as_mut() {
            if n.is_host() {
                if let Some((_, gc_side_for_team)) = n.lobby.gc_active_battle.take() {
                    // The host's own seat's side; a round left early is that side's loss.
                    let host_side = self
                        .active_gc
                        .as_ref()
                        .and_then(|g| g.lan_seats().iter().find(|s| s.slot == 0).map(|s| s.side));
                    let winner_side =
                        gc_lan::lan_battle_winner(winning_team, gc_side_for_team, host_side);
                    let save_dir = super::front::galactic::saves_dir(
                        &game::profile::data_dir(),
                        &self.profile.gc_folder(),
                    );
                    let front = self
                        .front
                        .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
                    if let Some(g) = self.active_gc.as_mut() {
                        let line = match g.apply_battle_outcome(
                            winner_side,
                            &mut front.menus.galactic,
                            &save_dir,
                        ) {
                            Ok(()) => match g.last_result.as_ref() {
                                Some(r) if r.campaign_winner.is_some() => {
                                    "Galactic Conquest is decided".to_owned()
                                }
                                Some(r) => format!("The battle at {} is over", r.body),
                                None => String::new(),
                            },
                            Err(e) => format!("Galactic Conquest: {e}"),
                        };
                        if !line.is_empty() {
                            n.lobby.say(line);
                        }
                    }
                }
                if !matches!(n.lobby.phase, LobbyPhase::Results { .. }) {
                    n.round_decided();
                }
                // The host's machine (all its own players) is ready.
                n.lobby.ready.insert(n.peer.machine_of(0));
            }
        }
    }

    /// The session is over: back to the Multiplayer page, the guest's on
    /// Join Game with why.
    pub fn leave_lobby(&mut self, why: Option<String>) {
        let host = self.netplay.as_ref().is_some_and(|n| n.is_host());
        if let Some(n) = self.netplay.take() {
            n.shutdown();
        }
        self.close_overlays();
        self.init_shell();
        let recent = self.recent_rows();
        let front = self
            .front
            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
        front.menus.page = ui::shell_ps2::Page::Multiplayer;
        front.menus.on_page = 0.0;
        front.text_focus = false;
        front.mp = Some(if host {
            let mut p = MpPage::host();
            if let MpPage::Host(h) = &mut p {
                h.message = why;
            }
            p
        } else {
            let mut p = MpPage::join(recent);
            if let MpPage::Join(j) = &mut p {
                j.page.status = why;
            }
            p
        });
    }

    /// The lobby screen's frame (module header).
    pub fn redraw_lobby(&mut self, dt: f32) -> Result<()> {
        self.net_idle();
        if !matches!(self.screen, Screen::Lobby) {
            return Ok(());
        }
        let Some(n) = self.netplay.as_mut() else {
            self.init_shell();
            return Ok(());
        };
        if n.ended_done() {
            let why = n.ended.as_ref().map(|(t, _)| t.clone());
            self.leave_lobby(why);
            return Ok(());
        }
        let mut front = self
            .front
            .take()
            .unwrap_or_else(|| FrontShell::new(&self.assets_dir));
        if front.view.is_none() {
            if let Some(r) = &self.renderer {
                front.view = game::hud_feed::HudView::for_renderer(&self.assets_dir, r)
                    .map_err(|e| eprintln!("lobby: no BF2 HUD bake ({e:#})"))
                    .ok();
            }
        }
        let mut edges = self.menu_edges();
        edges |= front.repeat.step(self.prev_menu_buttons & 15, dt);
        let mut input = ui::menu::MenuInput {
            up: edges & 1 != 0,
            down: edges & 2 != 0,
            left: edges & 4 != 0,
            right: edges & 8 != 0,
            confirm: edges & 16 != 0,
            back: edges & 32 != 0,
        };
        // The roster panel first (issue #168): Square / X / Space moves the
        // pad into it; while it holds the input the screen under it sees
        // none, and Back closes the list instead of leaving the lobby.
        if let Some(n) = self.netplay.as_mut() {
            let host = n.is_host();
            let rows = roster_rows(n);
            let toggle = edges & game::kbm::MENU_SQUARE != 0;
            let was = n.lobby.roster_nav;
            let kick = n.lobby.roster_nav.input(toggle, input, &rows, host);
            if toggle || was.active() {
                if n.lobby.roster_nav != was {
                    front.menus.cues.play(MenuSound::Select);
                }
                input = ui::menu::MenuInput::default();
                edges = 0;
            }
            if let Some(slot) = kick {
                front.menus.cues.play(MenuSound::Accept);
                lobby_kick(n, slot);
            }
        }
        front.menus.tick(dt);
        let wheel = self.shell_pointer.take_wheel();
        let mut pointer = self.shell_pointer.take_frame();
        let n = self.netplay.as_mut().expect("session");
        if n.lobby.over_panel {
            pointer = pointer.map(|(p, _)| (p, false));
        }
        let click = pointer.is_some_and(|(_, c)| c);
        // The setup screen, built at the lobby's first frame.
        self.ensure_lobby_ia();
        let n = self.netplay.as_mut().expect("session");
        let host = n.is_host();
        let mut leave = false;
        let mut launch_next = false;
        let mut open_gc = false;
        if host {
            self.host_lobby_restrict();
            let n = self.netplay.as_mut().expect("session");
            let choosing = n.lobby.phase == LobbyPhase::Choosing;
            let mut ia = n.lobby.ia.take().expect("setup screen");
            let command = if choosing {
                self.step_instant(
                    front.view.as_ref(),
                    &mut ia,
                    input,
                    edges,
                    wheel,
                    pointer,
                    click,
                    dt,
                )
            } else {
                None
            };
            for s in ia.take_clicks() {
                front.menus.cues.play(s);
            }
            let n = self.netplay.as_mut().expect("session");
            let mut prefs = None;
            match command {
                Some(ui::shell::IaCommand::Back) => leave = true,
                Some(ui::shell::IaCommand::Launch(rows)) if !rows.is_empty() => {
                    n.lobby.playlist = rows.into();
                    n.lobby.session = Some(ia.options);
                    n.lobby.played = 0;
                    launch_next = true;
                }
                Some(ui::shell::IaCommand::Prefs) => prefs = Some(ia.options),
                _ => {}
            }
            n.lobby.ia = Some(ia);
            if let Some(options) = prefs {
                self.keep_session_prefs(&options);
            }
            let n = self.netplay.as_mut().expect("session");
            match n.lobby.phase.clone() {
                LobbyPhase::Results { .. } => {
                    // Ready is a machine's (B19): one answer for all its players.
                    let ready = &n.lobby.ready;
                    let all = n.peer.guests().values().all(|g| ready.contains(&g.machine));
                    let waited = n
                        .lobby
                        .results_at
                        .is_some_and(|t| t.elapsed().as_secs_f32() >= lb::READY_WAIT_SECS);
                    n.lobby.phase = LobbyPhase::Results {
                        ready: ready.iter().copied().collect(),
                    };
                    if ready.contains(&0) && (all || waited) {
                        launch_next = true;
                    }
                }
                // The host is here, so no round is in play (a load failed).
                LobbyPhase::InRound(_) => n.lobby.phase = LobbyPhase::Choosing,
                LobbyPhase::Choosing => {}
            }
            if input.back && !choosing {
                leave = true;
            }
            // The session type: Select / Tab (or the lobby's button) opens
            // the galaxy's setup screens for everyone (`lan_gc`).
            if choosing
                && edges & game::kbm::MENU_MAP != 0
                && super::lan_gc::host_gc_offered(&self.assets_dir)
            {
                front.menus.cues.play(MenuSound::Accept);
                n.lobby.gc_open = true;
            }
        } else {
            // A guest: the host's screen, read-only; only Back (leave) and
            // the player list (taken above).
            let lobby = &mut n.lobby;
            if lobby.state_new {
                lobby.state_new = false;
                if let (Some(s), Some(ia)) = (lobby.state.as_ref(), lobby.ia.as_mut()) {
                    let missing = s.apply_to(ia, &lobby.full);
                    if !missing.is_empty() && !lobby.missing_said {
                        lobby.missing_said = true;
                        let line = format!(
                            "Not installed here: {} (the host lists only maps every player has)",
                            missing.join(", ")
                        );
                        lobby.say(line);
                    }
                }
            }
            // Waiting at the results (or benched): this guest is ready.
            let results = matches!(
                lobby.state.as_ref().map(|s| &s.phase),
                Some(LobbyPhase::Results { .. })
            );
            let round = n.peer.round_id();
            if results && n.lobby.ready_sent != Some(round) {
                n.lobby.ready_sent = Some(round);
                if let NetLink::Client(s) = &n.link {
                    s.send(net::ClientCommand::Ready {
                        round_id: round,
                        profile: n.current_profile(&self.profile).encode(),
                    });
                }
                n.ready_locals(round);
            }
            if input.back {
                front.menus.cues.play(MenuSound::Exit);
                leave = true;
            }
        }
        if leave {
            self.front = Some(front);
            self.leave_lobby(None);
            return Ok(());
        }
        if launch_next {
            self.front = Some(front);
            self.host_next_round();
            if !matches!(self.screen, Screen::Lobby) {
                return Ok(());
            }
            front = self.front.take().expect("front");
        }
        if let Some(n) = self.netplay.as_mut().filter(|n| n.is_host()) {
            open_gc = std::mem::take(&mut n.lobby.gc_open) && n.lobby.phase == LobbyPhase::Choosing;
        }
        if open_gc {
            self.front = Some(front);
            self.host_open_gc();
            if !matches!(self.screen, Screen::Lobby) {
                return Ok(());
            }
            front = self.front.take().expect("front");
        }
        self.host_publish();
        self.draw_lobby(&mut front, dt)?;
        front.play_cues(self.audio.as_mut(), dt);
        self.step_shell_music(&mut front, dt);
        self.front = Some(front);
        Ok(())
    }

    /// The setup screen the lobby shows (the host's, or a guest's copy the
    /// host's state is drawn on), built once a session.
    fn ensure_lobby_ia(&mut self) {
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        if n.lobby.ia.is_some() {
            return;
        }
        let mut ia = game::shell_ia::lobby_instant_action(
            &self.assets_dir,
            &self.missions_dir,
            self.profile.settings.difficulty,
        );
        ia.options.num_bots = self.profile.settings.team_size_pct as i32;
        ia.options.con_numbots = self.profile.settings.team_size_pct as i32;
        ia.options.con_mult = self.profile.settings.reinforcement_pct as i32;
        n.lobby.full = ia.maps.clone();
        n.lobby.ia = Some(ia);
    }

    /// The host's list kept to what every connected player can play.
    fn host_lobby_restrict(&mut self) {
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        let common = common_content(n);
        if n.lobby.common.as_ref() == Some(&common) {
            return;
        }
        let addon = n.lobby.content.addon_heroes;
        let lobby = &mut n.lobby;
        let lines = match lobby.ia.as_mut() {
            Some(ia) => lb::restrict(ia, &lobby.full, &common, addon),
            None => Vec::new(),
        };
        lobby.common = Some(common);
        for l in lines {
            lobby.say(l);
        }
    }

    /// The host's next playlist row (LAN §4.8), or back to its setup
    /// screen after the last.
    fn host_next_round(&mut self) {
        // After a Galactic Conquest battle (its stats and the ready check):
        // everyone back on the galaxy, the battle's result first.
        if self.active_gc.as_ref().is_some_and(|g| g.is_lan_host()) {
            if let Some(n) = self.netplay.as_mut() {
                n.lobby.phase = LobbyPhase::Choosing;
                n.lobby.ready.clear();
                n.lobby.results_at = None;
            }
            self.gc_lan_show();
            return;
        }
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        // The roster may have changed since Launch: rows (and the addon
        // heroes) not every connected player has now are dropped here.
        let common = common_content(n);
        let mut session = n.lobby.session.unwrap_or_default();
        let mut lines = Vec::new();
        let next = lb::next_playable_row(
            &mut n.lobby.playlist,
            &mut session,
            &common,
            n.lobby.content.addon_heroes,
            &mut lines,
        );
        if n.lobby.session.is_some() {
            n.lobby.session = Some(session);
        }
        for l in lines {
            n.lobby.say(l);
        }
        let Some(row) = next else {
            n.lobby.phase = LobbyPhase::Choosing;
            n.lobby.ready.clear();
            n.lobby.results_at = None;
            if let Some(ia) = n.lobby.ia.as_mut() {
                ia.enter();
            }
            n.lobby
                .say("The playlist is over: choose the next one".into());
            return;
        };
        let pos = n.lobby.played;
        n.lobby.played += 1;
        let setup = n.host_row_setup(&row, &session, &self.profile, pos);
        n.lobby.phase = LobbyPhase::InRound(row.label.clone());
        n.lobby.round_map = Some((row.key.clone(), row.label.clone()));
        n.lobby.round_mode = row.mode.english().to_owned();
        n.lobby.ready.clear();
        n.lobby.results_at = None;
        self.session = session;
        self.host_publish();
        let n = self.netplay.as_mut().expect("session");
        match n.host_start(&setup) {
            Ok(setup) => self.net_load(setup),
            Err(e) => n.lobby.say(format!("Cannot start {}: {e:#}", row.label)),
        }
    }

    /// The host's lobby state and discovery blob, sent when they change.
    pub fn host_publish(&mut self) {
        let Some(n) = self.netplay.as_mut().filter(|n| n.is_host()) else {
            return;
        };
        // A command-line host starts its first round before any lobby
        // frame: its setup screen is built here, so the roster (names over
        // heads, the scoreboard, pings) reaches the guests in that round too.
        if n.lobby.ia.is_none() {
            self.ensure_lobby_ia();
            self.host_lobby_restrict();
        }
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        let Some(ia) = n.lobby.ia.as_ref() else {
            return;
        };
        let mut s = LobbyState::from_ia(ia);
        s.phase = match &n.lobby.phase {
            LobbyPhase::Results { .. } => LobbyPhase::Results {
                ready: n.lobby.ready.iter().copied().collect(),
            },
            p => p.clone(),
        };
        s.cheat_policy = n.args.cheats;
        s.lag_comp = n.lobby.lag_comp;
        s.awards = n.lobby.awards;
        s.max_players = n.lobby.max_players;
        s.roster = host_roster(n);
        s.message = n.lobby.lines.back().map(|(l, _)| l.clone());
        // The host's Galactic Conquest campaign rides on every state
        // (`netplay::gc`); a galaxy chunk too, while one is out.
        let now_s = n.lobby.gc_clock.elapsed().as_secs_f64();
        s.gc = self.active_gc.as_mut().and_then(|g| g.lan_envelope(now_s));
        let mut bytes = s.encode();
        if bytes.len() > net::msg::MAX_LOBBY {
            if let Some(env) = s.gc.as_mut() {
                env.chunk = None;
            }
            bytes = s.encode();
        }
        if bytes != n.lobby.sent {
            n.lobby.sent = bytes.clone();
            n.link.host(net::HostCommand::SetLobby(bytes));
        }
        let info = HostInfo {
            name: n.profile.name.clone(),
            map: n
                .lobby
                .round_map
                .as_ref()
                .map(|(_, l)| l.clone())
                .unwrap_or_default(),
            mode: if n.lobby.round_map.is_some() {
                n.lobby.round_mode.clone()
            } else {
                String::new()
            },
            players: (n.peer.local_count() + n.peer.guests().len()) as u8,
            max_players: n.lobby.max_players,
            protocol: net::PROTOCOL,
            build: game::netplay::build_id(),
            session: n.lobby.host_session,
        }
        .encode();
        if info != n.lobby.info_sent {
            n.lobby.info_sent = info.clone();
            n.link.host(net::HostCommand::SetInfo(info));
        }
    }

    /// Draws the lobby: the setup screen (or the waiting line), the roster
    /// and the status.
    fn draw_lobby(&mut self, front: &mut FrontShell, dt: f32) -> Result<()> {
        let prompts = ui::lobby::RosterPrompts::of(&self.current_icons());
        let Some(n) = self.netplay.as_mut() else {
            return Ok(());
        };
        let host = n.is_host();
        let roster = roster_rows(n);
        let phase = if host {
            Some(n.lobby.phase.clone())
        } else {
            n.lobby.state.as_ref().map(|s| s.phase.clone())
        };
        let status = match (&phase, host) {
            (None, _) => Some(n.status.clone()),
            (Some(LobbyPhase::Choosing), false) if n.lobby.gc_peer.is_some() => {
                Some("The host is setting up Galactic Conquest\u{2026}".to_owned())
            }
            (Some(LobbyPhase::Choosing), false) => Some("The host is choosing\u{2026}".to_owned()),
            (Some(LobbyPhase::Choosing), true) => None,
            (Some(LobbyPhase::InRound(map)), _) => Some(format!(
                "The host is playing {map}; you join the next round"
            )),
            (Some(LobbyPhase::Results { ready }), _) => {
                // Counted by machine: one Ready answers for its players (B19).
                let machines: BTreeSet<u8> = roster.iter().map(|r| r.machine).collect();
                Some(format!(
                    "Waiting for other players ({}/{} ready)",
                    ready.iter().filter(|m| machines.contains(m)).count(),
                    machines.len()
                ))
            }
        };
        let lines = n.lobby.lines();
        let banner = n.banner_text().map(str::to_owned);
        let awards = match n.lobby.state.as_ref().filter(|_| !host) {
            Some(s) => s.awards,
            None => n.lobby.awards,
        };
        let title = format!(
            "Players {}/{} \u{b7} Awards {}",
            roster.len(),
            n.lobby
                .state
                .as_ref()
                .map_or(n.lobby.max_players, |s| s.max_players.max(1)),
            if awards { "On" } else { "Off" }
        );
        let ia = n.lobby.ia.clone().filter(|_| phase.is_some());
        // The movie behind every page but the mission list (§1.1).
        let movie_name = front.menus.movie();
        let mut has_movie = false;
        if let Some(m) = front.movie.as_mut() {
            m.play(movie_name);
            if let Some((rgba, w, h)) = m.frame(dt) {
                if let Some(v) = front.view.as_mut() {
                    v.set_movie_frame(rgba, w, h);
                }
            }
            has_movie = m.shown;
        }
        // The session type (LAN GC is hidden unless opted in, `gc_lan::LAN_GC_ENV`).
        let choosing_now = phase == Some(LobbyPhase::Choosing);
        let gc_offer = host && choosing_now && super::lan_gc::host_gc_offered(&self.assets_dir);
        let mut gc_clicked = false;
        let mut kicked = None;
        let mut over_panel = false;
        let mut nav = n.lobby.roster_nav;
        if let (Some(r), Some(overlay), Some(window)) =
            (&mut self.renderer, &mut self.overlay, &self.window)
        {
            let (w, h) = r.size();
            if let Some(v) = front.view.as_mut() {
                match ia.as_ref() {
                    Some(ia) => {
                        let shown = has_movie && ia.page != ui::shell::Page::Missions;
                        v.update_instant(&front.menus, ia, shown, [w, h]);
                    }
                    None => {
                        front.menus.covered = true;
                        v.update_shell(&front.menus, has_movie, [w, h]);
                    }
                }
            }
            let paint = overlay.begin(window, |ctx| {
                if let Some(t) = &status {
                    ui::lobby::draw_status(ctx, t);
                }
                if phase.is_some() {
                    kicked = ui::lobby::draw_roster(
                        ctx, &title, &roster, host, &lines, &mut nav, &prompts,
                    );
                    if gc_offer {
                        use ui::egui::{Align2, Area, Color32, Frame, Id, Margin};
                        Area::new(Id::new("lan_gc_session"))
                            .anchor(Align2::LEFT_TOP, ui::egui::vec2(12.0, 12.0))
                            .show(ctx, |ui| {
                                Frame::new()
                                    .fill(Color32::from_black_alpha(190))
                                    .inner_margin(Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        if ui.button("Galactic Conquest (Select / Tab)").clicked() {
                                            gc_clicked = true;
                                        }
                                    });
                            });
                    }
                }
                if let Some(t) = &banner {
                    super::lan::draw_banner(ctx, t);
                }
                over_panel = ctx.is_pointer_over_area();
            });
            let view = &mut front.view;
            r.render_with_overlay(
                &Camera::default(),
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, target, size| {
                    if let Some(v) = view.as_mut() {
                        v.paint(dev, q, enc, target, size);
                    }
                    overlay.paint(&paint, dev, q, enc, target, size)
                }),
            )?;
        }
        if let Some(n) = self.netplay.as_mut() {
            n.lobby.over_panel = over_panel;
            n.lobby.roster_nav = nav;
            if let Some(slot) = kicked {
                lobby_kick(n, slot);
            }
        }
        if gc_clicked {
            if let Some(n) = self.netplay.as_mut() {
                front.menus.cues.play(MenuSound::Accept);
                n.lobby.gc_open = true;
            }
        }
        Ok(())
    }
}

/// The host removes guest `machine` (its first slot) from the game, every
/// player on it (the roster's Kick, by pointer or pad; B19). The host's own
/// players are never kicked.
pub(super) fn lobby_kick(n: &mut NetplaySession, machine: u8) {
    if !n.is_host() || n.peer.host_local(machine) {
        return;
    }
    let rows = roster_rows(n);
    let mut names = ui::lobby::machine_names(&rows, machine);
    if names.is_empty() {
        names = format!("Player {}", u32::from(machine) + 1);
    }
    // The network core kicks the slot's whole connection.
    n.link.host(net::HostCommand::Kick {
        slot: machine,
        ban: false,
    });
    let were = if rows.iter().filter(|r| r.machine == machine).count() > 1 {
        "were"
    } else {
        "was"
    };
    n.lobby.say(format!("{names} {were} removed from the game"));
}

/// The roster panel's rows: the host's own roster, or the one the host
/// last sent, with each player's ready mark.
pub(super) fn roster_rows(n: &NetplaySession) -> Vec<ui::lobby::RosterRow> {
    let host = n.is_host();
    let players = if host {
        host_roster(n)
    } else {
        n.lobby
            .state
            .as_ref()
            .map(|s| s.roster.clone())
            .unwrap_or_default()
    };
    let rows = players
        .into_iter()
        .map(|p| {
            // Ready is the machine's (B19).
            let ready = match &n.lobby.phase {
                LobbyPhase::Results { ready } if host => ready.contains(&p.machine),
                _ => match n.lobby.state.as_ref().map(|s| &s.phase) {
                    Some(LobbyPhase::Results { ready }) => ready.contains(&p.machine),
                    _ => false,
                },
            };
            ui::lobby::RosterRow {
                slot: p.slot,
                machine: p.machine,
                name: p.name,
                ping_ms: p.ping_ms,
                addon: p.addon,
                team: p
                    .team
                    .map_or_else(|| "Auto".into(), |t| format!("{}", t + 1)),
                ready,
            }
        })
        .collect();
    ui::lobby::group_rows(rows)
}

impl NetplaySession {
    /// The session's players by slot with their pings: the host's own
    /// roster, or the latest a guest heard (the host keeps sending it in a
    /// round).
    pub fn roster(&self) -> Vec<LobbyPlayer> {
        if self.is_host() {
            host_roster(self)
        } else {
            self.lobby
                .state
                .as_ref()
                .map(|s| s.roster.clone())
                .unwrap_or_default()
        }
    }
}

/// What every connected player can play now: the host's content and each
/// guest's that has a readable manifest, intersected.
pub fn common_content(n: &NetplaySession) -> ContentManifest {
    let guests: Vec<&ContentManifest> = n
        .peer
        .guests()
        .values()
        .filter_map(|g| g.content.as_ref())
        .collect();
    ContentManifest::intersect(std::iter::once(&n.lobby.content).chain(guests))
}

/// The host's roster: itself, then every connected guest.
pub(super) fn host_roster(n: &NetplaySession) -> Vec<LobbyPlayer> {
    let pings: std::collections::BTreeMap<u8, u32> = match &n.link {
        NetLink::Host(s) => s
            .stats()
            .peers
            .iter()
            .map(|p| (p.slot, p.rtt_ms.round() as u32))
            .collect(),
        NetLink::Client(_) => Default::default(),
    };
    // The host's own players (B19): slot 0, then its further locals with the
    // unique names the network core gave them.
    let own = n.locals.iter().filter_map(|l| {
        let slot = l.slot.filter(|s| n.peer.host_local(*s))?;
        Some(LobbyPlayer {
            slot,
            machine: 0,
            name: l.name.clone(),
            ping_ms: None,
            addon: n.lobby.content.addon_heroes,
            team: None,
        })
    });
    std::iter::once(LobbyPlayer {
        slot: 0,
        machine: 0,
        name: n.profile.name.clone(),
        ping_ms: None,
        addon: n.lobby.content.addon_heroes,
        team: None,
    })
    .chain(own)
    .chain(n.peer.guests().iter().map(|(slot, g)| {
        LobbyPlayer {
            slot: *slot,
            machine: g.machine,
            name: g.name.clone(),
            // A machine's one link: its first slot's figures.
            ping_ms: Some(
                pings
                    .get(slot)
                    .or_else(|| pings.get(&g.machine))
                    .copied()
                    .unwrap_or(0),
            ),
            addon: g.content.as_ref().is_some_and(|c| c.addon_heroes),
            team: None,
        }
    }))
    .collect()
}
