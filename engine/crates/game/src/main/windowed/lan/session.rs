//! Runtime NetplaySession loop, event polling, cheats, pause/morse actions, and net meter.

use super::{
    log, note_load, CheatRow, GcPollLink, NetAction, NetLink, NetplaySession, BANNER_SECS,
    ENDED_SECS,
};
use anyhow::Result;
use core::sim::PadState;
use game::netplay::{
    cheat_bits, cheat_index, GameCommand, GameNotice, GameRequest, LeftWhy, Link, LobbyPhase,
    MeterPeer, Mode, NetMeter, Notice, RoundSetup, ALL_SLOTS,
};
use game::walk::WalkSim;
use net::{HostCommand, LeaveReason};
use std::time::Instant;

impl NetplaySession {
    /// The loading screen built the round.
    pub fn round_built(&mut self, walk: &mut WalkSim) {
        self.view.reset();
        self.lobby.groups = walk.sim.static_digest_groups();
        self.peer.round_built(&mut self.link, walk);
        if !self.is_host() {
            let t = self.now_s();
            if let Some(line) = self.diag.built(t) {
                log(&line);
            }
        }
    }

    /// The round in play was decided (its outcome stepped): the host ends
    /// the round's bundles and opens the ready check (LAN §4.8).
    pub fn round_decided(&mut self) {
        if !self.is_host() || matches!(self.lobby.phase, LobbyPhase::Results { .. }) {
            return;
        }
        self.link.host(HostCommand::EndRound);
        self.lobby.phase = LobbyPhase::Results { ready: Vec::new() };
        self.lobby.ready.clear();
        self.lobby.results_at = Some(Instant::now());
        self.lobby.round_map = None;
    }

    /// A guest's notice to this session (`GameNotice` bytes): back to the
    /// lobby with its line, if it is one.
    fn game_notice(&self, bytes: &[u8]) -> Option<String> {
        match GameNotice::decode(bytes)? {
            GameNotice::DigestMismatch { map, groups } => Some(
                game::netplay::lobby::digest_mismatch_text(&map, &groups, &self.lobby.groups),
            ),
            GameNotice::BackToLobby(text) => Some(text),
        }
    }

    /// The host sends `slot` to the lobby with `notice` (LAN §4.3).
    pub fn bench(&mut self, slot: u8, notice: GameNotice) {
        self.link.host(HostCommand::Notice {
            slot: Some(slot),
            data: notice.encode(),
        });
        self.link.host(HostCommand::Bench(slot));
    }

