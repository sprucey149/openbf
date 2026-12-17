//! App methods for splitscreen setup, per-frame input, menu ownership and pause routing.

use super::{
    apply_presence, battle_names, free_keyboard_opener, keep_viewpoint, keyboard_settings_of,
    lan_free_keyboard_opens, lan_menu_closes, lan_seats_of, local_name, menu_driver, pad_menu_bits,
    pad_wants_in, pick_bits, profile_seat, seat_icon_set, seat_name, seat_settings,
    split_cells_for, stick_full, wanted_players, App, PadPick, SEAT_FAILED,
};
use core::sim::PadState;
use game::split_layout::Cell;

impl App {
    /// After [`seat`]: split was asked for (the Players screen's seats or the developer flag)
    /// but no second player could be seated, so the battle plays one view. Say so in the feed,
    /// not only on stderr.
    pub(in crate::windowed) fn say_split_seat_failed(&mut self, walk: &game::walk::WalkSim) {
        // A LAN round (issue #194 B20): a Players-screen seat the session left out (the host
        // refused it, or it has no profile) has no cell; the battle says so, not only the lobby.
        if let (Some(party), Some(lan)) = (self.split_party.as_ref(), self.lan_split_seats(walk)) {
            let out: Vec<String> = (0..input::owners::MAX_LOCAL_PLAYERS)
                .filter(|s| party.is_seated(*s) && !lan.contains(s))
                .map(|s| {
                    let name = seat_name(s, &self.profile.name, &self.split_profiles);
                    format!("{name} could not join this game")
                })
                .collect();
            for line in out {
                self.feed
                    .say(line, ui::hud::message_color::YELLOW, walk.sim.tick);
            }
        }
        if self.split.is_none()
            && self.netplay.is_none()
            && wanted_players(self.split_party.as_ref()) >= 2
        {
            self.feed.say(
                SEAT_FAILED.to_owned(),
                ui::hud::message_color::YELLOW,
                walk.sim.tick,
            );
        }
    }

    /// Name a freshly seated split battle's local players in `App.names` by their seats'
    /// profiles, keyed by each one's sim slot ([`battle_names`]); replaces the single player's
    /// slot-0 profile name, which belongs to seat P1 only. Every feed follows
    /// ([`App::feed_names`]).
    pub(in crate::windowed) fn name_split_players(&mut self, walk: &game::walk::WalkSim) {
        // A LAN round names every human from the session (`lan::net_names_to_feed`), this
        // machine's players included (issue #194 B20).
        if let Some(s) = self.split.as_ref().filter(|_| self.netplay.is_none()) {
            let slots: Vec<u8> = (0..s.inputs.len().min(walk.local_count()))
                .map(|k| walk.local_slot_of(k))
                .collect();
            let names = battle_names(&s.seats, &slots, &self.profile.name, &self.split_profiles);
            self.names
                .set(names.iter().map(|(slot, n)| (*slot, n.as_str())));
        }
        self.feed_names();
    }

    /// Copy `App.names` into the round's feed and every split feed when its generation moved
    /// since the last copy (or the feeds are new). Each feed's own name map is its cache.
    pub(in crate::windowed) fn feed_names(&mut self) {
        let generation = self.names.generation();
        if self.names_fed == Some(generation) {
            return;
        }
        self.feed.set_player_names(self.names.iter());
        for feed in &mut self.split_feeds {
            feed.set_player_names(self.names.iter());
        }
        self.names_fed = Some(generation);
    }

