//! Splitscreen seating, per-seat settings, names, rumble and HUD model helpers.

use super::{Party, PlayerInput, SplitState};
use game::split_layout::Cell;

/// [`seat`] for a LAN round (issue #194 B20): the walk's locals are the session's (local 0 this
/// machine's first player, then the further players in their slots' adopt order), and
/// `lan_seats[k]` is walk local `k`'s Players-screen seat. Each local is mapped to its own seat
/// whatever the order, so each view keeps its own pad. The party's other seats (a seat the host
/// refused, or one with no profile) hold nothing here; their pads are kept on `left_out` so they
/// never take a waiting player's seat. `None` with one local.
pub(in crate::windowed) fn seat_lan(
    walk: &mut game::walk::WalkSim,
    lan_seats: &[usize],
    viewpoint: game::viewpoint::Viewpoint,
    party: &Party,
) -> Option<SplitState> {
    let n = walk.local_count();
    if n < 2 || lan_seats.len() != n {
        return None;
    }
    let seats = game::local_seats::Seats::from_seats(party, lan_seats);
    let left_out = left_out_pads(party, lan_seats);
    let on = walk.blend.on;
    for i in 1..n {
        walk.with_local(i, |w| w.blend.on = on);
    }
    println!(
        "split: {n} local players in a LAN round, keyboard {}",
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
        left_out,
        lan: true,
        picks: Vec::new(),
    })
}

/// The pads of the party's seats that are not among `lan_seats` (issue #194 B20): seated on the
/// Players screen, left out of the LAN round.
pub(in crate::windowed) fn left_out_pads<Id: Copy + PartialEq>(
    party: &input::owners::PadOwners<Id>,
    lan_seats: &[usize],
) -> Vec<Id> {
    (0..input::owners::MAX_LOCAL_PLAYERS)
        .filter(|s| party.is_seated(*s) && !lan_seats.contains(s))
        .filter_map(|s| party.pad_of(s).or_else(|| party.lost_pad(s)))
        .collect()
}

/// The cells of `n` local players in a `w` x `h` window under the host profile's Splitscreen
/// options (`split_layout::arranged`), `seat_of` giving each local player's seat number.
pub(in crate::windowed) fn split_cells_for(
    options: &game::profile::SplitscreenSettings,
    n: usize,
    w: u32,
    h: u32,
    seat_of: impl Fn(usize) -> usize,
) -> Vec<Cell> {
    let mut options = *options;
    options.normalize();
    game::split_layout::arranged(n, w, h, options.two_player.layout(), options.cells, seat_of)
}

/// Issue #194 B20: each walk local's Players-screen seat in a LAN round, from the session's
/// locals (local 0 is this machine's first player: the lowest seated seat no further player
/// holds).
pub(in crate::windowed) fn lan_seats_of(
    locals: &[super::lan::LanLocal],
    party: Option<&Party>,
    walk: &game::walk::WalkSim,
) -> Vec<usize> {
    let theirs: Vec<usize> = locals.iter().map(|l| usize::from(l.seat)).collect();
    let first = party
        .and_then(|p| {
            (0..input::owners::MAX_LOCAL_PLAYERS).find(|s| p.is_seated(*s) && !theirs.contains(s))
        })
        .unwrap_or(0);
    (0..walk.local_count())
        .map(|k| match k {
            0 => first,
            _ => {
                let slot = walk.local_slot_of(k);
                locals
                    .iter()
                    .find(|l| l.slot == Some(slot))
                    .map_or(k, |l| usize::from(l.seat))
            }
        })
        .collect()
}

/// Each walk local's seat number for the round's record and career flush: the split state's,
/// else a LAN round's session seats ([`lan_seats_of`]: the further players' lent profiles are
/// their own even with one view), else the local index itself.
pub(in crate::windowed) fn round_seat_numbers(
    split: Option<&SplitState>,
    netplay: Option<&super::lan::NetplaySession>,
    party: Option<&Party>,
    walk: &game::walk::WalkSim,
) -> Vec<usize> {
    match (split, netplay) {
        (None, Some(n)) => lan_seats_of(&n.locals, party, walk),
        _ => seat_numbers(split, walk.local_count()),
    }
}

/// Each of `n` local players' Players-screen seat numbers, snapshotted (the split state may be
/// gone by the time a round is recorded); the local index itself when not split.
pub(in crate::windowed) fn seat_numbers(split: Option<&SplitState>, n: usize) -> Vec<usize> {
    match split {
        Some(s) => (0..n).map(|k| s.seats.seat_number(k)).collect(),
        None => (0..n).collect(),
    }
}