    /// A human-readable leave reason.
    fn left_text(reason: LeaveReason) -> &'static str {
        match reason {
            LeaveReason::Left => "left",
            LeaveReason::Timeout => "timed out",
            LeaveReason::Kicked => "was kicked",
            LeaveReason::Replaced => "reconnected",
            LeaveReason::FellBehind => "could not keep up and was dropped",
        }
    }

    pub fn name_of(&self, slot: u8) -> String {
        self.peer
            .guests()
            .get(&slot)
            .map(|g| g.name.clone())
            .or_else(|| self.names.get(&slot).cloned())
            .unwrap_or_else(|| format!("Player {}", u32::from(slot) + 1))
    }

    /// Every human's session name this peer has heard, by slot (the kill
    /// feed's and the stats pages' names, issue #168).
    pub fn names(&self) -> &std::collections::BTreeMap<u8, String> {
        &self.names
    }

    /// Learns the names of the roster as it stands (the host's own, or
    /// the one the host last sent).
    fn learn_names(&mut self) {
        for p in self.roster() {
            // This machine's further players (B19) take the unique name the
            // host gave them, profile too (a guest's are only told it here).
            if let Some(l) = self.locals.iter_mut().find(|l| l.slot == Some(p.slot)) {
                if l.name != p.name {
                    l.name.clone_from(&p.name);
                    l.profile.name.clone_from(&p.name);
                }
            }
            if self.names.get(&p.slot) != Some(&p.name) {
                self.names.insert(p.slot, p.name);
            }
        }
    }

    /// The session time for a diagnostic line (`netplay::diag`).
    fn now_s(&self) -> f64 {
        self.began.elapsed().as_secs_f64()
    }

    /// One frame of the session's events: the rounds to build, the lines
    /// to show, the end.
    pub fn poll(&mut self) -> Vec<NetAction> {
        let mut out = Vec::new();
        // Before this frame's notices: a guest who leaves now keeps the
        // name the roster gave him.
        self.learn_names();
        let mut gc_requests = Vec::new();
        let notices = {
            let mut adapter = GcPollLink {
                inner: &mut self.link,
                gc_requests: &mut gc_requests,
            };
            self.peer.poll(&mut adapter)
        };
        if self.is_host() {
            for (slot, req) in gc_requests {
                let machine = self.peer.machine_of(slot);
                out.push(NetAction::GcRequest { machine, req });
            }
        }
        for n in notices {
            match n {
                Notice::Welcome { slot } => {
                    // A guest's further players' slots, in its `Hello`'s order (B19).
                    let extra: Vec<u8> = self.peer.extra_locals().iter().map(|q| q.slot).collect();
                    for (l, s) in self.locals.iter_mut().zip(extra) {
                        l.slot = Some(s);
                    }
                    self.status = format!("Connected as player {slot}; waiting for the round");
                    out.push(NetAction::Welcomed);
                }
                Notice::Load {
                    setup,
                    joining,
                    round_id,
                } => {
                    self.status = format!(
                        "Loading {} {}{}",
                        setup.map,
                        setup.mode,
                        if joining { " (joining)" } else { "" }
                    );
                    self.start = None;
                    if let Some(m) = ui::shell::MODES.iter().find(|m| m.subst() == setup.mode) {
                        self.recent.mode = m.english().to_owned();
                    }
                    let rejoin = note_load(&mut self.round_in_play, round_id, joining);
                    let what = format!("{} {}", setup.map, setup.mode);
                    let t = self.now_s();
                    log(&self.diag.load_began(t, round_id, &what, joining, []));
                    for h in &setup.humans {
                        self.names.insert(h.slot, h.name.clone());
                    }
                    out.push(NetAction::Load { setup, rejoin });
                }
                Notice::Rejected { reason, detail } => {
                    let why = game::netplay::lobby::reject_text(
                        reason,
                        &detail,
                        &game::netplay::build_id(),
                    );
                    out.push(NetAction::Ended(why));
                }
                Notice::Disconnected(r) => out.push(NetAction::Ended(
                    match r {
                        net::client::DisconnectReason::HostLeft => "The host left the game",
                        net::client::DisconnectReason::Timeout => "Lost the connection to the host",
                        net::client::DisconnectReason::Left => "You left the battle",
                    }
                    .into(),
                )),
                Notice::BadSetup(e) => out.push(NetAction::Ended(format!(
                    "Cannot read the host's battle: {e}"
                ))),
                Notice::PlayerJoined {
                    slot,
                    name,
                    reconnect,
                } => {
                    self.names.insert(slot, name.clone());
                    let target = self
                        .peer
                        .guests()
                        .get(&slot)
                        .and_then(|g| g.content.as_ref())
                        .map(|c| c.target.clone())
                        .unwrap_or_default();
                    let t = self.now_s();
                    log(&self.diag.joined(t, slot, &name, &target, reconnect));
                    out.push(NetAction::Line(format!(
                        "{name} {}",
                        if reconnect { "reconnected" } else { "joined" }
                    )));
                    let guest_content = self
                        .peer
                        .guests()
                        .get(&slot)
                        .and_then(|g| g.content.as_ref());
                    if let Some(reason) =
                        game::netplay::lobby::guest_mod_mismatch(&self.lobby.content, guest_content)
                    {
                        let line = format!("{name}: {reason}");
                        self.lobby.say(line.clone());
                        out.push(NetAction::Line(line));
                        if self.lobby.round_map.is_some() {
                            self.bench(slot, GameNotice::BackToLobby(reason));
                        }
                    } else if let Some((battle, _)) = self.lobby.gc_active_battle.clone() {
                        if guest_content
                            .is_some_and(|c| !game::netplay::gc::peer_can_play_battle(c, &battle))
                        {
                            self.bench(
                                slot,
                                GameNotice::BackToLobby(game::netplay::gc::bench_notice_text(
                                    &battle,
                                )),
                            );
                            self.lobby.say(format!("{name} waits for the next round"));
                        }
                    } else if let Some((key, label)) = self.lobby.round_map.clone() {
                        // A mid-round joiner without the map waits in the lobby
                        // (one with it is checked by its build's digests).
                        if guest_content.is_some_and(|c| !c.maps.contains(&key)) {
                            self.bench(
                                slot,
                                GameNotice::BackToLobby(format!(
                                    "You do not have {label}; you join the next round"
                                )),
                            );
                            self.lobby.say(format!("{name} waits for the next round"));
                        }
                    }
                    if self.is_host() {
                        out.push(NetAction::GcJoined { slot });
                    }
                }
                Notice::DesyncReport(path) => out.push(NetAction::Line(format!(
                    "Desync report saved: {}",
                    path.display()
                ))),
                Notice::DesyncReportFailed(e) => {
                    out.push(NetAction::Line(format!("Desync report not saved: {e}")))
                }
                Notice::GuestCaughtUp { slot, .. } => out.push(NetAction::Line(format!(
                    "{} entered the battle",
                    self.name_of(slot)
                ))),
                Notice::PlayerLeft { slot, reason } => {
                    let (t, name) = (self.now_s(), self.name_of(slot));
                    log(&self.diag.left(t, slot, &name, reason));
                    out.push(NetAction::Line(format!(
                        "{name} {}",
                        Self::left_text(reason)
                    )));
                    if self.is_host() {
                        out.push(NetAction::GcLeft { slot });
                    }
                }
                Notice::GuestTrouble { slot, on } => {
                    let (t, name) = (self.now_s(), self.name_of(slot));
                    if let Some(line) = self.diag.guest_trouble(t, slot, &name, on) {
                        log(&line);
                    }
                }
                Notice::HostTrouble(on) => {
                    let t = self.now_s();
                    if let Some(line) = self.diag.host_trouble(t, on) {
                        log(&line);
                    }
                }
                Notice::GuestLoaded { slot } => {
                    let (t, name) = (self.now_s(), self.name_of(slot));
                    if let Some(line) = self.diag.guest_loaded(t, slot, &name) {
                        log(&line);
                    }
                }
                Notice::DigestMismatch { slot, start, .. } => {
                    let label = self
                        .lobby
                        .round_map
                        .as_ref()
                        .map_or_else(|| "the map".to_owned(), |(_, l)| l.clone());
                    let groups = self
                        .lobby
                        .groups
                        .iter()
                        .map(|(n, d)| ((*n).to_owned(), *d))
                        .collect();
                    let notice = if start {
                        // Equal static digests, a different battle at tick 0.
                        GameNotice::BackToLobby(format!(
                            "Your copy of {label} starts the battle differently from the host's (the opening state)"
                        ))
                    } else {
                        GameNotice::DigestMismatch {
                            map: label.clone(),
                            groups,
                        }
                    };
                    self.bench(slot, notice);
                    let line = format!(
                        "{}'s copy of {label} plays differently from the host's; they wait in the lobby",
                        self.name_of(slot)
                    );
                    self.lobby.say(line.clone());
                    out.push(NetAction::Line(line));
                }
                // Ready is a machine's (B19): its local 0 speaks for it.
                Notice::PeerReady { slot } => {
                    self.lobby.ready.insert(self.peer.machine_of(slot));
                }
                Notice::LocalAdded { seat, added } => match added {
                    Ok((slot, name)) => {
                        if let Some(l) = self.locals.iter_mut().find(|l| l.seat == seat) {
                            l.slot = Some(slot);
                            l.name.clone_from(&name);
                            l.profile.name.clone_from(&name);
                        }
                        self.names.insert(slot, name.clone());
                        let t = self.now_s();
                        log(&self.diag.joined(t, slot, &name, "", false));
                        out.push(NetAction::LocalsChanged);
                    }
                    Err(reason) => {
                        let name = self
                            .locals
                            .iter()
                            .find(|l| l.seat == seat)
                            .map_or_else(|| format!("Player {}", seat + 1), |l| l.name.clone());
                        self.locals.retain(|l| l.seat != seat);
                        self.lobby
                            .say(game::netplay::lobby::local_refusal_text(&name, reason));
                    }
                },
                Notice::Lobby(bytes) => self.lobby.receive(&bytes),
                Notice::Message(bytes) => {
                    if let Some(text) = self.game_notice(&bytes) {
                        out.push(NetAction::ToLobby(text));
                    }
                }
                Notice::Desync { slot, tick } => {
                    let text = if self.is_host() {
                        format!(
                            "{} fell out of sync at tick {tick}; rejoining",
                            self.name_of(slot)
                        )
                    } else {
                        format!("Out of sync with the host at tick {tick}; rejoining")
                    };
                    self.banner = Some((text.clone(), Instant::now()));
                    out.push(NetAction::Line(text));
                }
                Notice::DesyncAgain { tick } => out.push(NetAction::ToLobby(format!(
                    "Out of sync with the host again at tick {tick}; you join the next round"
                ))),
                Notice::HostDiverged { tick, .. } => {
                    let line = if self.is_host() {
                        format!("Your game fell out of sync at tick {tick} and was corrected")
                    } else {
                        "The host's game was corrected".to_owned()
                    };
                    self.banner = Some((line.clone(), Instant::now()));
                    out.push(NetAction::Line(line));
                }
                Notice::RoundAbandoned { detail, .. } => {
                    if !detail.is_empty() {
                        println!("lan: round ended: {detail}");
                    }
                    let line = if self.is_host() {
                        "Your game could not be kept in sync; the round ends".to_owned()
                    } else {
                        "The host's game could not be kept in sync; the round ends".to_owned()
                    };
                    self.banner = Some((line.clone(), Instant::now()));
                    // Every peer stepped `EndRound`: the round's results,
                    // as when it is decided (the host's ready check).
                    out.push(NetAction::RoundOver(line));
                }
                Notice::SelfCheckFailed { tick, detail } => {
                    println!("lan: the self-check at tick {tick} gave no verdict: {detail}");
                }
                Notice::LeftRound { slot, why, groups } => {
                    if !self.is_host() {
                        continue;
                    }
                    let who = self.name_of(slot);
                    let line = match why {
                        LeftWhy::LoadFailed => {
                            self.link.host(HostCommand::Bench(slot));
                            format!("{who} could not build the round; they wait for the next")
                        }
                        LeftWhy::Desynced => {
                            let parted = if groups.is_empty() {
                                String::new()
                            } else {
                                format!(" ({})", groups.join(", "))
                            };
                            self.bench(
                                slot,
                                GameNotice::BackToLobby(format!(
                                    "Your game parted from the host's twice within 5 minutes{parted}"
                                )),
                            );
                            format!(
                                "{who} fell out of sync twice within 5 minutes{parted}; they wait in the lobby"
                            )
                        }
                    };
                    self.lobby.say(line.clone());
                    out.push(NetAction::Line(line));
                }
                Notice::Refused { slot, why } => out.push(NetAction::Line(format!(
                    "{}'s request was refused ({why:?})",
                    self.name_of(slot)
                ))),
                Notice::Chat { slot, text } => {
                    out.push(NetAction::Line(format!("{}: {text}", self.name_of(slot))))
                }
                Notice::Started { begin_in_s } => {
                    self.start = Some((Instant::now(), begin_in_s));
                    let t = self.now_s();
                    let names = self.names.clone();
                    let name_of = |s: u8| {
                        names
                            .get(&s)
                            .cloned()
                            .unwrap_or_else(|| format!("Player {}", u32::from(s) + 1))
                    };
                    if let Some(line) = self.diag.started(t, name_of) {
                        log(&line);
                    }
                }
            }
        }
        out
    }

    /// The host's round is due: at once, or once `--players` are here.
    pub fn host_due(&self) -> bool {
        self.is_host() && !self.started && 1 + self.peer.guests().len() >= self.args.players
    }

    /// The host starts its round: every guest loads it; returns the setup
    /// to build here.
    pub fn host_start(&mut self, setup: &RoundSetup) -> Result<RoundSetup> {
        self.started = true;
        self.start = None;
        let bytes = self.peer.host_load(&mut self.link, setup);
        let setup = RoundSetup::decode(&bytes)?;
        let local = self.peer.local_slot;
        let guests = setup.humans.iter().map(|h| h.slot).filter(|&s| s != local);
        let what = format!("{} {}", setup.map, setup.mode);
        let t = self.now_s();
        log(&self
            .diag
            .load_began(t, self.peer.round_id(), &what, false, guests));
        Ok(setup)
    }

    /// The pad this frame hands the session: neutral while paused (the sim
    /// keeps stepping), RESPAWN once after the menu's Respawn.
    pub fn frame_pad(&mut self, pad: PadState, paused: bool) -> PadState {
        let mut pad = if paused { PadState::default() } else { pad };
        if std::mem::take(&mut self.respawn) {
            pad.buttons |= core::sim::buttons::RESPAWN;
        }
        pad
    }

    /// The cheat rows the pause menu of the local player on `slot` shows
    /// (module rules): the host's first player gets the target row then
    /// every cheat for that target; anyone else their own slot's cheats
    /// (cheats are per slot in LAN), a guest's only those the host allows
    /// (issue #194: a further player's page is theirs, not the first
    /// player's).
    pub fn cheat_entries(
        &mut self,
        walk: &WalkSim,
        slot: u8,
    ) -> Vec<(&'static str, &'static str, bool)> {
        let all = core::sim::Cheats::default().entries();
        let bits_of = |slot: u8| cheat_bits(&walk.sim.cheats_for_slot(usize::from(slot)));
        let mut rows = Vec::new();
        let mut out = Vec::new();
        if self.is_host() && slot == self.peer.local_slot {
            let humans: Vec<u8> = walk.netplay.profiles.keys().copied().collect();
            if self.cheat_target != ALL_SLOTS && !humans.contains(&self.cheat_target) {
                self.cheat_target = ALL_SLOTS;
            }
            rows.push(CheatRow::Target);
            out.push((
                "lan_target",
                target_label(self.cheat_target, &self.name_of(self.cheat_target)),
                false,
            ));
            rows.push(CheatRow::Awards);
            out.push(("lan_awards", "Awards (everyone)", !walk.netplay.awards_off));
            let on = |i: usize| match self.cheat_target {
                ALL_SLOTS => !humans.is_empty() && humans.iter().all(|s| bits_of(*s) & 1 << i != 0),
                s => bits_of(s) & 1 << i != 0,
            };
            for (i, e) in all.iter().enumerate() {
                rows.push(CheatRow::Cheat(i as u8));
                out.push((e.0, e.1, on(i)));
            }
        } else {
            let mine = bits_of(slot);
            // The host machine sets any cheat; a guest asks within the policy.
            let policy = if self.is_host() {
                u32::MAX
            } else {
                walk.netplay.cheat_policy
            };
            for (i, e) in all.iter().enumerate() {
                // Allowed ones, and any still on (switching off is always allowed).
                if policy & 1 << i != 0 || mine & 1 << i != 0 {
                    rows.push(CheatRow::Cheat(i as u8));
                    out.push((e.0, e.1, mine & 1 << i != 0));
                }
            }
        }
        self.cheat_rows = rows;
        out
    }

    /// Switch cheat `id` as the local player on `opener_slot`: for the
    /// host's target when that is the host's first player, else for
    /// `opener_slot` itself.
    fn toggle_cheat(&mut self, walk: &WalkSim, id: u8, opener_slot: u8) {
        let bit = 1u32 << id;
        if self.is_host() {
            let slot = if opener_slot == self.peer.local_slot {
                self.cheat_target
            } else {
                opener_slot
            };
            let on = match slot {
                ALL_SLOTS => !walk
                    .netplay
                    .profiles
                    .keys()
                    .all(|s| cheat_bits(&walk.sim.cheats_for_slot(usize::from(*s))) & bit != 0),
                s => cheat_bits(&walk.sim.cheats_for_slot(usize::from(s))) & bit == 0,
            };
            self.peer
                .host_command(&mut self.link, &GameCommand::SetSlotCheat { slot, id, on });
        } else {
            let slot = opener_slot;
            let on = cheat_bits(&walk.sim.cheats_for_slot(usize::from(slot))) & bit == 0;
            self.peer
                .request(&mut self.link, &GameRequest::CheatToggle { slot, id, on });
        }
    }

    /// The host's Cheats page target, cycled: everyone, then each human.
    fn next_target(&mut self, walk: &WalkSim) {
        let humans: Vec<u8> = walk.netplay.profiles.keys().copied().collect();
        self.cheat_target = match self.cheat_target {
            ALL_SLOTS => humans.first().copied().unwrap_or(ALL_SLOTS),
            t => humans.iter().copied().find(|s| *s > t).unwrap_or(ALL_SLOTS),
        };
    }

    /// A pause-menu action in a LAN round (module rules). True when it was
    /// handled here; the single-player path runs otherwise. `opener_slot` is
    /// the slot of the local player the action acts as, and `profile` their
    /// own profile (`None`: a seat with no profile, nothing of theirs is
    /// saved): a further player's per-player row is theirs (issue #194 B20).
    #[allow(clippy::too_many_arguments)]
    pub fn pause_action(
        &mut self,
        walk: &WalkSim,
        a: ui::menu::MenuAction,
        opener_slot: u8,
        paused: &mut bool,
        menu: &mut game::pause::PauseMenu,
        mut profile: Option<&mut game::profile::Profile>,
        session: &mut ui::shell::SessionOptions,
    ) -> bool {
        use ui::menu::MenuAction;
        let host = self.is_host();
        let mut save = |edit: &dyn Fn(&mut game::profile::Profile)| {
            if let Some(profile) = profile.as_deref_mut() {
                edit(profile);
                if let Err(e) = profile.save() {
                    eprintln!("profile autosave failed: {e:#}");
                }
            }
        };
        match a {
            MenuAction::ToggleCheat(i) => match self.cheat_rows.get(i).copied() {
                Some(CheatRow::Target) => self.next_target(walk),
                Some(CheatRow::Awards) => {
                    let on = walk.netplay.awards_off;
                    self.lobby.awards = on;
                    self.peer
                        .host_command(&mut self.link, &GameCommand::SetAwardPolicy { on });
                }
                Some(CheatRow::Cheat(id)) => self.toggle_cheat(walk, id, opener_slot),
                None => {}
            },
            MenuAction::SetAiCap(c) => {
                if host {
                    let pct = c.clamp(10, ui::population::MAX_TEAM_PCT);
                    self.peer
                        .host_command(&mut self.link, &GameCommand::SetTeamSize { pct });
                    save(&|p| p.settings.team_size_pct = pct);
                    session.con_numbots = pct as i32;
                    session.num_bots = session.con_numbots;
                }
            }
            MenuAction::SetReinforcements(c) => {
                if host {
                    let pct = c.clamp(10, 500);
                    self.peer
                        .host_command(&mut self.link, &GameCommand::SetReinforcements { pct });
                    save(&|p| p.settings.reinforcement_pct = pct);
                    session.con_mult = pct as i32;
                }
            }
            MenuAction::SetCareerAwards(on) => {
                // Each player's own; the host's goes on its slot's tick.
                if host {
                    self.peer.host_command(
                        &mut self.link,
                        &GameCommand::SetCareerAwards {
                            slot: opener_slot,
                            on,
                        },
                    );
                }
                save(&|p| p.settings.career_awards = on);
            }
            // Sim inputs fixed by the round's setup: kept for the next one.
            MenuAction::SetAssist(v) => {
                save(&|p| {
                    p.settings.assist_intensity = game::profile::clamp_assist_intensity(v);
                });
            }
            MenuAction::SetPadLookSensitivity(v) => {
                save(&|p| p.settings.pad_look_sensitivity = game::profile::clamp_pad_look(v));
            }
            MenuAction::Respawn => {
                if *paused
                    && menu.confirm == Some(ui::menu::Popup::Respawn)
                    && walk.sim.outcome.is_none()
                {
                    self.respawn = walk.sim.unit(walk.player).is_some();
                    *paused = false;
                }
                menu.confirm = None;
                menu.cursor = 0;
            }
            // The class picker writes the sim: not in a LAN round.
            MenuAction::OpenClassPicker | MenuAction::SelectClass(_) => {}
            MenuAction::Restart | MenuAction::RequestRestart => {}
            _ => return false,
        }
        true
    }

    /// [`Self::pause_action`] as local player `opener` of this machine (issue #194 B20): a
    /// further player's per-player rows write their own seat's lent profile and their own slot,
    /// never the first player's. A further player's Respawn is left to the walk
    /// (`local_seats::lan_pads`): `false`.
    #[allow(clippy::too_many_arguments)]
    pub fn opener_pause_action(
        &mut self,
        walk: &WalkSim,
        a: ui::menu::MenuAction,
        opener: usize,
        paused: &mut bool,
        menu: &mut game::pause::PauseMenu,
        host: &mut game::profile::Profile,
        seat_profiles: &mut [Option<game::profile::Profile>; 4],
        seats: Option<&game::local_seats::Seats<gilrs::GamepadId>>,
        session: &mut ui::shell::SessionOptions,
    ) -> bool {
        if opener > 0 && a == ui::menu::MenuAction::Respawn {
            return false;
        }
        let slot = walk.local_slot_of(opener);
        let profile = super::menu_actions::opener_profile(host, seat_profiles, seats, opener);
        self.pause_action(walk, a, slot, paused, menu, profile, session)
    }

    /// A Morse word typed on the Cheats page of the local player on `local`
    /// (module rules): it changes that player's own slot (issue #194); the
    /// HUD line.
    pub fn morse_word(
        &mut self,
        word: &str,
        local: u8,
        walk: &mut WalkSim,
        cheats: &mut game::cheats::Session,
    ) -> String {
        let host = self.is_host();
        let mine = cheat_bits(&walk.sim.cheats_for_slot(usize::from(local)));
        let mut want = None;
        if let Some(id) = core::sim::Cheats::id_for_word(word) {
            if let Some(i) = cheat_index(id) {
                want = Some(mine ^ 1 << i);
            }
        } else if word == "cheat" {
            let mut c = walk.sim.cheats_for_slot(usize::from(local));
            c.toggle_five();
            want = Some(cheat_bits(&c));
        }
        if let Some(bits) = want {
            let changed = bits ^ mine;
            let policy = walk.netplay.cheat_policy;
            let mut refused = false;
            for id in 0..game::netplay::CHEAT_COUNT {
                if changed & 1 << id == 0 {
                    continue;
                }
                let on = bits & 1 << id != 0;
                if host {
                    self.peer.host_command(
                        &mut self.link,
                        &GameCommand::SetSlotCheat {
                            slot: local,
                            id,
                            on,
                        },
                    );
                } else if on && policy & 1 << id == 0 {
                    refused = true;
                } else {
                    self.peer.request(
                        &mut self.link,
                        &GameRequest::CheatToggle {
                            slot: local,
                            id,
                            on,
                        },
                    );
                }
            }
            return if refused {
                format!("cheat {word}: not allowed by the host")
            } else {
                format!(
                    "cheat {word}: sent to the {}",
                    if host { "battle" } else { "host" }
                )
            };
        }
        // Display and sound words never touch the sim; while they are
        // soft-locked (`game::cheats::WORDS_LOCKED`) they do nothing at all.
        cheats.apply_word(word, &mut walk.sim)
    }

    /// The meter's figures for this frame.
    pub fn update_meter(&mut self, walk: Option<&WalkSim>, report_ticks: u32) {
        let now = Instant::now();
        let p = &self.peer;
        let pending = p.pending_inputs().len() as u32;
        let ps = &self.view.predictor.stats;
        let mut m = NetMeter {
            host: p.is_host(),
            slot: p.local_slot,
            delay_ticks: pending,
            delay_ms: pending as f32 * 1000.0 / 30.0,
            dilation: p.pacer().dilation() as f32,
            buffered: p.queued() as u32,
            buffer_target: p.playback().target() as f32,
            buffer_level: p.playback().level() as f32,
            desyncs: p.stats.desyncs,
            predict_mode: ps.mode,
            predict_depth: ps.depth as u32,
            predict_ms: ps.cost_ms as f32,
            corrections: ps.corrections,
            tick: p.next_tick(),
            mode: format!("{:?}", p.mode()),
            ..NetMeter::default()
        };
        let reported =
            p.next_tick().saturating_sub(1) / game::netplay::HASH_EVERY * game::netplay::HASH_EVERY;
        if report_ticks > 0
            && p.stats.hash_reports > 0
            && self.last_hash.is_none_or(|(t, _)| t != reported)
        {
            self.last_hash = Some((reported, now));
        }
        if let Some((t, at)) = self.last_hash {
            m.hash_tick = Some(t);
            m.hash_age_s = at.elapsed().as_secs_f32();
        }
        let (bytes_in, bytes_out) = match &self.link {
            NetLink::Host(s) => {
                let st = s.stats();
                m.queue_depth = st.local_depth;
                m.starved = st.local_starved;
                m.slack_ms = st.local_slack_us.map(|v| v as f32 / 1e3);
                m.peers = st
                    .peers
                    .iter()
                    .map(|g| MeterPeer {
                        slot: g.slot,
                        name: g.name.clone(),
                        ping_ms: g.rtt_ms as f32,
                        depth: g.queue_depth,
                        starved: g.starved,
                        trouble: g.trouble,
                    })
                    .collect();
                st.peers.iter().fold((0, 0), |(i, o), g| {
                    (i + g.link.bytes_recv, o + g.link.bytes_sent)
                })
            }
            NetLink::Client(s) => {
                let st = s.stats();
                m.ping_ms = st.rtt_ms as f32;
                m.ping_var_ms = st.rttvar_ms as f32;
                m.queue_depth = st.queue_depth;
                m.starved = st.starved;
                m.slack_ms = st.slack_us.map(|v| v as f32 / 1e3);
                m.jitter_ticks = st.jitter_ticks as f32;
                let sent = st.link.packets_sent.max(1);
                m.loss_pct = st.link.packets_lost as f32 * 100.0 / sent as f32;
                m.resends = st.link.resends;
                (st.link.bytes_recv, st.link.bytes_sent)
            }
        };
        let secs = self.rate.0.elapsed().as_secs_f32();
        if secs >= 1.0 {
            self.rates = (
                bytes_in.saturating_sub(self.rate.1) as f32 / secs,
                bytes_out.saturating_sub(self.rate.2) as f32 / secs,
            );
            self.rate = (now, bytes_in, bytes_out);
        }
        (m.bytes_in_s, m.bytes_out_s) = self.rates;
        if let Some(w) = walk {
            m.tick = w.sim.tick as u32;
        }
        self.meter = m;
    }

    /// Catching up with a running round: the hook's sounds and effects
    /// are skipped for the replayed ticks.
    pub fn catching_up(&self) -> bool {
        self.peer.mode() == Mode::CatchingUp
    }

    /// The centred notice still showing.
    pub fn banner_text(&self) -> Option<&str> {
        if let Some((t, _)) = &self.ended {
            return Some(t);
        }
        self.banner
            .as_ref()
            .filter(|(_, at)| at.elapsed().as_secs_f32() < BANNER_SECS)
            .map(|(t, _)| t.as_str())
    }

    /// The session ended and its banner has shown long enough.
    pub fn ended_done(&self) -> bool {
        self.ended
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed().as_secs_f32() >= ENDED_SECS)
    }
}

/// The host's Cheats target row label (leaked once per distinct label: a
/// handful per session).
fn target_label(slot: u8, name: &str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static LABELS: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let text = if slot == ALL_SLOTS {
        "Cheats for: everyone".to_owned()
    } else if slot == 0 {
        "Cheats for: you (host)".to_owned()
    } else {
        format!("Cheats for: {name} (slot {slot})")
    };
    let mut map = LABELS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.entry(text.clone())
        .or_insert_with(|| Box::leak(text.into_boxed_str()))
}