    /// Issue #194 (`SPLITSCREEN.md` 18.2 B3): give a freshly seated split battle's further players
    /// their own seat profiles (`App.split_profiles`, lent by the Players screen): each slot's aim
    /// assist, medal career, award bonuses and class costs
    /// (`game::netplay::install_local_profile`), at this first seating only; each extra feed's
    /// opening medals read again under that player (`EventFeed::set_opening_medals`); each
    /// player's viewpoint, and the keyboard player's mouse and keys, from their own profile. A
    /// seat with no profile (the developer flag) keeps the host's settings and no career.
    pub(in crate::windowed) fn install_seat_profiles(&mut self, walk: &mut game::walk::WalkSim) {
        let lan = self.netplay.is_some();
        let Some(split) = self.split.as_mut() else {
            return;
        };
        for k in 1..walk.local_count() {
            let seat = split.seats.seat_number(k);
            if let Some(p) = self
                .split_profiles
                .get(seat)
                .and_then(Option::as_ref)
                .filter(|_| seat != 0)
            {
                // A LAN round's slots got their profiles from the session, on every machine
                // alike (`netplay::install_humans`, `AddHuman`): only what is this machine's
                // own (the view, the FOV, the pad) comes from the seat here (issue #194 B20).
                if !lan {
                    let slot = walk.local_slot_of(k);
                    game::netplay::install_local_profile(
                        walk,
                        slot,
                        &game::netplay::PlayerProfile::from_profile(p),
                    );
                }
                if let Some(input) = split.inputs.get_mut(k) {
                    input.viewpoint = p.settings.viewpoint;
                }
                // Their own FOV (issue #194 B10: the Game Menu's FOV row is theirs).
                let fov = p.settings.fov_scales();
                walk.with_local(k, |w| w.fov = fov);
            }
            if let Some(f) = self.split_feeds.get_mut(k - 1) {
                walk.with_local(k, |w| f.set_opening_medals(w));
            }
        }
        if let Some(kb) = split.seats.keyboard_player().filter(|&k| k > 0) {
            let settings = seat_settings(&self.profile, &self.split_profiles, &split.seats, kb);
            self.kbm.follow(settings);
            self.refresh_context_bindings();
        }
    }

    /// The settings the keyboard and mouse play with: the keyboard player's own profile's when
    /// split ([`seat_settings`]), else the host's.
    pub(in crate::windowed) fn keyboard_settings(&self) -> &game::profile::Settings {
        keyboard_settings_of(
            &self.profile,
            &self.split_profiles,
            self.split.as_ref().map(|s| &s.seats),
        )
    }

    /// The local player who holds the keyboard and mouse: their seat when split, else the
    /// first player (0 too when no seat holds it; its input is dropped then).
    pub(in crate::windowed) fn keyboard_seat(&self) -> usize {
        match self.split.as_ref() {
            Some(s) if self.split_on() => s.seats.keyboard_player().unwrap_or(0),
            _ => 0,
        }
    }

    /// Split with the Game Menu open by a known player: `Some(their pad)` (`Some(None)` when they
    /// play on the keyboard or their pad is gone), else `None` (any pad drives the menus).
    pub(in crate::windowed) fn pause_owner_pad(&self) -> Option<Option<gilrs::GamepadId>> {
        let owner = self
            .pause_owner
            .filter(|_| self.paused && self.split_on())?;
        if self.lan_menu_by_free_keyboard() {
            return Some(None);
        }
        Some(self.split.as_ref().and_then(|s| s.seats.pad_of(owner)))
    }

    /// A LAN split round's Game Menu (issue #194 B20): the local player whose cell it covers,
    /// its opener (the round runs on under it, so every other cell keeps its HUD, tags and
    /// notices, and the mouse keeps aiming for a keyboard player who did not open it). `None`
    /// out of one: an offline split menu covers the whole window and freezes everyone.
    pub(in crate::windowed) fn lan_menu_view(&self) -> Option<usize> {
        if !(self.paused && self.netplay.is_some() && self.split_on()) {
            return None;
        }
        Some(
            self.pause_opened_by
                .map(|(o, _)| o)
                .or(self.pause_owner)
                .unwrap_or_else(|| self.keyboard_seat()),
        )
    }

    /// A LAN split round's Game Menu opened by Esc with nobody on the keyboard (issue #194
    /// B20): only the keyboard drives it, and no pad player stands still for it (the round runs
    /// on under the menu, and the first player did not open it).
    pub(in crate::windowed) fn lan_menu_by_free_keyboard(&self) -> bool {
        self.netplay.is_some() && self.paused && matches!(self.pause_opened_by, Some((_, true)))
    }

