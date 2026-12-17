//! App-side LAN session hooks, net meter/banner drawing, and waiting screen redraw.

use super::{App, NetAction, Screen};
use anyhow::Result;
use game::netplay::{LeftWhy, NetMeter, RoundSetup};
use std::time::Instant;

/// Draws the net meter panel (top right, under the FPS counter's corner);
/// `quality`: automatic quality's note (LAN §8b.2), its last line.
pub fn draw_meter(ctx: &ui::egui::Context, m: &NetMeter, quality: Option<&str>) {
    use ui::egui::{Align2, Area, Color32, Frame, Id, Label, Margin, TextWrapMode};
    Area::new(Id::new("net_meter"))
        .interactable(false)
        .anchor(Align2::RIGHT_TOP, ui::egui::vec2(-8.0, 8.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(Color32::from_black_alpha(180))
                .inner_margin(Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    let quality = quality.map(|q| format!("quality: {q}"));
                    for line in m.lines().into_iter().chain(quality) {
                        ui.add(
                            Label::new(ui::typography::egui_text(
                                ctx,
                                &ui::typography::READOUT,
                                ui::typography::tint::HELP,
                                &line,
                            ))
                            .wrap_mode(TextWrapMode::Extend),
                        );
                    }
                });
        });
}

/// Draws a centred banner (a desync, the session's end).
pub fn draw_banner(ctx: &ui::egui::Context, text: &str) {
    use ui::egui::{Align2, Area, Color32, Frame, Id, Margin};
    Area::new(Id::new("net_banner"))
        .interactable(false)
        .anchor(Align2::CENTER_CENTER, ui::egui::vec2(0.0, -80.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(Color32::from_black_alpha(200))
                .inner_margin(Margin::symmetric(18, 10))
                .show(ui, |ui| {
                    ui.label(ui::typography::egui_text(
                        ctx,
                        &ui::typography::ITEM,
                        ui::typography::tint::TITLE,
                        text,
                    ));
                });
        });
}

impl App {
    /// The session's events outside a battle frame (the waiting and
    /// loading screens) and in one: builds, lines, the end.
    pub fn net_idle(&mut self) {
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        let actions = n.poll();
        for a in actions {
            match a {
                NetAction::Load { setup, rejoin } => {
                    if rejoin {
                        // The same round goes on from its log: the copy
                        // torn down is not a round of the career.
                        self.round_recorded = true;
                    }
                    self.net_load(*setup);
                }
                NetAction::Line(text) => {
                    println!("lan: {text}");
                    let tick = self.walk.as_ref().map_or(0, |w| w.0.sim.tick);
                    self.feed.say(text, ui::hud::message_color::YELLOW, tick);
                }
                NetAction::ToLobby(text) => {
                    println!("lan: {text}");
                    self.net_to_lobby(Some(text));
                }
                NetAction::RoundOver(text) => {
                    println!("lan: {text}");
                    self.net_round_finished();
                    if let Some(n) = self.netplay.as_mut() {
                        n.lobby.say(text);
                    }
                }
                NetAction::Welcomed => self.note_recent_game(true),
                NetAction::LocalsChanged => {
                    if let (Some(n), Some((walk, _))) = (self.netplay.as_ref(), self.walk.as_mut())
                    {
                        if walk.local_slot_of(0) == n.peer.local_slot {
                            n.peer.sync_walk_locals(walk);
                        }
                    }
                    self.relay_lan_split();
                }
                NetAction::Ended(text) => {
                    println!("lan: session ended: {text}");
                    if let Some(n) = self.netplay.as_mut() {
                        if n.ended.is_none() {
                            n.ended = Some((text, Instant::now()));
                        }
                    }
                }
                NetAction::GcRequest { machine, req } => self.gc_lan_request(machine, req),
                NetAction::GcJoined { slot } => self.gc_lan_joined(slot),
                NetAction::GcLeft { slot } => self.gc_lan_left(slot),
            }
        }
        self.note_recent_game(false);
        self.gc_lan_step();
        self.save_gc_peer_fork_if_dirty();
        // The guests' lobby follows the host in a battle too (its roster,
        // the decided round's ready check).
        self.host_publish();
        self.net_names_to_feed();
    }

