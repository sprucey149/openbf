//! LAN Galactic Conquest on the windowed game (issue #168,
//! `analysis/plan/GALACTIC_CONQUEST.md` §4.9):
//!
//! - **The screens are single player's.** The host picks Galactic Conquest
//!   in the lobby (its button, or Select / Tab) and goes through the same
//!   galaxy pages as single player: scenario or custom setup, then the sides
//!   screen where every seat (each guest's further players too) picks a side.
//!   Guests join the galaxy pages once the sides screen opens. Pad, keyboard
//!   and mouse drive them as in single player.
//! - **The seam is the session's driver** (`front::galactic::GcDriver`):
//!   the screens issue the same `GcAction`s; on the host they are applied at
//!   once, on a guest they go to the host as requests
//!   (`netplay::gc::GcRequest`), and the host's states come back on the
//!   lobby channel (`netplay::gc::GcEnvelope`).
//! - **Turns**: the lowest-numbered human on the acting side commands it.
//!   Everyone else watches ("Waiting for <name>"), with action inputs
//!   disabled. Sides with no human are played by the AI on the host.
//! - **Battles**: both sides pick their cards, then the battle is an ordinary
//!   LAN round with the battle attached. Its stats pages and the lobby's
//!   ready check come first, then the result screen on every machine. The
//!   host applies the outcome.
//! - **Leaving**: a guest's seats leave the campaign and command passes on
//!   (or to the AI). The host leaving Galactic Conquest takes everyone back to
//!   the lobby; a host that ends the session ends it for everyone. Each guest
//!   keeps a fork copy it can continue alone.

use super::front::galactic::{self, GcCommandResult, GcSession};
use super::front::FrontShell;
use super::{App, Screen};
use game::netplay::gc::{self as gc_lan, GcLanPhase, GcLanSeat, GcRequest};
use game::netplay::lobby::LobbyPhase;
use game::netplay::Link;

/// Whether this host can offer Galactic Conquest: the opt-in, and a baked galaxy.
pub(super) fn host_gc_offered(assets_dir: &std::path::Path) -> bool {
    gc_lan::lan_gc_enabled() && pak::is_file(assets_dir.join("galactic/galaxy.ron"))
}

/// The pads' owners and each local seat's screens' seat id ([`App::gc_local_seats`]).
pub(super) type GcLocalSeats = (input::owners::PadOwners<gilrs::GamepadId>, Vec<(u8, u8)>);

impl App {
    /// The host's every seated human now: itself, its further players, each
    /// guest (side 0 until the sides screen).
    fn host_gc_seats(&self) -> Vec<GcLanSeat> {
        let Some(n) = self.netplay.as_ref().filter(|n| n.is_host()) else {
            return Vec::new();
        };
        let mut seats = vec![GcLanSeat {
            slot: 0,
            machine: 0,
            name: n.name_of(0),
            side: 0,
            ready: false,
        }];
        for l in &n.locals {
            if let Some(slot) = l.slot.filter(|s| n.peer.host_local(*s) && *s != 0) {
                seats.push(GcLanSeat {
                    slot,
                    machine: 0,
                    name: l.name.clone(),
                    side: 0,
                    ready: false,
                });
            }
        }
        for (&slot, g) in n.peer.guests() {
            seats.push(GcLanSeat {
                slot,
                machine: g.machine,
                name: g.name.clone(),
                side: 0,
                ready: false,
            });
        }
        seats
    }