    /// Split, the Game Menu open: `live[i]` says local player `i`'s own pad is connected now.
    /// Offline, a menu whose owner's pad has gone (unplugged, flat, dropped) passes to a seat
    /// that can still drive it ([`menu_driver`]), never left with nobody. A LAN round runs on
    /// under the menu, so there it is never passed on: it closes ([`lan_menu_closes`]; the
    /// opener's bot stands in, `lan_presence`), and an open Controls page goes with it,
    /// unsaved, as Back would leave it.
    pub(in crate::windowed) fn settle_split_menu(
        &mut self,
        keyboard: Option<usize>,
        live: &[bool],
    ) {
        let Some(owner) = self.pause_owner.filter(|_| self.paused) else {
            return;
        };
        let connected = |i: usize| live.get(i).copied().unwrap_or(false);
        if self.netplay.is_some() {
            let by_keys = matches!(self.pause_opened_by, Some((_, true)));
            if lan_menu_closes(owner, by_keys, live.len(), keyboard, connected) {
                self.controls = None;
                self.paused = false;
                self.pause_owner = None;
                self.pause_opened_by = None;
                self.pause_menu.reset();
            }
        } else {
            self.pause_owner = Some(menu_driver(owner, live.len(), keyboard, connected));
        }
    }

    /// Local player `i`'s own pad is seated and connected now.
    pub(in crate::windowed) fn seat_pad_connected(&self, i: usize) -> bool {
        let Some(id) = self.split.as_ref().and_then(|s| s.seats.pad_of(i)) else {
            return false;
        };
        self.gilrs
            .as_ref()
            .is_some_and(|g| g.connected_gamepad(id).is_some())
    }

    /// Split, paused: the pad that captures on the Controls editor, that of the local player
    /// whose profile the page edits (`Controls::seat`), whoever drives the menu now; `Some(None)`
    /// when they have no pad (the keyboard, or theirs is gone). `None` otherwise: the active pad
    /// captures, as it always did (issue #194 B10).
    pub(in crate::windowed) fn controls_pad(&self) -> Option<Option<gilrs::GamepadId>> {
        let seat = self.controls.as_ref()?.seat;
        let s = self
            .split
            .as_ref()
            .filter(|_| self.paused && self.split_on())?;
        let local = (0..s.seats.players()).find(|&k| profile_seat(&s.seats, k) == seat);
        Some(local.and_then(|k| s.seats.pad_of(k)))
    }

    /// Do the keyboard's menu keys drive the menus this frame? Always, except in split with the
    /// Game Menu open by someone else: the keyboard counts as its own player, or as the lowest
    /// seated player when nobody plays on it (`SPLITSCREEN.md` section 15). A menu the free
    /// keyboard opened (Esc with nobody on it) stays the keyboard's to move through and close,
    /// whichever pad drives it too once its first seat's pad has gone ([`menu_driver`]).
    pub(in crate::windowed) fn pause_keyboard_drives(&self) -> bool {
        match self.pause_owner.filter(|_| self.paused && self.split_on()) {
            Some(owner) => {
                owner == self.keyboard_seat() || matches!(self.pause_opened_by, Some((_, true)))
            }
            None => true,
        }
    }

    /// Who opens the Game Menu with this frame's Start: the keyboard's player (Esc) or the seat
    /// whose own pad pressed it (`menu_edges` reads every seated pad's Start); `None` when no
    /// seated pad did (an unseated pad's Start opens nothing).
    ///
    /// A LAN split round with nobody on the keyboard: Esc opens nothing while any seated player
    /// still has their pad ([`lan_free_keyboard_opens`]), since the round runs on under the menu
    /// and it would cover a player who did not open it.
    pub(in crate::windowed) fn pause_opener(&self, keyboard: bool) -> Option<usize> {
        let split = self.split.as_ref()?;
        if keyboard {
            if self.netplay.is_some()
                && self.split_on()
                && split.seats.keyboard_player().is_none()
                && !lan_free_keyboard_opens(split.seats.players(), |i| self.seat_pad_connected(i))
            {
                return None;
            }
            if self.netplay.is_none() && split.seats.keyboard_player().is_none() {
                return Some(free_keyboard_opener(
                    split.seats.players(),
                    |i| self.seat_pad_connected(i),
                    &self.away_flags(),
                ));
            }
            return Some(self.keyboard_seat());
        }
        self.split_start_seat
    }

