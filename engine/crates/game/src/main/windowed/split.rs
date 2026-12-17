//! Splitscreen in the window (issue #194, `analysis/plan/SPLITSCREEN.md` phase 2b, stage A).
//!
//! The main menu's Splitscreen row opens the Players screen (`front.rs`, `game::local_seats::Party`),
//! and an Instant Action launched from its mode list starts with those seats, in that order
//! ([`seat`] with the party). The developer shortcut `--local-players N` (2..=4) seats N people on
//! this machine from empty seats and draws one view each.
//! `--local-keyboard` makes player 0 the keyboard-and-mouse player; without it the keyboard and
//! mouse drive menus, the pause menu and Esc only. Gamepads become players in the order they
//! send input ([`game::local_seats::Seats`]). A player with no pad yet has a neutral pad and
//! their view is still drawn from their camera (they stand on the spawn screens).
//!
//! Each view draws its own BF2 HUD, spawn pages and round-end screens inside its cell, and the
//! native Game Menu covers the whole window, driven by the player who opened it
//! (`game::split_ui`, laid out over the whole cell by `ui::hud_draw::Frame::cell`). The egui half
//! of each view's HUD is drawn per cell too (issue #194 B8): its round timer (in the counts row,
//! left of the counts, `game::name_tags::cell_timer_at`), its banner and the name
//! tags it sees, each in its own cell. The fps counter (under the FPS Counter option),
//! lost-controller notices and pad warning are egui, over the whole window. The one-player path
//! is not touched: every function here is reached only when `App::split_on` holds.
//!
//! Shared once per frame (the code that was already in the frame handler, run for player 0):
//! the sim step, particles and fx advance, soldier animation, the world's poses (doors,
//! turrets, stations), holograms, voice, music, the black box, dynamic resolution and the frame
//! profile. Run per view ([`render_views`]): the camera, the draw lists (units, vehicles,
//! soldier skins, weapons, cloth), see-through, first-person arms, the point lights and bolts,
//! the particle submit, the puff and squad-marker draws, and the render itself.

use super::{
    front, hud_model, lan, menu_actions, single_player_name, spawn_screen_up, stats_pages,
    stick_full, tick_hook, tracked_velocity, walk_draws, App, GameplayStick,
};
use core::sim::PadState;
#[cfg(test)]
use game::split_layout::Cell;
use std::sync::OnceLock;

/// The debug flags: how many people and whether the keyboard and mouse play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::windowed) struct Config {
    pub players: usize,
    pub keyboard: bool,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

/// Record `--local-players` and `--local-keyboard` (once, before the window opens).
pub(crate) fn set_config(players: usize, keyboard: bool) {
    let players = players.clamp(2, input::owners::MAX_LOCAL_PLAYERS);
    let _ = CONFIG.set(Config { players, keyboard });
}

fn config() -> Option<Config> {
    CONFIG.get().copied()
}

/// What one player's pad needs between frames (the fields that are single on `App`).
pub(in crate::windowed) struct PlayerInput {
    gameplay_stick: GameplayStick<gilrs::GamepadId>,
    stick_range: input::StickRange,
    sprint_latch: input::SprintLatch,
    pub resume_gate: core::sim::HeldEat,
    view_toggle: game::viewpoint::ViewToggle,
    viewpoint: game::viewpoint::Viewpoint,
    pub rumble_effect: Option<gilrs::ff::Effect>,
    /// A player after the first: the control context their pad table is for, and that table
    /// (their seat profile's per-context layout, as `App::context_gamepad` is the first's).
    pad_context: Option<ui::menu::ControlContext>,
    pad_map: Option<input::Mapping>,
    /// Their profile's layouts changed (the Game Menu's controls editor, issue #194 B10): the
    /// pad table is rebuilt on the next sample whatever the context.
    pad_stale: bool,
}

impl PlayerInput {
    pub(in crate::windowed) fn new(viewpoint: game::viewpoint::Viewpoint) -> Self {
        PlayerInput {
            gameplay_stick: GameplayStick::default(),
            stick_range: input::StickRange::default(),
            sprint_latch: input::SprintLatch::default(),
            resume_gate: core::sim::HeldEat::default(),
            view_toggle: game::viewpoint::ViewToggle::default(),
            viewpoint,
            rumble_effect: None,
            pad_context: None,
            pad_map: None,
            pad_stale: false,
        }
    }

    /// Issue #194 (B10): this player's viewpoint, set from their profile by a Game Menu row.
    pub(in crate::windowed) fn set_viewpoint(&mut self, v: game::viewpoint::Viewpoint) {
        self.viewpoint = v;
    }