    /// The local seats at this machine's Galactic Conquest screens when they
    /// are more than one, each with the screens' seat id (local seat, id):
    /// splitscreen's seats are themselves, a LAN machine's are their lobby
    /// slots (its first player is its own slot, each further player its
    /// local's). `None`: one player here (single player, a one-player LAN
    /// machine), whose merged menu presses drive the screens.
    pub(super) fn gc_local_seats(
        &self,
        front: &FrontShell,
    ) -> Option<GcLocalSeats> {
        if front.menus.page != ui::shell_ps2::Page::GalacticConquest {
            return None;
        }
        if front.menus.galactic.from_split {
            let owners = front.party.owners();
            let ids = (0..input::owners::MAX_LOCAL_PLAYERS)
                .filter(|s| owners.is_seated(*s))
                .map(|s| (s as u8, s as u8))
                .collect();
            return Some((owners.clone(), ids));
        }
        let n = self.netplay.as_ref()?;
        let party = self.split_party.as_ref()?;
        if n.locals.is_empty() || !self.active_gc.as_ref().is_some_and(GcSession::is_lan) {
            return None;
        }
        let theirs: Vec<usize> = n.locals.iter().map(|l| usize::from(l.seat)).collect();
        let mut ids: Vec<(u8, u8)> = (0..input::owners::MAX_LOCAL_PLAYERS)
            .find(|s| party.is_seated(*s) && !theirs.contains(s))
            .map(|s| (s as u8, n.peer.local_slot))
            .into_iter()
            .collect();
        ids.extend(
            n.locals
                .iter()
                .filter_map(|l| Some((l.seat, l.slot?))),
        );
        Some((party.clone(), ids))
    }

    /// The host chose Galactic Conquest: its setup screens open on the
    /// galaxy every machine can play (the intersection of their content).
    pub(super) fn host_open_gc(&mut self) {
        if !self.netplay.as_ref().is_some_and(|n| n.is_host()) {
            return;
        }
        let common = self
            .netplay
            .as_ref()
            .map(super::lobby::common_content)
            .unwrap_or_default();
        let seats = self.host_gc_seats();
        let save_dir = galactic::saves_dir(&game::profile::data_dir(), &self.profile.name);
        match GcSession::load_from_assets(&self.assets_dir, false) {
            Ok(mut session) => {
                let shared = gc_lan::installed_maps_from_content(&common);
                session.installed_maps.retain(|m| shared.contains(m));
                session.make_lan_host(seats);
                session.refresh_saves(&save_dir);
                let front = self
                    .front
                    .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
                front.menus.galactic.from_split = false;
                // Scenario Select has no difficulty row: the host's profile
                // difficulty sets the campaign's, as in single player.
                front.menus.galactic.scenario_difficulty =
                    galactic::gc_tier_from_profile(self.profile.settings.difficulty);
                front
                    .menus
                    .galactic
                    .set_screen(ui::shell_ps2::galactic::GcScreen::ScenarioSelect);
                front.menus.galactic.status_message = None;
                session.sync_ui(&mut front.menus.galactic);
                self.active_gc = Some(session);
                self.gc_lan_show();
            }
            Err(e) => {
                if let Some(n) = self.netplay.as_mut() {
                    n.lobby
                        .say(format!("Galactic Conquest is unavailable: {e:#}"));
                }
            }
        }
    }

    /// Everyone's galaxy pages (from the lobby, or after a battle's ready check).
    pub(super) fn gc_lan_show(&mut self) {
        let Some(gc) = self.active_gc.as_mut() else {
            return;
        };
        let front = self
            .front
            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
        front.mp = None;
        front.text_focus = false;
        // Options left open over the galaxy when a battle launched under them
        // closes: the galaxy comes back on its own pages.
        front.settings = None;
        if front.menus.page != ui::shell_ps2::Page::GalacticConquest {
            front.menus.open_page(ui::shell_ps2::Page::GalacticConquest);
        }
        let prev = front.menus.galactic.screen;
        gc.lan_follow(&mut front.menus.galactic, prev);
        if let Some(n) = self.netplay.as_mut() {
            n.lobby.roster_nav.release();
        }
        self.screen = Screen::Shell;
        self.sync_grab();
    }