/// The settings local player `i` plays with (issue #194, `SPLITSCREEN.md` 18.1 item 6): their own
/// seat's profile (`App.split_profiles`), else the host's (`App.profile`: the first player, and a
/// seat with no profile, as the developer flag's).
pub(in crate::windowed) fn seat_settings<'a, Id: Copy + PartialEq>(
    host: &'a game::profile::Profile,
    profiles: &'a [Option<game::profile::Profile>; 4],
    seats: &game::local_seats::Seats<Id>,
    i: usize,
) -> &'a game::profile::Settings {
    let seat = profile_seat(seats, i);
    match profiles.get(seat).and_then(Option::as_ref) {
        Some(p) if seat != 0 => &p.settings,
        _ => &host.settings,
    }
}

/// A split player's in-battle view toggle (`v`, the view they now play in), kept in their own
/// profile (`menu_actions::opener_profile`: the host's for the first player, their seat's
/// otherwise) and saved, as the single player's toggle is: the Game Menu's Viewpoint row and
/// their next round then agree with what they see. A seat with no profile keeps it for the
/// round only (its `SplitInput`).
pub(in crate::windowed) fn keep_viewpoint<Id: Copy + PartialEq>(
    host: &mut game::profile::Profile,
    seat_profiles: &mut [Option<game::profile::Profile>; 4],
    seats: &game::local_seats::Seats<Id>,
    i: usize,
    v: game::viewpoint::Viewpoint,
) {
    let Some(p) = super::menu_actions::opener_profile(host, seat_profiles, Some(seats), i) else {
        return;
    };
    if p.settings.viewpoint != v {
        p.settings.viewpoint = v;
        if let Err(e) = p.save() {
            eprintln!("profile autosave failed: {e:#}");
        }
    }
}

/// Issue #194 (B10): the seat whose profile local player `i` keeps their settings in: 0 (the
/// host's, `App.profile`) for the first player whichever Players-screen seat they sit in
/// (`Seats::from_owners` closes up empty seats), else their own seat number.
pub(in crate::windowed) fn profile_seat<Id: Copy + PartialEq>(
    seats: &game::local_seats::Seats<Id>,
    i: usize,
) -> usize {
    match i {
        0 => 0,
        _ => seats.seat_number(i),
    }
}

/// The icon set the Controls editor names Players-screen seat `seat`'s pad buttons in: that
/// player's own icon choice (`input_icons`, a Player-scoped setting) on their own pad's family
/// (`family(i)` for local `i`; `fallback` without a pad). The editor shows pad buttons, so the
/// keyboard player's are named for a pad too. `None` when no local player sits on `seat`.
pub(in crate::windowed) fn seat_icon_set<Id: Copy + PartialEq>(
    host: &game::profile::Profile,
    profiles: &[Option<game::profile::Profile>; 4],
    seats: &game::local_seats::Seats<Id>,
    seat: usize,
    family: impl Fn(usize) -> Option<input::PadFamily>,
    fallback: game::input_icons::Device,
) -> Option<ui::input_icons::IconSet> {
    let i = (0..seats.players()).find(|&i| profile_seat(seats, i) == seat)?;
    let settings = seat_settings(host, profiles, seats, i);
    let device = game::split_ui::seat_device(false, family(i), fallback);
    Some(game::input_icons::set_for(settings.input_icons, device))
}

/// Issue #194 (B10): the Controls editor for the Game Menu's opener `owner` (`None`: not split),
/// on their own profile's layouts and writing back to it ([`profile_seat`]). `None` when the
/// opener's seat has no profile (the developer flag): nothing could keep the edit.
pub(in crate::windowed) fn controls_for(
    host: &game::profile::Profile,
    profiles: &[Option<game::profile::Profile>; 4],
    split: Option<&SplitState>,
    owner: Option<usize>,
    device: ui::menu::SettingsPage,
    context: ui::menu::ControlContext,
) -> Option<super::front::Controls> {
    let Some((s, o)) = split.zip(owner) else {
        return Some(super::front::Controls::new(device, context, &host.settings));
    };
    let seat = profile_seat(&s.seats, o);
    if seat != 0 && profiles.get(seat).and_then(Option::as_ref).is_none() {
        return None;
    }
    let settings = seat_settings(host, profiles, &s.seats, o);
    Some(super::front::Controls::new(device, context, settings).for_seat(seat))
}

/// The line the feed shows when a seat with no profile asks for the Controls editor.
pub(in crate::windowed) const NO_PROFILE_BINDINGS: &str =
    "This player has no profile: their bindings can't be changed";