    /// The viewpoint stamped on this player's pad.
    pub(in crate::windowed) fn viewpoint(&self) -> game::viewpoint::Viewpoint {
        self.viewpoint
    }

    /// Issue #194 (B10): this player's profile layouts changed; the next sample rebuilds the
    /// pad table from them.
    pub(in crate::windowed) fn relayout(&mut self) {
        self.pad_stale = true;
    }

    /// A player after the first now plays in `context` (on foot, a vehicle, a flyer): their pad
    /// table is their own profile's (`profile`, their seat's, [`seat_settings`]) layout for it,
    /// rebuilt when the context changes or their layouts did ([`PlayerInput::relayout`]). The
    /// first player's is `App::context_gamepad`, the host profile's (issue #194 B22).
    fn follow_context(
        &mut self,
        context: Option<ui::menu::ControlContext>,
        profile: &game::profile::Settings,
    ) {
        if context != self.pad_context || self.pad_stale {
            self.pad_stale = false;
            self.pad_context = context;
            self.pad_map = context
                .and_then(|c| game::control_layout::gamepad(c, profile.gamepad_layouts.get(c)));
        }
    }

    fn reset_stick(&mut self) {
        self.gameplay_stick.select(None);
        self.stick_range.reset();
    }
}

/// The split match's state on the `App`.
pub(in crate::windowed) struct SplitState {
    pub seats: game::local_seats::Seats<gilrs::GamepadId>,
    pub inputs: Vec<PlayerInput>,
    /// This frame's finished pad of each player, by local index.
    pub pads: Vec<PadState>,
    /// The held-stick look each player's view folds in (`render_blend::blend_in_looking`).
    pub looks: Vec<PadState>,
    /// Which players the walk has suspended (a lost controller), and what to give back to each
    /// when their pad returns (`WalkSim::suspend_local_player`).
    pub presence: game::local_seats::Presence,
    pub away: Vec<Option<game::walk::Suspended>>,
    /// Each player's own scoreboard hold, stepped by their own pad (the keyboard's key only for
    /// the keyboard player), by local index (issue #194 B9).
    pub score_holds: Vec<ui::scoreboard::Hold>,
    /// Each further player's own round-end stats pages, by local index (index 0 stays `None`:
    /// the first player's are `walk.round_end`'s). `None` while that player is away; made when
    /// they come back while the pages are up ([`fill_split_stats_pages`]).
    pub stats: Vec<Option<ui::stats::StatsScreens>>,
    /// Each player's menu buttons held last frame, for their own pad's menu edges
    /// ([`App::seat_menu_edges`]).
    pub menu_prev: Vec<u32>,
    /// A LAN round's pads of the Players-screen seats the session left out (refused, or with no
    /// profile; issue #194 B20): they hold no seat here, and never take a waiting player's.
    pub left_out: Vec<gilrs::GamepadId>,
    /// A LAN round's split (issue #194 B20).
    pub lan: bool,
    /// The open questions of returning pads that could be several waiting players' (identical
    /// models): a holder picks whose seat their pad takes ([`PadPick`]). One per pad model, each
    /// over its own waiting players; identical pads share theirs.
    pub picks: Vec<PadPick<gilrs::GamepadId>>,
}

/// An open [`game::local_seats::SeatChoice`] and its pads' pick buttons held last frame: any of
/// its pads' d-pad left or right moves the pick between the waiting players and that pad's A
/// (South) takes the seat shown, each on the press. A second identical pad that comes back while
/// the question is open joins it ([`PadPick::join`]), so either holder can answer and nobody is
/// left pressing a d-pad that does nothing. The waiting cells say it ([`pick_line`]).
pub(in crate::windowed) struct PadPick<Id> {
    /// The question; its `pad` is the pad that opened it (whose model the lines name).
    pub choice: game::local_seats::SeatChoice<Id>,
    /// Every pad that may answer, with its pick buttons held last frame.
    pads: Vec<(Id, u8)>,
}

/// [`PadPick`]'s buttons as bits.
pub(in crate::windowed) const PICK_LEFT: u8 = 1;
pub(in crate::windowed) const PICK_RIGHT: u8 = 2;
pub(in crate::windowed) const PICK_TAKE: u8 = 4;