    /// The host ends Galactic Conquest: everyone back to the lobby (the
    /// campaign's LAN save stays in the host's list).
    pub(super) fn gc_lan_end(&mut self) {
        self.active_gc = None;
        if let Some(n) = self.netplay.as_mut() {
            n.lobby.gc_active_battle = None;
            n.lobby.say("The host left Galactic Conquest".into());
        }
        if matches!(self.screen, Screen::Shell) {
            self.enter_lobby();
        }
    }

    /// A LAN session on the shell must be on the galaxy pages: having left
    /// them (Back, Quit), the host ends Galactic Conquest and a guest leaves
    /// the game.
    pub(super) fn gc_lan_after_shell(&mut self) {
        if self.netplay.is_none() || !matches!(self.screen, Screen::Shell) {
            return;
        }
        let on_page = self
            .front
            .as_ref()
            .is_some_and(|f| f.menus.page == ui::shell_ps2::Page::GalacticConquest);
        if on_page && self.active_gc.as_ref().is_some_and(GcSession::is_lan) {
            return;
        }
        if self.netplay.as_ref().is_some_and(|n| n.is_host()) {
            self.gc_lan_end();
        } else {
            self.active_gc = None;
            self.leave_lobby(None);
        }
    }

    /// A Galactic Conquest request from guest machine `machine` (host).
    pub(super) fn gc_lan_request(&mut self, machine: u8, req: GcRequest) {
        let save_dir = galactic::saves_dir(&game::profile::data_dir(), &self.profile.name);
        let Some(gc) = self.active_gc.as_mut().filter(|g| g.is_lan_host()) else {
            return;
        };
        let front = self
            .front
            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
        let ui = &mut front.menus.galactic;
        match req {
            GcRequest::GcAction(action) => {
                match gc.lan_apply_remote(machine, action, ui, &save_dir) {
                    Ok(GcCommandResult::LaunchBattle) => self.gc_lan_launch_if_free(),
                    Ok(_) => {}
                    Err(e) => println!("lan gc: refused machine {machine}'s action: {e}"),
                }
            }
            GcRequest::GcGalaxy { digest, missing } => {
                gc.lan_galaxy_report(machine, &digest, &missing);
            }
            GcRequest::GcSide { slot, side, ready } => {
                gc.lan_remote_pick(machine, slot, side, ready, ui)
            }
        }
    }

    /// A guest's player joined while the host runs Galactic Conquest: it is seated.
    pub(super) fn gc_lan_joined(&mut self, slot: u8) {
        let Some(n) = self.netplay.as_ref() else {
            return;
        };
        let seat = GcLanSeat {
            slot,
            machine: n.peer.machine_of(slot),
            name: n.name_of(slot),
            side: 0,
            ready: false,
        };
        let Some(gc) = self.active_gc.as_mut().filter(|g| g.is_lan_host()) else {
            return;
        };
        let front = self
            .front
            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
        gc.lan_seat_machine(vec![seat], &mut front.menus.galactic);
    }

    /// A guest's player left: its seat goes, command passes on.
    pub(super) fn gc_lan_left(&mut self, slot: u8) {
        let save_dir = galactic::saves_dir(&game::profile::data_dir(), &self.profile.name);
        let Some(gc) = self.active_gc.as_mut().filter(|g| g.is_lan_host()) else {
            return;
        };
        let front = self
            .front
            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
        gc.lan_remove_slot(slot, &mut front.menus.galactic, &save_dir);
    }

    /// The host launches its queued battle when no round is in play.
    fn gc_lan_launch_if_free(&mut self) {
        let free = self.walk.is_none()
            && self.loading.is_none()
            && self
                .netplay
                .as_ref()
                .is_some_and(|n| n.is_host() && n.lobby.phase == LobbyPhase::Choosing);
        if free {
            self.host_launch_gc_battle();
        }
    }