    /// A running LAN round's local line-up changed (issue #194 B20): the split views are laid
    /// out again for the walk's locals, each player who stays keeping their seat, pad, input
    /// and feed; a player who left takes nobody else's cell. With no split left for several
    /// locals (no Players-screen party), the further ones are marked away so bots hold their
    /// slots rather than leaving soldiers standing on neutral pads.
    pub fn relay_lan_split(&mut self) {
        let Some((walk, _)) = self.walk.as_mut() else {
            return;
        };
        let Some(n) = self.netplay.as_mut() else {
            return;
        };
        let lan_seats = super::split::lan_seats_of(&n.locals, self.split_party.as_ref(), walk);
        let same = self.split.as_ref().is_some_and(|s| {
            s.inputs.len() == lan_seats.len()
                && (0..lan_seats.len()).all(|k| s.seats.seat_number(k) == lan_seats[k])
        });
        if same {
            return;
        }
        let old = self.split.take();
        let party = match (old.as_ref(), self.split_party.as_ref()) {
            (Some(o), Some(p)) => Some(o.party_back(p)),
            (None, Some(p)) => Some(p.clone()),
            (Some(o), None) => Some(o.seats.party_owners()),
            (None, None) => None,
        };
        let viewpoint = self.profile.settings.viewpoint;
        let fresh = party
            .as_ref()
            .and_then(|p| super::split::seat_lan(walk, &lan_seats, viewpoint, p));
        // Each further player's feed by seat: the ones who stay keep theirs.
        let old_seats: Vec<usize> = old.as_ref().map_or_else(Vec::new, |o| {
            (0..o.inputs.len())
                .map(|k| o.seats.seat_number(k))
                .collect()
        });
        let mut feeds: Vec<Option<game::event_feed::EventFeed>> =
            std::mem::take(&mut self.split_feeds)
                .into_iter()
                .map(Some)
                .collect();
        self.split_feeds = (1..walk.local_count())
            .map(|k| {
                let seat = lan_seats.get(k).copied();
                old_seats
                    .iter()
                    .position(|s| Some(*s) == seat)
                    .filter(|&j| j > 0)
                    .and_then(|j| feeds.get_mut(j - 1).and_then(Option::take))
                    .unwrap_or_else(|| {
                        let mut f = game::event_feed::EventFeed::for_walk(
                            &self.assets_dir,
                            &self.split_source_game,
                            walk,
                        );
                        walk.with_local(k, |w| f.set_opening_medals(w));
                        f
                    })
            })
            .collect();
        match fresh {
            Some(mut f) => {
                // A newcomer's own view and FOV, as `install_seat_profiles` gives them at the
                // round's start (the ones who stay keep theirs below).
                for k in 1..f.inputs.len() {
                    let seat = f.seats.seat_number(k);
                    if let Some(p) = self.split_profiles.get(seat).and_then(Option::as_ref) {
                        f.inputs[k].set_viewpoint(p.settings.viewpoint);
                        let fov = p.settings.fov_scales();
                        walk.with_local(k, |w| w.fov = fov);
                    }
                }
                if let Some(o) = old {
                    f.carry_from(o);
                }
                println!("split: this machine's LAN players changed; views laid out again");
                self.split = Some(f);
            }
            None => {
                if walk.local_count() > 1 {
                    eprintln!(
                        "split: this machine's LAN players changed with no split; \
                         the further players are away"
                    );
                    for k in 1..walk.local_count() {
                        n.peer.set_local_away(&mut n.link, k, true);
                    }
                }
            }
        }
        self.name_tags
            .resize_with(walk.local_count().max(1), Default::default);
        self.feed_names();
    }

    /// The kill feed and the stats pages name every human by his session
    /// name, on every peer (issue #168). Presentation only: the sim never
    /// sees a name.
    pub fn net_names_to_feed(&mut self) {
        if let Some(n) = self.netplay.as_ref() {
            let names = n.names().iter().map(|(slot, name)| (*slot, name.as_str()));
            self.names.set(names);
        }
        self.feed_names();
    }