impl<Id: Copy + PartialEq> PadPick<Id> {
    /// A pick opened by a press whose buttons (`held`) are still down: none of them counts until
    /// it is let go and pressed again.
    pub fn new(choice: game::local_seats::SeatChoice<Id>, held: u8) -> Self {
        let pads = vec![(choice.pad, held)];
        PadPick { choice, pads }
    }

    /// Another returning pad's own question (`other`, opened by its press with `held` down)
    /// while this one is open: when the two share a waiting player (identical pads of one
    /// group), that pad may answer this question too, and its press now counts as the opening
    /// one did. `false` for an unrelated question, which waits for this one to close.
    pub fn join(&mut self, other: &game::local_seats::SeatChoice<Id>, held: u8) -> bool {
        if !other.seats.iter().any(|i| self.choice.seats.contains(i)) {
            return false;
        }
        if !self.has(other.pad) {
            self.pads.push((other.pad, held));
        }
        for i in &other.seats {
            if !self.choice.seats.contains(i) {
                self.choice.seats.push(*i);
            }
        }
        self.choice.seats.sort_unstable();
        true
    }

    /// May `pad` answer this question?
    pub fn has(&self, pad: Id) -> bool {
        self.pads.iter().any(|(p, _)| *p == pad)
    }

    /// The pads that may answer, in the order they came.
    pub fn pads(&self) -> Vec<Id> {
        self.pads.iter().map(|(p, _)| *p).collect()
    }

    /// Only the pads `keep` allows may answer from now on (one that went, or was seated).
    /// `false` when none is left.
    pub fn retain(&mut self, keep: impl Fn(Id) -> bool) -> bool {
        self.pads.retain(|(p, _)| keep(*p));
        if let Some((p, _)) = self.pads.first() {
            if !self.has(self.choice.pad) {
                self.choice.pad = *p;
            }
        }
        !self.pads.is_empty()
    }

    /// One frame of `pad`'s pick buttons (`bits`): moves the pick, or takes its seat in `seats`
    /// for that pad (the local player it took; the pad answers no more). Seats that stopped
    /// waiting drop out first.
    pub fn step(
        &mut self,
        seats: &mut game::local_seats::Seats<Id>,
        pad: Id,
        bits: u8,
    ) -> Option<usize> {
        seats.still_waiting(&mut self.choice);
        let k = self.pads.iter().position(|(p, _)| *p == pad)?;
        let pressed = bits & !self.pads[k].1;
        self.pads[k].1 = bits;
        if pressed & PICK_LEFT != 0 {
            self.choice.step(-1);
        }
        if pressed & PICK_RIGHT != 0 {
            self.choice.step(1);
        }
        if pressed & PICK_TAKE != 0 {
            let opener = self.choice.pad;
            self.choice.pad = pad;
            let took = seats.take_choice(&self.choice);
            self.choice.pad = opener;
            if took.is_some() {
                self.pads.remove(k);
                if let Some((p, _)) = self.pads.first().filter(|_| opener == pad) {
                    self.choice.pad = *p;
                }
                seats.still_waiting(&mut self.choice);
            }
            return took;
        }
        None
    }

    /// Is the pick still a question? Fewer than two waiting players left, or no pad left to
    /// answer: each pad's next press goes to the one left by itself.
    pub fn open(&self) -> bool {
        self.choice.seats.len() >= 2 && !self.pads.is_empty()
    }
}

/// The acting line of waiting player `i`'s lost-controller notice while a returning pad asks
/// whose it is ([`PadPick`]), its glyph's sheet then its label: the player it would take now sees
/// the pad's A glyph, the others its d-pad left/right glyph (which moves the pick to them), in the pad's own button names under waiting
/// player `i`'s own icon choice ([`seat_settings`]: `host` for the first player, their seat's
/// profile otherwise; `fallback` without the pad). `None` for anyone else (their notice keeps
/// its own line). By field, as the window's overlay pass borrows the `App`.
pub(in crate::windowed) fn pick_line(
    split: Option<&SplitState>,
    gilrs: Option<&gilrs::Gilrs>,
    host: &game::profile::Profile,
    profiles: &[Option<game::profile::Profile>; 4],
    fallback: game::input_icons::Device,
    i: usize,
    name: &str,
) -> Option<(&'static str, String)> {
    let split = split?;
    let pick = split.picks.iter().find(|p| p.choice.seats.contains(&i))?;
    let family = gilrs.map(|g| input::pad_family(&g.gamepad(pick.choice.pad)));
    pick_line_for(
        pick,
        &split.seats,
        host,
        profiles,
        family,
        fallback,
        i,
        name,
    )
}