    /// Each frame of a LAN session (`net_idle`, before the host's lobby
    /// state goes out): the host's AI turns and launches; a guest's campaign
    /// copy, its requests, and the move between the lobby and the galaxy.
    pub(super) fn gc_lan_step(&mut self) {
        let Some(host) = self.netplay.as_ref().map(|n| n.is_host()) else {
            return;
        };
        if host {
            self.gc_lan_host_step();
        } else {
            self.gc_lan_peer_step();
        }
        // Between rounds, the lobby hands over to the galaxy pages.
        let choosing = self.netplay.as_ref().is_some_and(|n| {
            let phase = if n.is_host() {
                Some(&n.lobby.phase)
            } else {
                n.lobby.state.as_ref().map(|s| &s.phase)
            };
            phase == Some(&LobbyPhase::Choosing)
        });
        let ready = self
            .active_gc
            .as_ref()
            .is_some_and(|g| match g.lan_phase() {
                None => false,
                Some(_) if g.is_lan_host() => true,
                Some(p) => p != GcLanPhase::Setup && g.state.is_some(),
            });
        if matches!(self.screen, Screen::Lobby) && choosing && ready {
            self.gc_lan_show();
        }
    }

    fn gc_lan_host_step(&mut self) {
        let in_round = self.walk.is_some()
            || self.loading.is_some()
            || !self
                .netplay
                .as_ref()
                .is_some_and(|n| n.lobby.phase == LobbyPhase::Choosing);
        if in_round || !matches!(self.screen, Screen::Shell) {
            return;
        }
        let save_dir = galactic::saves_dir(&game::profile::data_dir(), &self.profile.name);
        let Some(gc) = self.active_gc.as_mut().filter(|g| g.is_lan_host()) else {
            return;
        };
        let front = self
            .front
            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
        if gc.lan_host_tick(&mut front.menus.galactic, &save_dir) == GcCommandResult::LaunchBattle {
            self.gc_lan_launch_if_free();
        }
    }

    fn gc_lan_peer_step(&mut self) {
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        let now_s = n.lobby.gc_clock.elapsed().as_secs_f64();
        let mut failed = None;
        if std::mem::take(&mut n.lobby.gc_new) {
            match n.lobby.gc_peer.as_ref() {
                Some(peer) => {
                    if !self.active_gc.as_ref().is_some_and(GcSession::is_lan_peer) {
                        match GcSession::load_from_assets(&self.assets_dir, false) {
                            Ok(mut s) => {
                                let host_name =
                                    n.names().get(&0).cloned().unwrap_or_else(|| "host".into());
                                s.make_lan_peer(n.peer.local_slots(), host_name);
                                self.active_gc = Some(s);
                            }
                            Err(e) => {
                                failed = Some(format!("Galactic Conquest is unavailable: {e:#}"));
                            }
                        }
                    }
                    if let Some(gc) = self.active_gc.as_mut() {
                        let front = self
                            .front
                            .get_or_insert_with(|| FrontShell::new(&self.assets_dir));
                        gc.lan_receive(peer, &mut front.menus.galactic);
                    }
                }
                None => {
                    // The host left Galactic Conquest: back to its lobby.
                    if self.active_gc.as_ref().is_some_and(GcSession::is_lan_peer) {
                        self.active_gc = None;
                        n.lobby.say("The host left Galactic Conquest".into());
                        if matches!(self.screen, Screen::Shell) {
                            self.enter_lobby();
                        }
                    }
                }
            }
        }
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        if let Some(line) = failed {
            n.lobby.say(line);
        }
        let mut out = self
            .active_gc
            .as_mut()
            .map(GcSession::take_lan_requests)
            .unwrap_or_default();
        if let Some(report) = n.lobby.gc_peer.as_mut().and_then(|p| p.due_report(now_s)) {
            out.push(report);
        }
        for req in out {
            match req.encode() {
                Ok(bytes) => n.link.request(bytes),
                Err(e) => println!("lan gc: request not sent: {e:#}"),
            }
        }
    }
}