/// [`App::keyboard_settings`] from the fields it reads, for a caller that holds other fields of
/// the App mutably (the Game Menu's actions, while the walk is borrowed).
pub(in crate::windowed) fn keyboard_settings_of<'a, Id: Copy + PartialEq>(
    host: &'a game::profile::Profile,
    profiles: &'a [Option<game::profile::Profile>; 4],
    seats: Option<&game::local_seats::Seats<Id>>,
) -> &'a game::profile::Settings {
    match seats.and_then(|s| Some((s, s.keyboard_player()?))) {
        Some((s, k)) => seat_settings(host, profiles, s, k),
        None => &host.settings,
    }
}

/// What a player after the first needs to rumble their own pad: the first player's is on the tick
/// hook.
#[derive(Default)]
pub(in crate::windowed) struct ExtraRumble {
    feedback: game::rumble::TickFeedback,
    previous_mount: Option<core::vehicle::Mount>,
    effect: Option<gilrs::ff::Effect>,
}

impl ExtraRumble {
    /// One stepped tick of local player `k`: a pulse for their unit goes to their pad (`ids[k]`),
    /// with the hook's strength and fire setting.
    /// `rumble` is that player's own (strength, on fire) from their seat's profile.
    pub fn tick(
        &mut self,
        walk: &game::walk::WalkSim,
        k: usize,
        hook: &mut super::tick_hook::TickHook<'_>,
        ids: &[Option<gilrs::GamepadId>],
        rumble: (f32, bool),
    ) {
        let unit = walk.local_unit(k);
        let (strength, on_fire) = rumble;
        if strength > 0.0 {
            let pulse = self
                .feedback
                .pulse(&walk.sim, unit, self.previous_mount, on_fire);
            if let (Some(pulse), Some(Some(id)), Some(g)) =
                (pulse, ids.get(k), hook.gilrs.as_deref_mut())
            {
                self.effect = input::rumble(g, *id, pulse, strength);
            }
        }
        self.previous_mount = walk.sim.unit(unit).and_then(|u| u.mount);
    }
}

/// One message feed for each of `players` after the first ([`wanted_players`]). Each is ticked
/// for its player's unit so their view shows their own messages; none of them is ever passed to
/// the scoring paths (`netplay::score`, `heroes::tick`): the round's one feed scores.
pub(in crate::windowed) fn extra_feeds(
    assets_dir: &std::path::Path,
    source_game: &str,
    walk: &game::walk::WalkSim,
    players: usize,
) -> Vec<game::event_feed::EventFeed> {
    (1..players)
        .map(|_| game::event_feed::EventFeed::for_walk(assets_dir, source_game, walk))
        .collect()
}

/// A seated player's name by Players screen seat number `i`, wherever it shows in battle: the
/// kill feed, awards, name tags, stats pages and the lost-controller notice (through
/// `App.names`, [`battle_names`]). Seat 0 plays on the host's profile (`host`), seats 1-3 on
/// their own seat profile (`App.split_profiles`, issue #194 B4), each filtered as a single
/// player's name is (`single_player_name`); a seat with no profile, or a name the filter
/// refuses, is "Player N".
pub(in crate::windowed) fn seat_name(
    i: usize,
    host: &str,
    profiles: &[Option<game::profile::Profile>; 4],
) -> String {
    let name = match i {
        0 => Some(host),
        _ => profiles
            .get(i)
            .and_then(Option::as_ref)
            .map(|p| p.name.as_str()),
    };
    name.and_then(|n| super::single_player_name(false, n))
        .unwrap_or_else(|| format!("Player {}", i + 1))
}

/// Each of a split battle's local players named by its Players screen seat ([`seat_name`] of
/// [`game::local_seats::Seats::seat_number`]), keyed by that player's sim slot (`slots[k]`,
/// `WalkSim::local_slot_of(k)`), for `App.names`: a battle that closed a free seat between its
/// players still calls each of them by their own profile, or by the number they had on the
/// Players screen.
pub(in crate::windowed) fn battle_names<Id: Copy + PartialEq>(
    seats: &game::local_seats::Seats<Id>,
    slots: &[u8],
    host: &str,
    profiles: &[Option<game::profile::Profile>; 4],
) -> Vec<(u8, String)> {
    slots
        .iter()
        .take(input::owners::MAX_LOCAL_PLAYERS)
        .enumerate()
        .map(|(k, &slot)| (slot, local_name(seats, k, host, profiles)))
        .collect()
}

/// Local player `k`'s battle name ([`battle_names`]): their seat's [`seat_name`], except that
/// local player 0 always plays on the host's profile (its settings and career, as
/// [`seat_settings`]), so on a seat other than P1 it is "Player N" by seat number rather than
/// that seat's profile name.
pub(in crate::windowed) fn local_name<Id: Copy + PartialEq>(
    seats: &game::local_seats::Seats<Id>,
    k: usize,
    host: &str,
    profiles: &[Option<game::profile::Profile>; 4],
) -> String {
    match seats.seat_number(k) {
        seat if k == 0 && seat != 0 => format!("Player {}", seat + 1),
        seat => seat_name(seat, host, profiles),
    }
}