    /// Split: the icon set the Controls editor for Players-screen seat `seat` names pad buttons
    /// in ([`seat_icon_set`]). `None` out of a split battle: the host's choice on the device in
    /// use, as in single player.
    pub(in crate::windowed) fn editor_icon_set(
        &self,
        seat: usize,
    ) -> Option<ui::input_icons::IconSet> {
        if !self.split_on() {
            return None;
        }
        let split = self.split.as_ref()?;
        seat_icon_set(
            &self.profile,
            &self.split_profiles,
            &split.seats,
            seat,
            |i| {
                split
                    .seats
                    .pad_of(i)
                    .zip(self.gilrs.as_ref())
                    .map(|(id, g)| input::pad_family(&g.gamepad(id)))
            },
            self.split_icon_fallback(),
        )
    }

    /// The device a split player's prompts show before their pad is known: the device in use,
    /// a pad's family for the keyboard (a split prompt is for a pad).
    fn split_icon_fallback(&self) -> game::input_icons::Device {
        match self.icon_device.device() {
            game::input_icons::Device::KeyboardMouse => {
                game::input_icons::Device::Pad(input::PadFamily::XboxOne)
            }
            pad => pad,
        }
    }

    /// Each local player's prompt icons: their own pad's (the profile's icon choice applied to
    /// their pad's family and the profile's pad bindings), the keyboard's for the keyboard player
    /// only. A player with no pad yet shows the pad family last in use.
    pub(in crate::windowed) fn split_icons(&self) -> Vec<ui::input_icons::Icons> {
        let Some(split) = self.split.as_ref() else {
            return Vec::new();
        };
        let fallback = self.split_icon_fallback();
        (0..split.inputs.len())
            .map(|i| {
                let keyboard = split.seats.keyboard_player() == Some(i);
                let family = split
                    .seats
                    .pad_of(i)
                    .zip(self.gilrs.as_ref())
                    .map(|(id, g)| input::pad_family(&g.gamepad(id)));
                let device = game::split_ui::seat_device(keyboard, family, fallback);
                let settings = seat_settings(&self.profile, &self.split_profiles, &split.seats, i);
                let set = game::input_icons::set_for(settings.input_icons, device);
                game::input_icons::with_keyboard(
                    game::input_icons::icons(set, &settings.controller_bindings),
                    &self.kbm.bindings,
                )
            })
            .collect()
    }

    /// Each local player's own menu edges this frame (issue #194 B9): their own pad's presses
    /// ([`pad_menu_bits`]), and the keyboard's menu keys for the keyboard player only. Empty when
    /// not split. Read after `menu_edges` pumped the pads this frame.
    pub(in crate::windowed) fn seat_menu_edges(&mut self) -> Vec<u32> {
        let keys = self.key_menu_edges;
        let blocked = self.loading_pad_blocked;
        let stats = self
            .walk
            .as_ref()
            .is_some_and(|(w, _)| w.round_end.as_ref().is_some_and(|r| r.stats.is_some()));
        let gilrs = self.gilrs.as_ref();
        let Some(split) = self.split.as_mut() else {
            return Vec::new();
        };
        let n = split.inputs.len();
        split.menu_prev.resize(n, 0);
        let keyboard = split.seats.keyboard_player();
        (0..n)
            .map(|i| {
                let prev = split.menu_prev[i];
                let now = match (gilrs, split.seats.pad_of(i)) {
                    (Some(g), Some(id)) if !blocked => g
                        .connected_gamepad(id)
                        .map_or(0, |p| pad_menu_bits(&p, prev, stats)),
                    _ => 0,
                };
                split.menu_prev[i] = now;
                let mut edges = game::kbm::menu_edges(now, prev, 0, false);
                if keyboard == Some(i) {
                    edges |= keys;
                }
                edges
            })
            .collect()
    }