    /// A round to build: the battle in play (if any) goes, the loading
    /// screen builds the new one.
    pub fn net_load(&mut self, setup: RoundSetup) {
        if self.walk.is_some() {
            // Keep the session through the battle's teardown.
            let n = self.netplay.take();
            self.leave_battle();
            self.netplay = n;
        }
        if self.loading.is_some() {
            self.finish_loading();
        }
        let key = setup.map.clone();
        let mode = setup.mode.clone();
        if let Some(n) = self.netplay.as_mut() {
            n.loading = Some(setup);
            n.lobby.roster_nav.release();
        }
        if !self.begin_loading_key(&key, mode, None) {
            // The lobby waits for the next round (the host benches a joiner
            // without the map); the command line's session ends.
            let in_lobby = self.netplay.as_ref().is_some_and(|n| n.lobby.ia.is_some());
            if in_lobby {
                self.net_round_failed(format!("The host's map {key} is not installed here"));
                return;
            }
            if let Some(n) = self.netplay.as_mut() {
                n.loading = None;
                n.ended = Some((
                    format!("The host's map {key} is not installed here"),
                    Instant::now(),
                ));
            }
            self.screen = Screen::NetWait;
            return;
        }
        // Issue #194 B20: the further players play the round on their seats' profiles (their
        // view, pads and the round's record), as an offline split round lends them.
        self.lend_split_profiles();
    }

    /// The round this guest was given cannot be built here: the host is
    /// told (it benches this slot at once instead of holding its load
    /// barrier for it) and the lobby waits for the next round.
    pub fn net_round_failed(&mut self, line: String) {
        if let Some(n) = self.netplay.as_mut() {
            n.peer
                .leave_round_for_lobby(&mut n.link, LeftWhy::LoadFailed);
        }
        self.net_to_lobby(Some(line));
    }

    /// The host's round is due: build its setup and load it.
    fn net_host_start(&mut self) -> Result<()> {
        let Some(n) = self.netplay.as_ref() else {
            return Ok(());
        };
        let source_game = game::assets::discover_maps(&self.assets_dir)
            .into_iter()
            .find(|(k, ..)| *k == n.args.map)
            .map_or_else(|| "bf2".to_owned(), |(_, g, _)| g);
        let setup = n.host_setup(&source_game, &self.session, &self.profile);
        let n = self.netplay.as_mut().expect("session");
        let setup = n.host_start(&setup)?;
        self.net_load(setup);
        Ok(())
    }

    /// The waiting screen (connecting, or the host waiting for players).
    pub fn redraw_net_wait(&mut self) -> Result<()> {
        self.net_idle();
        if let Some(n) = self.netplay.as_ref() {
            if n.host_due() && n.ended.is_none() {
                if let Err(e) = self.net_host_start() {
                    eprintln!("lan: cannot start the round: {e:#}");
                    if let Some(n) = self.netplay.as_mut() {
                        n.ended = Some((format!("Cannot start the round: {e:#}"), Instant::now()));
                    }
                }
            }
        }
        if !matches!(self.screen, Screen::NetWait) {
            return Ok(());
        }
        let back = self.menu_edges() & 32 != 0;
        let (status, ended, done) = match self.netplay.as_ref() {
            Some(n) => (
                n.status.clone(),
                n.banner_text().map(str::to_owned),
                n.ended_done(),
            ),
            None => (String::new(), None, true),
        };
        if done || back {
            if let Some(n) = self.netplay.take() {
                n.shutdown();
            }
            self.init_shell();
            return Ok(());
        }
        if let (Some(r), Some(overlay), Some(window)) =
            (&mut self.renderer, &mut self.overlay, &self.window)
        {
            let guests = self
                .netplay
                .as_ref()
                .map(|n| {
                    n.peer
                        .guests()
                        .values()
                        .map(|g| g.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let paint = overlay.begin(window, |ctx| {
                ui::egui::CentralPanel::default().show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(120.0);
                        use ui::typography::{egui_text, tint, BODY, HELP, TITLE};
                        ui.label(egui_text(ctx, &TITLE, tint::TITLE, &status));
                        if !guests.is_empty() {
                            let line = format!("Players here: {}", guests.join(", "));
                            ui.label(egui_text(ctx, &BODY, tint::UNSELECTED, &line));
                        }
                        ui.add_space(12.0);
                        ui.label(egui_text(ctx, &HELP, tint::HELP, "Back leaves."));
                    });
                });
                if let Some(t) = &ended {
                    draw_banner(ctx, t);
                }
            });
            r.render_with_overlay(
                &render::Camera::default(),
                &[],
                [0.0, 0.0, 0.0, 1.0],
                Some(&mut |dev, q, enc, view, size| overlay.paint(&paint, dev, q, enc, view, size)),
            )?;
        }
        Ok(())
    }
}