/// The second pass of one stepped split tick (issue #194 B4): every view notes its medal lines
/// once every local player's points are scored for the tick (the first's in `heroes::tick`,
/// the others' after their feed's tick), so a medal a later player earned this tick reaches the
/// earlier views too before the frame's next `TickState` takes the new counts as seen. `feed`
/// and `seen0` are the first player's; `feeds[k - 1]` and `views_seen[k - 1]` player `k`'s. A
/// suspended player's feed is skipped, as its tick is. Noting twice never repeats a line.
pub(in crate::windowed) fn note_split_medals(
    walk: &game::walk::WalkSim,
    feed: &mut game::event_feed::EventFeed,
    seen0: &mut std::collections::BTreeMap<u8, core::sim::MedalCounts>,
    feeds: &mut [game::event_feed::EventFeed],
    views_seen: &mut [std::collections::BTreeMap<u8, core::sim::MedalCounts>],
) {
    feed.note_medals(&walk.sim, walk.player, walk.local_slot, seen0);
    for k in 1..walk.local_count() {
        if walk.is_suspended(k) {
            continue;
        }
        if let (Some(f), Some(seen)) = (feeds.get_mut(k - 1), views_seen.get_mut(k - 1)) {
            f.note_medals(&walk.sim, walk.local_unit(k), walk.local_slot_of(k), seen);
        }
    }
}

/// Issue #194 (B9, B21): the HUD model of each view after the first, in local order from 1, and
/// whether that view's spawn screens are up: each built under `with_local(i)` from that player's
/// own feed (`feeds[i - 1]`), with their own side's banner and their own stats pages (`stats[i]`)
/// at the round's end. An away view (`away[i]`, or a missing feed) gets `None`: its handle may
/// name a bot's unit. Every kind of round builds them the same way, a space round included.
pub(crate) fn further_view_models(
    walk: &mut game::walk::WalkSim,
    feeds: &mut [game::event_feed::EventFeed],
    away: &[bool],
    aspect: f32,
    stats: &[Option<ui::stats::StatsScreens>],
) -> Vec<(Option<ui::hud::HudModel>, bool)> {
    (1..away.len())
        .map(|i| match feeds.get_mut(i - 1) {
            Some(feed) if !away[i] => walk.with_local(i, |w| {
                let mut model = super::hud_model(w, feed, aspect);
                // Their own stats pages, not the first player's.
                if let Some(end) = model.round_end.as_mut() {
                    // Their own side's banner (B22).
                    own_banner(w, end);
                    end.stats = stats.get(i).cloned().flatten();
                }
                (Some(model), super::spawn_screen_up(w))
            }),
            _ => (None, false),
        })
        .collect()
}

/// A further view's round-end banner for its own side (issue #194 B22): the walk's round end is
/// shared and its result the first player's (`WalkSim::follow_round_end`), so view `w` (inside
/// `with_local`) takes VICTORY or DEFEAT from its own player's side. The round-end music and
/// announcer stay the first player's: the speakers are shared.
pub(in crate::windowed) fn own_banner(w: &game::walk::WalkSim, end: &mut ui::hud::RoundEndModel) {
    if let Some(outcome) = w.sim.outcome {
        end.result = game::round_end::result_for(outcome, w.viewer_team()).banner();
    }
}

/// A pad that is being used on purpose: a button down, or a stick or trigger well past rest.
pub(super) fn pad_wants_in(pad: &gilrs::Gamepad<'_>) -> bool {
    use gilrs::{Axis, Button};
    const BUTTONS: [Button; 12] = [
        Button::South,
        Button::East,
        Button::North,
        Button::West,
        Button::Start,
        Button::Select,
        Button::LeftTrigger,
        Button::RightTrigger,
        Button::DPadUp,
        Button::DPadDown,
        Button::DPadLeft,
        Button::DPadRight,
    ];
    const AXES: [Axis; 4] = [
        Axis::LeftStickX,
        Axis::LeftStickY,
        Axis::RightStickX,
        Axis::RightStickY,
    ];
    BUTTONS.iter().any(|b| input::is_down(pad, *b))
        || AXES
            .iter()
            .any(|a| pad.value(*a).abs() >= input::DELIBERATE)
        || [Button::LeftTrigger2, Button::RightTrigger2]
            .iter()
            .any(|b| input::is_down(pad, *b))
}