    /// Step every local player's own scoreboard hold (issue #194 B9): their own pad's board
    /// button and Switch Weapon (`split.pads`, sampled this frame when `sampled`, else released),
    /// and the keyboard's board key for the keyboard player only.
    pub(in crate::windowed) fn step_split_score_holds(&mut self, sampled: bool, dt: f32) {
        let key = self.kbm.scoreboard_held();
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let keyboard = split.seats.keyboard_player();
        let n = split.inputs.len();
        split.score_holds.resize(n, Default::default());
        for i in 0..n {
            let pad = split
                .pads
                .get(i)
                .copied()
                .filter(|_| sampled)
                .unwrap_or_default();
            split.score_holds[i].step(
                pad.buttons & core::sim::buttons::SPAWN_CLASS_PREV != 0,
                pad.buttons & core::sim::buttons::SWITCH_WEAPON != 0,
                key && keyboard == Some(i),
                dt,
            );
        }
    }

    /// Is this frame a split-screen one: the flag seated several people on the live walk.
    pub(in crate::windowed) fn split_on(&self) -> bool {
        self.split.is_some() && self.walk.as_ref().is_some_and(|(w, _)| w.local_count() > 1)
    }

    /// Issue #194 B20: each walk local's Players-screen seat in a LAN round ([`lan_seats_of`]).
    /// `None` out of a LAN round.
    pub(in crate::windowed) fn lan_split_seats(
        &self,
        walk: &game::walk::WalkSim,
    ) -> Option<Vec<usize>> {
        let n = self.netplay.as_ref()?;
        Some(lan_seats_of(&n.locals, self.split_party.as_ref(), walk))
    }

    /// The cells of this frame's views in the window, when split, by local player: the host
    /// profile's Splitscreen options (two-player split and each seat's place, `SPLITSCREEN.md`
    /// 18.1 item 4), read every frame, so a change re-lays out on the next one.
    pub(in crate::windowed) fn split_cells(&self) -> Option<Vec<Cell>> {
        if !self.split_on() {
            return None;
        }
        let (w, h) = self.renderer.as_ref()?.size();
        let n = self.walk.as_ref()?.0.local_count();
        let seats = &self.split.as_ref()?.seats;
        Some(split_cells_for(
            &self.profile.settings.splitscreen,
            n,
            w,
            h,
            |i| seats.seat_number(i),
        ))
        .filter(|c| c.len() == n)
    }

    /// Local player `i`'s name as the cells show it: `App.names` by their slot, else the
    /// Players screen's number, as `battle_names` would give.
    pub(in crate::windowed) fn local_display_name(&self, i: usize) -> String {
        let slot = self
            .walk
            .as_ref()
            .map_or(i as u8, |(w, _)| w.local_slot_of(i));
        match (self.names.get(slot), &self.split) {
            (Some(n), _) => n.to_owned(),
            (None, Some(s)) => local_name(&s.seats, i, &self.profile.name, &self.split_profiles),
            (None, None) => self.names.name_or_default(slot),
        }
    }

    /// The Splitscreen page's row names by seat (issue #194 B22, `MenuModel::split_names`): each
    /// seated player's name from the same source as the "Paused by" line and the kill feed
    /// ([`App::local_display_name`]: the session names first, then the seat's profile), through
    /// the single-player filter, so one player reads the same across the menu and the feed.
    /// `None` (the row says "P#") where nothing better than the "Player N" fallback exists, as
    /// for local player 0 on a seat other than P1, who plays on the host profile there.
    pub(in crate::windowed) fn split_seat_names<Id: Copy + PartialEq>(
        &self,
        seats: &game::local_seats::Seats<Id>,
    ) -> [Option<String>; 4] {
        let mut out: [Option<String>; 4] = Default::default();
        let count = self.walk.as_ref().map(|(w, _)| w.local_count());
        for i in 0..seats.players() {
            let seat = seats.seat_number(i);
            let slot = match &self.walk {
                Some((w, _)) if i < w.local_count() => w.local_slot_of(i),
                _ => i as u8,
            };
            let shown = if count.is_none_or(|c| i < c) {
                self.local_display_name(i)
            } else {
                local_name(seats, i, &self.profile.name, &self.split_profiles)
            };
            let fallback = |n: &str| {
                n == format!("Player {}", seat + 1)
                    || n == format!("Player {}", u32::from(slot) + 1)
            };
            if let Some(cell) = out.get_mut(seat) {
                *cell = super::single_player_name(false, &shown).filter(|n| !fallback(n));
            }
        }
        out
    }