/// [`pick_line`] with the pad's `family` known (generic over the pad id, for tests).
#[allow(clippy::too_many_arguments)]
fn pick_line_for<Id: Copy + PartialEq>(
    pick: &PadPick<Id>,
    seats: &game::local_seats::Seats<Id>,
    host: &game::profile::Profile,
    profiles: &[Option<game::profile::Profile>; 4],
    family: Option<input::PadFamily>,
    fallback: game::input_icons::Device,
    i: usize,
    name: &str,
) -> Option<(&'static str, String)> {
    if !pick.choice.seats.contains(&i) {
        return None;
    }
    let choice = seat_settings(host, profiles, seats, i).input_icons;
    let device = game::split_ui::seat_device(false, family, fallback);
    let set = game::input_icons::set_for(choice, device);
    Some(game::split_ui::pick_line(
        set,
        pick.choice.seat() == Some(i),
        name,
    ))
}

/// A pad's [`PadPick`] buttons held now.
fn pick_bits(pad: &gilrs::Gamepad<'_>) -> u8 {
    use gilrs::{Axis, Button};
    let x = pad.value(Axis::LeftStickX);
    let mut bits = 0;
    if input::is_down(pad, Button::DPadLeft) || x <= -input::DELIBERATE {
        bits |= PICK_LEFT;
    }
    if input::is_down(pad, Button::DPadRight) || x >= input::DELIBERATE {
        bits |= PICK_RIGHT;
    }
    if input::is_down(pad, Button::South) {
        bits |= PICK_TAKE;
    }
    bits
}

impl SplitState {
    /// The seats as the match left them, for the Players screen (`Seats::party_owners`); a LAN
    /// round also hands back `party`'s seats it left out (refused, or with no profile).
    pub fn party_back(&self, party: &Party) -> Party {
        let mut back = self.seats.party_owners();
        if self.lan {
            for i in 0..input::owners::MAX_LOCAL_PLAYERS {
                back.take_seat_from(party, i);
            }
        }
        back
    }

    /// Carry each player's own state from `old` (a LAN round's line-up changed, issue #194 B20):
    /// a player on the same seat keeps their input, held board, stats pages and menu edges.
    pub fn carry_from(&mut self, mut old: SplitState) {
        for k in 0..self.inputs.len() {
            let seat = self.seats.seat_number(k);
            let Some(j) = (0..old.inputs.len()).find(|&j| old.seats.seat_number(j) == seat) else {
                continue;
            };
            std::mem::swap(&mut self.inputs[k], &mut old.inputs[j]);
            if let (Some(h), Some(o)) = (self.score_holds.get_mut(k), old.score_holds.get(j)) {
                *h = *o;
            }
            if let Some(m) = old.menu_prev.get(j) {
                self.menu_prev[k] = *m;
            }
        }
    }

    /// Every player's pad for the sim, indexed by slot, with player 0's own `pad0` (it went
    /// through the blend's fire-lag stamp and, in a LAN round, the netplay pad) and each
    /// player's viewpoint stamped as the single player's profile stamps theirs.
    pub fn finish_pads(&self, pad0: PadState, walk: &game::walk::WalkSim) -> Vec<PadState> {
        let n = walk.local_count();
        let top = (0..n)
            .map(|i| usize::from(walk.local_slot_of(i)))
            .max()
            .unwrap_or(0);
        let mut out = vec![PadState::default(); top + 1];
        for i in 0..n {
            let pad = if i == 0 {
                pad0
            } else {
                self.pads.get(i).copied().unwrap_or_default()
            };
            let view = self
                .inputs
                .get(i)
                .map_or(Default::default(), |p| p.viewpoint);
            out[usize::from(walk.local_slot_of(i))] = view.stamp(pad);
        }
        out
    }
}

/// The pad the keyboard and mouse fed this frame, which `Kbm::consumed` takes back: the
/// keyboard player's own (`pads` by local player, `pad0` the first player's finished pad);
/// neutral when no seat holds the keyboard.
pub(in crate::windowed) fn keyboard_pad(
    keyboard: Option<usize>,
    pads: &[PadState],
    pad0: PadState,
) -> PadState {
    match keyboard {
        Some(0) => pad0,
        Some(k) => pads.get(k).copied().unwrap_or_default(),
        None => PadState::default(),
    }
}

/// How many people a split battle seats: the Players screen's party (two or more), else the
/// `--local-players` flag, else 0 (one player).
pub(in crate::windowed) fn wanted_players(party: Option<&Party>) -> usize {
    match party.filter(|p| p.count() >= 2) {
        Some(p) => p.count(),
        None => config().map_or(0, |c| c.players),
    }
}