    /// Split: the Game Menu's line naming who opened it (issue #194 B22), `opener` the local
    /// player: "Paused by" and their name as the kill feed, the waiting line and the lost notice
    /// give it ([`App::local_display_name`]: the session names first, then the seat's profile),
    /// or "Paused (keyboard)" when the keyboard opened it with nobody playing on it. `None` out of
    /// a split battle or with no menu open. Local player 0 sitting on a seat other than P1 has
    /// no profile of its own there and reads "Player N" (`local_name`). `driver` is who drives
    /// the menu now ([`menu_driver`]): once the opener's pad is gone and the menu has passed to
    /// someone else, the line names that new owner (`SPLITSCREEN.md` §4, B13b), while the rows
    /// stay the opener's.
    ///
    /// A LAN round never pauses (the round and the other cells run on under the menu), so
    /// there the line claims no pause: "Han's menu (battle runs on)", or "Keyboard menu (battle
    /// runs on)" for the keyboard with nobody on it.
    pub(in crate::windowed) fn paused_by_line(
        &self,
        opener: Option<usize>,
        driver: Option<usize>,
    ) -> Option<String> {
        let o = opener?;
        self.split.as_ref()?;
        if self.netplay.is_some() {
            let who = match self.pause_opened_by {
                Some((_, true)) => None,
                _ => Some(self.local_display_name(o)),
            };
            return Some(game::split_ui::lan_menu_line(who.as_deref()));
        }
        // The free keyboard opened it: it still drives it ([`App::pause_keyboard_drives`]),
        // whichever pad drives it too, so the line keeps saying so.
        if matches!(self.pause_opened_by, Some((_, true))) {
            return Some("Paused (keyboard)".to_string());
        }
        if let Some(d) = driver.filter(|d| *d != o) {
            return Some(format!("Paused by {}", self.local_display_name(d)));
        }
        Some(format!("Paused by {}", self.local_display_name(o)))
    }

    /// Split, round-end stats up (issue #194): each cell whose player has left their own pages,
    /// with the line naming who the round still waits for (the players here who have not left;
    /// an away player is not waited for). `away[i]`: player `i` is away.
    pub(in crate::windowed) fn split_waiting(
        &self,
        cells: &[Cell],
        away: &[bool],
    ) -> Vec<(Cell, String)> {
        let Some(r) = self
            .walk
            .as_ref()
            .and_then(|(w, _)| w.round_end.as_ref())
            .filter(|r| r.stats.is_some() && !r.done())
        else {
            return Vec::new();
        };
        let here = |i: usize| !away.get(i).copied().unwrap_or(false);
        let still: Vec<String> = (0..cells.len())
            .filter(|&i| here(i) && !r.has_left(i))
            .map(|i| self.local_display_name(i))
            .collect();
        if still.is_empty() {
            return Vec::new();
        }
        let line = game::split_ui::waiting_line(&still);
        (0..cells.len())
            .filter(|&i| here(i) && r.has_left(i))
            .map(|i| (cells[i], line.clone()))
            .collect()
    }

    /// Per view: is that player away (their controller is gone)? Empty when not split.
    pub(in crate::windowed) fn away_flags(&self) -> Vec<bool> {
        match (self.split_on(), &self.walk) {
            (true, Some((w, _))) => (0..w.local_count()).map(|i| w.is_suspended(i)).collect(),
            _ => Vec::new(),
        }
    }

    /// Seat this frame's pads (issue #194): a seated pad that is gone leaves its player waiting, a
    /// deliberate press from a free pad takes a waiting seat or a new one, and the walk suspends or
    /// resumes each player whose controller went or came back (`game::local_seats::Presence`).
    /// Run every split frame with the battle's pads ([`App::sample_split_pads`]) and also while
    /// the round's end is up, so a player who comes back during the stats gets their own pages.
    pub(in crate::windowed) fn seat_split_pads(&mut self) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let Some((walk, _)) = self.walk.as_mut() else {
            return;
        };
        let n = walk.local_count();
        if let Some(g) = self.gilrs.as_mut() {
            let map = &self.profile.settings.controller_bindings;
            if input::pump_tracking(g, &mut self.active_pad) {
                self.pad_warning = input::log_pads_with(g, map, &self.active_pad);
            }
            for i in 0..n {
                let Some(id) = split.seats.pad_of(i) else {
                    continue;
                };
                if !g.gamepad(id).is_connected() {
                    split.seats.gone(id);
                    split.inputs[i].reset_stick();
                    println!("split: player {i} lost their controller");
                }
            }
            // A pad asking whose it is (identical models): any of its pads' d-pad picks, the
            // A of the pad pressing it takes the seat shown for that pad.
            let seats = &mut split.seats;
            let inputs = &mut split.inputs;
            split.picks.retain_mut(|p| {
                let live =
                    p.retain(|id| g.gamepad(id).is_connected() && seats.player_of(id).is_none());
                if live {
                    for id in p.pads() {
                        let pad = g.gamepad(id);
                        if let Some(i) = p.step(seats, id, pick_bits(&pad)) {
                            inputs[i].reset_stick();
                            println!("split: player {i} picked {}", pad.name());
                        }
                        if !p.open() {
                            break;
                        }
                    }
                }
                live && p.open()
            });
            for id in input::usable_ids(g) {
                let pad = g.gamepad(id);
                if split.seats.player_of(id).is_none()
                    && !split.picks.iter().any(|p| p.has(id))
                    && !split.left_out.contains(&id)
                    && pad.is_connected()
                    && pad_wants_in(&pad)
                {
                    let uuid = pad.uuid();
                    match split.seats.offer_alike(
                        id,
                        |old| g.gamepad(old).is_connected(),
                        |old| g.gamepad(old).uuid() == uuid,
                    ) {
                        Some(game::local_seats::Offered::Seat(i)) => {
                            split.inputs[i].reset_stick();
                            println!("split: player {i} is on {}", pad.name());
                        }
                        Some(game::local_seats::Offered::Choose(c)) => {
                            let held = pick_bits(&pad);
                            // An identical pad of an open question answers it too; a pad of
                            // another model opens its own (each cell names its own question).
                            match split.picks.iter_mut().position(|p| p.join(&c, held)) {
                                Some(k) => println!(
                                    "split: {} joins the pick of players {:?}",
                                    pad.name(),
                                    split.picks[k].choice.seats
                                ),
                                None => {
                                    println!(
                                        "split: {} could be players {:?}; its holder picks",
                                        pad.name(),
                                        c.seats
                                    );
                                    split.picks.push(PadPick::new(c, held));
                                }
                            }
                        }
                        None => {}
                    }
                }
            }
        }
        // A LAN round (issue #194 B20, B17's game side): a lost pad only tells the session
        // (`Peer::set_local_away`); the round's bundles take that slot out and seat it again on
        // every machine alike. Asked every frame, so a new link hears every pad still missing.
        if let Some(net) = self.netplay.as_mut() {
            let slots: Vec<u8> = (0..n).map(|k| walk.local_slot_of(k)).collect();
            for i in
                game::local_seats::lan_presence(&split.seats, &slots, &mut net.peer, &mut net.link)
            {
                split.inputs[i].reset_stick();
            }
            return;
        }
        // A lost pad suspends its player in the walk and a returning one resumes them behind
        // their spawn screens (`game::local_seats::Presence`). Only that player is touched.
        for i in apply_presence(
            &split.seats,
            &mut split.presence,
            &mut split.away,
            walk,
            &self.split_profiles,
        ) {
            split.inputs[i].reset_stick();
        }
    }

    /// Sample every player's own pad for this frame into `split.pads` (and `split.looks`):
    /// pads join as they are used, a pad that went away leaves its player on a neutral pad.
    /// The first player's stick sample goes to the black box as the single player's does.
    pub(in crate::windowed) fn sample_split_pads(&mut self) {
        self.seat_split_pads();
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let Some((walk, _)) = self.walk.as_mut() else {
            return;
        };
        let n = walk.local_count();
        let keyboard = split.seats.keyboard_player();
        if keyboard.is_none() {
            // The keyboard and mouse drive no soldier: what they pile up is dropped.
            self.kbm.drop_taps();
            self.kbm.clear_look();
        }
        split.pads.clear();
        split.looks.clear();
        for i in 0..n {
            let profile = seat_settings(&self.profile, &self.split_profiles, &split.seats, i);
            let input = &mut split.inputs[i];
            let is_keyboard = keyboard == Some(i);
            let held = split.seats.pad_of(i);
            let gilrs = self.gilrs.as_ref();
            let kbm = &mut self.kbm;
            if i > 0 {
                // Their own profile's layout for the context they play in (vehicle, flyer).
                input.follow_context(game::control_layout::current_of(walk, i), profile);
            }
            let sample0 = &mut self.stick_sample;
            if walk.is_suspended(i) {
                // Away: their unit handle may name a bot's index, so nothing reads it.
                split.pads.push(PadState::default());
                split.looks.push(PadState::default());
                continue;
            }
            // Lent out for the sample (the closure below holds `input`), given back after it.
            let own_map = input.pad_map.take();
            let mut toggled = None;
            let bindings = match i {
                0 => self.context_gamepad.as_ref(),
                _ => own_map.as_ref(),
            }
            .unwrap_or(&profile.controller_bindings);
            let pad = walk.with_local(i, |w| {
                let controls = w.flight_controls(profile.flight_controls);
                let look = if controls.is_some() {
                    1.0
                } else {
                    w.pad_look_for_seat(profile.pad_look_sensitivity)
                };
                let learned = w.player_on_foot() && !w.space_battle();
                let (raw, sample) = match (gilrs, held) {
                    (Some(g), Some(id)) if g.gamepad(id).is_connected() => {
                        let pad = g.gamepad(id);
                        if input.gameplay_stick.controller != Some(id) {
                            input.stick_range.reset();
                        }
                        input.gameplay_stick.select(Some(id));
                        let sticks = [
                            pad.value(gilrs::Axis::LeftStickX),
                            pad.value(gilrs::Axis::LeftStickY),
                        ];
                        input.stick_range.feed(sticks[0], sticks[1]);
                        let full = stick_full(&input.stick_range, learned);
                        let (state, arms) = input::pad_from_gamepad_with_arms(
                            &pad,
                            bindings,
                            input.gameplay_stick.arms,
                            look,
                            full,
                        );
                        input.gameplay_stick.arms = arms;
                        (state, (sticks, full))
                    }
                    _ => {
                        input.reset_stick();
                        (PadState::default(), ([0.0; 2], [0.0; 2]))
                    }
                };
                if i == 0 {
                    *sample0 = sample;
                }
                let pad = match (controls, is_keyboard) {
                    (Some(_), true) => kbm.flyer_pad(
                        w.map_flight_sticks(profile.flight_controls, raw)
                            .expect("flight controls selected"),
                    ),
                    (Some(_), false) => w
                        .map_flight_sticks(profile.flight_controls, raw)
                        .expect("flight controls selected"),
                    (None, true) => kbm.pad(raw),
                    (None, false) => raw,
                };
                let pad = game::pause::resume_pad(&mut input.resume_gate, pad);
                let pad = w.apply_sprint_latch(&mut input.sprint_latch, pad);
                if input.view_toggle.pressed(&pad) {
                    input.viewpoint = input.viewpoint.toggled();
                    toggled = Some(input.viewpoint);
                }
                pad
            });
            if let Some(v) = toggled {
                keep_viewpoint(
                    &mut self.profile,
                    &mut self.split_profiles,
                    &split.seats,
                    i,
                    v,
                );
            }
            input.pad_map = own_map;
            split.pads.push(pad);
            // The held stick's look; the keyboard player's mouse look is the frame's own.
            split.looks.push(PadState {
                mx: 0,
                my: 0,
                ..pad
            });
        }
    }
}