/// The Players screen's seats, by gamepad id.
pub(in crate::windowed) type Party = input::owners::PadOwners<gilrs::GamepadId>;

/// Seat the local players on a freshly built walk and open their spawn screens: the Players
/// screen's `party` when one is given (two or more seated), else the developer flag. `None` when
/// neither asks for split, or no second player could be seated.
///
/// A LAN round (`lan`: each walk local's Players-screen seat, issue #194 B20) seats nobody
/// here: the session gave this machine's further players their slots and the round's bundles
/// seat them (`WalkSim::adopt_local`, `Peer::round_built`). Only the Players screen's party
/// splits a LAN round (the developer flag never does), one view per walk local.
pub(in crate::windowed) fn seat(
    walk: &mut game::walk::WalkSim,
    mission: Option<&game::mission::MissionDef>,
    lan: Option<&[usize]>,
    viewpoint: game::viewpoint::Viewpoint,
    party: Option<&Party>,
) -> Option<SplitState> {
    let party = party.filter(|p| p.count() >= 2);
    let cfg = config();
    if party.is_none() && cfg.is_none() {
        return None;
    }
    if let Some(lan_seats) = lan {
        return seat_lan(walk, lan_seats, viewpoint, party?);
    }
    let wanted = wanted_players(party);
    super::super::battle::seat_local_players(walk, wanted, mission);
    let n = walk.local_count();
    if n < 2 {
        eprintln!(
            "splitscreen: {wanted} players wanted, no second player could be seated on this map; \
             playing one view"
        );
        return None;
    }
    // A local player's own blend is on so its look folds in (it has no previous pose, so only
    // the look preview is drawn; the world blend is the first player's).
    let on = walk.blend.on;
    for i in 1..n {
        walk.with_local(i, |w| w.blend.on = on);
    }
    let seats = match party {
        Some(p) => game::local_seats::Seats::from_owners(p.clone(), n),
        None => game::local_seats::Seats::new(n, cfg.is_some_and(|c| c.keyboard)),
    };
    println!(
        "split: {n} local players{}, keyboard {}",
        if party.is_some() {
            " from the Players screen"
        } else {
            ""
        },
        match seats.keyboard_player() {
            Some(i) => format!("is player {i}"),
            None => "unbound".to_string(),
        }
    );
    Some(SplitState {
        seats,
        inputs: (0..n).map(|_| PlayerInput::new(viewpoint)).collect(),
        pads: Vec::new(),
        looks: Vec::new(),
        presence: game::local_seats::Presence::new(n),
        away: vec![None; n],
        score_holds: vec![Default::default(); n],
        stats: vec![None; n],
        menu_prev: vec![0; n],
        left_out: Vec::new(),
        lan: false,
        picks: Vec::new(),
    })
}

#[path = "split/seating.rs"]
mod seating;
pub(crate) use seating::further_view_models;
use seating::pad_wants_in;
pub(in crate::windowed) use seating::{
    battle_names, controls_for, extra_feeds, keep_viewpoint, keyboard_settings_of, lan_seats_of,
    local_name, note_split_medals, profile_seat, round_seat_numbers, seat_icon_set, seat_lan,
    seat_name, seat_settings, split_cells_for, ExtraRumble, NO_PROFILE_BINDINGS,
};
#[cfg(test)]
pub(in crate::windowed) use seating::{left_out_pads, own_banner, seat_numbers};

/// What a player's cell shows while their controller is gone ([`game::split_ui::lost_notice`]).
pub(in crate::windowed) use game::split_ui::lost_notice;

/// The feed line when a split battle could seat only its first player (integration finding).
pub(in crate::windowed) const SEAT_FAILED: &str =
    "Splitscreen: only one player could be seated on this map";

#[path = "split/app.rs"]
mod app;

#[path = "split/views.rs"]
mod views;
use views::pad_menu_bits;
#[cfg(test)]
pub(in crate::windowed) use views::split_stats_pages;
pub(in crate::windowed) use views::{
    apply_presence, fill_split_stats_pages, frame_pads, free_keyboard_opener,
    lan_free_keyboard_opens, lan_menu_closes, menu_driver, seat_start_edge, set_ctf_viewer,
    stats_pad, FramePads,
};
pub(crate) use views::{render_views, ViewParts};

#[cfg(test)]
#[path = "split/tests.rs"]
mod tests;
