//! Which gamepad drives which local player in splitscreen (issue #194,
//! `analysis/plan/SPLITSCREEN.md` section 4). The Players screen seats people in the order they
//! join ([`Party`]) and keeps their numbers while they stay seated; a match starts from those
//! seats with the holes closed ([`Seats::from_owners`]) and hands the same numbers back after
//! it. The debug flag
//! `--local-players` starts from empty seats that pads fill in the order they send input.
//!
//! A thin rule over [`input::owners::PadOwners`]: a fixed number of players, an optional
//! keyboard-and-mouse player who always holds seat 0, a pad that moves while a seat is free
//! takes the lowest free seat, a pad that is already seated never moves, and a pad that comes
//! back after an unplug returns to the seat that waits for it. Generic over the pad id so it
//! tests without hardware.

use crate::profile::{Profile, Store, NAME_LIMIT};
use core::fmath::FloatExt;
use input::owners::PadOwners;
use ui::shell_feel::MenuSound;
use ui::shell_ps2::profiles::{Page, Picker, Target};

/// The seats of one debug splitscreen match.
#[derive(Debug, Clone)]
pub struct Seats<Id> {
    /// By local player: contiguous, 0..count.
    owners: PadOwners<Id>,
    players: usize,
    /// Each local player's seat number on the Players screen (identity without a party).
    seat_numbers: Vec<usize>,
}

impl<Id: Copy + PartialEq> Seats<Id> {
    /// `players` seats (clamped to 2..=4). With `keyboard`, seat 0 is the keyboard-and-mouse
    /// player and pads fill seats 1 up; without, the keyboard drives no player.
    pub fn new(players: usize, keyboard: bool) -> Self {
        let mut owners = PadOwners::default();
        if keyboard {
            owners.join_keyboard();
        }
        Seats {
            owners,
            players: players.clamp(2, input::owners::MAX_LOCAL_PLAYERS),
            seat_numbers: (0..input::owners::MAX_LOCAL_PLAYERS).collect(),
        }
    }

    /// The seats the Players screen filled (`Party`): the same people in the same order, with
    /// any free seat between them closed up, so local player 0 is the lowest seat number, 1 the
    /// next, and so on, and the battle's views run in the screen's order. `players` is the
    /// walk's local count (clamped to 2..=4).
    pub fn from_owners(owners: PadOwners<Id>, players: usize) -> Self {
        let (owners, seat_numbers) = owners.packed();
        Seats {
            owners,
            players: players.clamp(2, input::owners::MAX_LOCAL_PLAYERS),
            seat_numbers,
        }
    }

    /// [`Seats::from_owners`] with each local player's seat given (`order[k]` is local `k`'s
    /// seat number): a LAN round's locals follow the session's slots, not the screen's order
    /// (issue #194 B20).
    pub fn from_seats(owners: &PadOwners<Id>, order: &[usize]) -> Self {
        Seats {
            owners: owners.picked(order),
            players: order.len().clamp(2, input::owners::MAX_LOCAL_PLAYERS),
            seat_numbers: order.to_vec(),
        }
    }

    /// Who holds what now, by seat number, to hand back to the Players screen after the match:
    /// every player returns to the seat number they came with (a pad that came back under a
    /// new id keeps its seat for the next round).
    pub fn party_owners(&self) -> PadOwners<Id> {
        self.owners.unpacked(&self.seat_numbers)
    }

    /// Local player `i`'s seat number on the Players screen (0 is P1).
    pub fn seat_number(&self, i: usize) -> usize {
        self.seat_numbers.get(i).copied().unwrap_or(i)
    }

    /// The number of players in the match.
    pub fn players(&self) -> usize {
        self.players
    }

    /// A pad sent deliberate input. Returns the player it drives: the one it already drives, the
    /// waiting seat it reclaims, or a newly seated player; `None` when every seat is taken.
    pub fn offer(&mut self, pad: Id) -> Option<usize> {
        self.offer_with(pad, |_| false)
    }

    /// [`Seats::offer`] in battle: a pad that is not a waiting seat's own lost pad reclaims only a
    /// waiting seat whose lost pad is not back (`back(id)`: that pad is connected again). A
    /// player whose own controller is plugged back in keeps their cell for it, and no other pad
    /// takes their profile meanwhile. Two pads that both come back under new ids still go to the
    /// lowest waiting seats in turn: nothing tells them apart.
    pub fn offer_with(&mut self, pad: Id, back: impl Fn(Id) -> bool) -> Option<usize> {
        if let Some(i) = self.owners.player_of(pad) {
            return Some(i);
        }
        let owners = &self.owners;
        // A seat's old id that another player holds now (an identical pad came back on it and
        // was picked for them) is not that seat's pad being back.
        let open: Vec<bool> = (0..input::owners::MAX_LOCAL_PLAYERS)
            .map(|i| {
                owners
                    .lost_pad(i)
                    .is_none_or(|old| owners.player_of(old).is_some() || !back(old))
            })
            .collect();
        if let Some(i) = self.owners.reclaim_where(pad, |i| open[i]) {
            return Some(i);
        }
        if self.owners.count() >= self.players {
            return None;
        }
        self.owners.join_pad(pad)
    }

    /// [`Seats::offer_with`] that will not guess between identical pads (issue #194): when two or
    /// more waiting players lost a pad `alike` this one (the same model,
    /// [`PadOwners::alike_waiting`]), its id may be another of them's old id, so it is seated
    /// nowhere and the waiting players are offered as a [`SeatChoice`] for its holder to pick
    /// from. Otherwise as [`Seats::offer_with`]: a pad of a model only one waiting player lost
    /// still goes back to them by itself.
    pub fn offer_alike(
        &mut self,
        pad: Id,
        back: impl Fn(Id) -> bool,
        alike: impl Fn(Id) -> bool,
    ) -> Option<Offered<Id>> {
        if let Some(i) = self.owners.player_of(pad) {
            return Some(Offered::Seat(i));
        }
        let seats = self.owners.alike_waiting(alike);
        if seats.len() >= 2 {
            return Some(Offered::Choose(SeatChoice { pad, seats, at: 0 }));
        }
        self.offer_with(pad, back).map(Offered::Seat)
    }

    /// The pick of an open [`SeatChoice`]: its pad takes the waiting seat it shows. `None` when
    /// that seat no longer waits or the pad is already someone's.
    pub fn take_choice(&mut self, choice: &SeatChoice<Id>) -> Option<usize> {
        let i = choice.seat()?;
        self.owners.reclaim_seat(choice.pad, i).then_some(i)
    }

    /// The seats an open choice still offers: those of its seats that still wait (a seat another
    /// pad has taken meanwhile drops out).
    pub fn still_waiting(&self, choice: &mut SeatChoice<Id>) {
        let keep: Vec<usize> = choice
            .seats
            .iter()
            .copied()
            .filter(|&i| self.owners.is_lost(i))
            .collect();
        if keep != choice.seats {
            let shown = choice.seat();
            choice.seats = keep;
            choice.at = shown
                .and_then(|i| choice.seats.iter().position(|&j| j == i))
                .unwrap_or(0);
        }
    }

    /// A seated pad is gone: its player keeps the seat and drives nothing until a pad is offered.
    pub fn gone(&mut self, pad: Id) -> Option<usize> {
        self.owners.disconnected(pad)
    }

    /// The player a pad drives.
    pub fn player_of(&self, pad: Id) -> Option<usize> {
        self.owners.route(pad)
    }

    /// The pad player `i` holds.
    pub fn pad_of(&self, i: usize) -> Option<Id> {
        self.owners.pad_of(i)
    }

    /// The keyboard-and-mouse player.
    pub fn keyboard_player(&self) -> Option<usize> {
        self.owners.keyboard_player()
    }

    /// Player `i` has something to play with: a pad or the keyboard and mouse.
    pub fn has_controller(&self, i: usize) -> bool {
        self.keyboard_player() == Some(i) || self.pad_of(i).is_some()
    }

    /// Player `i` still waits for a controller (never joined, or lost their pad): their pad is
    /// neutral and their view is the "waiting for controller" state.
    pub fn is_waiting(&self, i: usize) -> bool {
        i < self.players && !self.has_controller(i)
    }

    /// Did player `i` lose a pad they had (as opposed to never having had one)? The keyboard
    /// player is never lost.
    pub fn is_lost(&self, i: usize) -> bool {
        self.owners.is_lost(i)
    }
}

/// What a pad offered in battle gets ([`Seats::offer_alike`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offered<Id> {
    /// The player it drives now.
    Seat(usize),
    /// It could be any of several waiting players: its holder picks.
    Choose(SeatChoice<Id>),
}

/// A returning pad that could be any of several waiting players (identical models, issue #194):
/// the waiting cells say whose seat it would take, the pad's d-pad moves that between them and
/// its A takes it ([`Seats::take_choice`]). Nothing is seated until then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatChoice<Id> {
    /// The pad that pressed.
    pub pad: Id,
    /// The waiting local players it could be, lowest first.
    pub seats: Vec<usize>,
    /// Which of them it would take now.
    pub at: usize,
}

impl<Id> SeatChoice<Id> {
    /// The local player the pad would take now.
    pub fn seat(&self) -> Option<usize> {
        self.seats.get(self.at).copied()
    }

    /// The d-pad moved the pick one waiting player on (`step` +1) or back (-1), round the ends.
    pub fn step(&mut self, step: i32) {
        let n = self.seats.len() as i32;
        if n > 0 {
            self.at = (self.at as i32 + step).rem_euclid(n) as usize;
        }
    }
}

/// Issue #194 B20 (B17's game side): a LAN round's pad losses and returns go to the session
/// only, never to the walk: each local whose seat has lost its pad is away
/// ([`crate::netplay::Peer::set_local_away`]: the host takes the slot out with a `RemoveHuman`
/// and a bot plays on), and one whose pad is back returns (an `AddHuman` that seats it on its
/// old side with its round career, `netplay::TEAM_KEPT`). The bundles then change the walk on
/// every machine alike; nothing here suspends, resumes or installs a profile. `slots[k]` is walk
/// local `k`'s slot. Asked every frame (only a change is sent), so a new link (a new peer, none
/// away) is told again of every pad still missing. Returns the players whose pad came back.
pub fn lan_presence<Id: Copy + PartialEq, L: crate::netplay::Link>(
    seats: &Seats<Id>,
    slots: &[u8],
    peer: &mut crate::netplay::Peer,
    link: &mut L,
) -> Vec<usize> {
    let mut back = Vec::new();
    for (k, slot) in slots.iter().enumerate() {
        let Some(j) = (0..peer.local_count()).find(|&j| peer.local_slot_of(j) == Some(*slot))
        else {
            continue;
        };
        let away = seats.is_lost(k);
        let was = peer.local_away(j);
        if was != away {
            peer.set_local_away(link, j, away);
            println!(
                "split: player {k} {} (LAN slot {slot})",
                if away { "is away" } else { "is back" }
            );
            if !away {
                back.push(k);
            }
        }
    }
    back
}

/// Issue #194 B20: the pads a LAN round's frame submits, one per local player of the session in
/// its own order (`Peer::local_slot_of`), from this frame's finished pads by slot
/// (the window's `SplitState::finish_pads`: each player's own viewpoint stamped, the first player's own pad
/// already neutral under the Game Menu and carrying its Respawn, `NetplaySession::frame_pad`).
/// A further player's Game Menu Respawn is taken from the walk
/// ([`crate::walk::WalkSim::take_respawn_of`], which a LAN round never applies itself) and goes
/// in their pad, so every machine sees it through the bundles. Tracked inputs never go out.
pub fn lan_pads(
    peer: &crate::netplay::Peer,
    walk: &mut crate::walk::WalkSim,
    by_slot: &[core::sim::PadState],
) -> Vec<core::sim::PadState> {
    (0..peer.local_count())
        .map(|j| {
            let Some(slot) = peer.local_slot_of(j) else {
                return core::sim::PadState::default();
            };
            let mut pad = by_slot.get(usize::from(slot)).copied().unwrap_or_default();
            let k = (1..walk.local_count()).find(|&k| walk.local_slot_of(k) == slot);
            if k.is_some_and(|k| walk.take_respawn_of(k)) {
                pad.buttons |= core::sim::buttons::RESPAWN;
            }
            net::bundle::strip_tracked_inputs(pad)
        })
        .collect()
}

/// One pad's fresh presses on the Players screen this frame (the arms with their hold repeat).
/// The keyboard's are the same shape: Enter is `join`, Esc `back`, Space `start`, the arrows the
/// arms and Page Up / Page Down L1 / R1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PartyPress {
    /// A / Cross (South): join; confirm inside a picker; Continue on a Ready card.
    pub join: bool,
    /// Start: join; Accept on the name keyboard; else Continue.
    pub start: bool,
    /// B / Circle (East) only: back (`SPLITSCREEN.md` 18.1 item 1).
    pub back: bool,
    /// X / Square (West): a Ready card's picker again; Backspace on the name keyboard.
    pub west: bool,
    /// Y / Triangle (North): the name keyboard's symbols page. Never Back here.
    pub north: bool,
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub l1: bool,
    pub r1: bool,
    /// L2 / R2 (the keyboard's Minus / Equal): Galactic Conquest's map zoom.
    pub l2: bool,
    pub r2: bool,
    /// Select (Share, Create, View, Back) held for [`REMOVE_HOLD`] on a pad, or Tab on the
    /// keyboard: empty the lowest guest seat whose pad is gone ([`Party::step`]). Sent once per
    /// hold.
    pub remove: bool,
    /// Select tapped: Galactic Conquest's Help.
    pub select: bool,
}

/// How long Select (or Tab) is held to empty a lost seat: long enough never to happen by
/// accident (OURS; replace: a measured hold from playtests).
pub const REMOVE_HOLD: f32 = 1.0;

/// One button's hold toward [`PartyPress::remove`]: it fires once when the button has been down
/// [`REMOVE_HOLD`] seconds, and again only after it is let go and held anew.
#[derive(Debug, Clone, Copy, Default)]
pub struct RemoveHold {
    held: f32,
    sent: bool,
}

impl RemoveHold {
    /// This frame: is the button `down`, `dt` seconds since the last? `true` on the frame the
    /// hold completes.
    pub fn step(&mut self, down: bool, dt: f32) -> bool {
        if !down {
            *self = RemoveHold::default();
            return false;
        }
        self.held += dt.fmax(0.0);
        if self.sent || self.held < REMOVE_HOLD {
            return false;
        }
        self.sent = true;
        true
    }

    /// How far the hold is, 0..1 (a prompt may fill as it goes).
    pub fn progress(&self) -> f32 {
        (self.held / REMOVE_HOLD).clamp(0.0, 1.0)
    }
}

/// One seat's profile on the Players screen (`SPLITSCREEN.md` 18.1 item 1), by seat number.
#[derive(Debug, Default)]
#[allow(clippy::large_enum_variant, reason = "one per seat, at most four")]
pub enum SeatProfile {
    /// Nobody sits here.
    #[default]
    Open,
    /// Seated and choosing in the seat's own picker.
    Picking(Picker),
    /// Seat 0 plays on the current profile (`App.profile`); no copy is kept here.
    Host,
    /// Seats 1-3: the one live copy of the seat's profile.
    Ready(Profile),
    /// The Ready profile is in the battle (`App.split_profiles`), moved out with
    /// [`Party::lend`]; it holds its id meanwhile (greying, refusals and Continue treat it as
    /// Ready). `None` for a profile with no catalog slot.
    Lent(Option<u64>),
}

impl SeatProfile {
    /// Ready, the host's, or lent to a battle.
    pub fn is_ready(&self) -> bool {
        matches!(
            self,
            SeatProfile::Host | SeatProfile::Ready(_) | SeatProfile::Lent(_)
        )
    }

    pub fn picker(&self) -> Option<&Picker> {
        match self {
            SeatProfile::Picking(p) => Some(p),
            _ => None,
        }
    }
}

/// Everything the Players screen hears in one frame.
#[derive(Clone, Debug)]
pub struct PartyFrame<Id> {
    /// The usable pads connected now.
    pub connected: Vec<Id>,
    /// Each pad's fresh presses, in any order.
    pub pads: Vec<(Id, PartyPress)>,
    /// The keyboard's: Enter joins the keyboard and mouse as a pad's A does (the lowest free
    /// seat), then acts for the keyboard seat only.
    pub keyboard: PartyPress,
    /// Letters typed and Backspaces on the keyboard this frame: only the keyboard seat's name
    /// keyboard hears them.
    pub typed: String,
    pub backspaces: usize,
    /// A click on a live Continue.
    pub click_continue: bool,
    /// The pointer over a seat's picker: (seat, target, clicked). Only the keyboard seat's
    /// picker hears it.
    pub pointer: Option<(usize, Target, bool)>,
    /// The mouse wheel: it scrolls the keyboard seat's profile list only.
    pub wheel: f32,
    /// Each known pad's model (connected, and every waiting seat's lost pad): two pads of one
    /// model cannot be told apart once they drop, so a returning one that two waiting seats'
    /// lost pads share is not trusted to be either's (issue #194, [`PadOwners::alike_waiting`]).
    pub models: Vec<(Id, [u8; 16])>,
}

impl<Id> Default for PartyFrame<Id> {
    fn default() -> Self {
        PartyFrame {
            connected: Vec::new(),
            pads: Vec::new(),
            keyboard: PartyPress::default(),
            typed: String::new(),
            backspaces: 0,
            click_continue: false,
            pointer: None,
            wheel: 0.0,
            models: Vec::new(),
        }
    }
}

/// What the seats' pickers read from the window.
#[derive(Clone, Copy)]
pub struct PartyEnv<'a> {
    /// The profile catalog; `None` (a dev profile file) seats P2-P4 on unsaved "Player N"
    /// profiles at once.
    pub store: Option<&'a Store>,
    /// The current profile's id: seat 0's (the host's).
    pub host_id: Option<u64>,
    /// The host's difficulty: a profile made in a seat's picker takes it (no Difficulty page).
    pub difficulty: core::skill::Difficulty,
}

/// What the Players screen does after a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartyStep {
    Stay,
    /// Back with nobody seated, or P1 (or the free keyboard's Esc) backing the whole screen
    /// out, every seat emptied: the main menu.
    Leave,
    /// Two or more are seated, every one Ready, and someone asked to go on: the mode list.
    Continue,
}

/// A frame's result: the step, the menu cues to play, and seat 0's new profile.
#[derive(Debug)]
pub struct PartyOutcome {
    pub step: PartyStep,
    pub cues: Vec<MenuSound>,
    /// Seat 0 picked or made a profile: it becomes the current profile
    /// (`App::apply_host_profile`), and the Players screen stays.
    pub host: Option<Profile>,
}

/// The message a seat's picker shows on a profile another seat holds.
pub const TAKEN: &str = "Another player has this profile";

/// The Players screen's rule over [`PadOwners`] and the seats' profiles (issue #194,
/// `analysis/plan/SPLITSCREEN.md` sections 3, 15 and 18.1 item 1). Kept for the whole session,
/// so the same people come back to the same seats after every round. A seated player's number
/// never changes while they stay seated: nobody else leaving moves them.
///
/// - An unseated pad's A or Start reclaims the seat it lost (or the lowest waiting seat, see
///   [`PadOwners::reclaim`]), else takes the lowest free seat. Joining never moves anyone. P1
///   (seat 0) is the host and plays on the current profile; P2-P4 open their own picker. A
///   different pad that reclaims a lost seat reopens that seat's picker, so nobody plays on
///   another person's profile; the same pad gets the seat back as it was.
/// - A seated pad that is unplugged keeps its seat and its pick and waits for a pad.
/// - Each seat hears only its own pad (the keyboard seat: the keys, typing and the pointer).
/// - B: on the name keyboard, the picker's list; on a Ready card, the picker; on the list,
///   that seat (the presser's) empties. Seat 0 cannot empty while another seat is seated (the
///   host rule): its B there is refused. B on the host card alone empties seat 0. An unseated
///   pad's B, or an unbound Esc, leaves only when nobody is seated.
/// - Select held ([`REMOVE_HOLD`]) on any seated pad, or Tab on the keyboard: the lowest guest
///   seat whose pad is gone empties ([`Party::removable`]), so the others can go on without a
///   controller that is not coming back. Only that seat changes.
/// - Start from anyone seated, A on a Ready card, Enter on the keyboard seat's Ready card or a
///   click on Continue, with two or more seated and every one Ready: continue.
#[derive(Debug)]
pub struct Party<Id> {
    owners: PadOwners<Id>,
    profiles: [SeatProfile; input::owners::MAX_LOCAL_PLAYERS],
    /// Waiting seats whose returning pad can't be told apart (issue #194): two or more of them
    /// lost identical pads and one of those came back ([`Party::join_pad_alike`]). Whichever pad
    /// takes such a seat later asks for its profile too, even once only one of them waits, and
    /// meanwhile the seat's pick is no one's to grey out. Cleared when the seat is taken or
    /// emptied.
    unsure: [bool; input::owners::MAX_LOCAL_PLAYERS],
}

impl<Id> Default for Party<Id> {
    fn default() -> Self {
        Party {
            owners: PadOwners::default(),
            profiles: Default::default(),
            unsure: [false; input::owners::MAX_LOCAL_PLAYERS],
        }
    }
}

/// What a seat's picker asks of its seat after a frame.
#[derive(Debug, PartialEq)]
enum PickAct {
    Stay,
    /// B on the list: empty the seat.
    Back,
    /// Start outside the name keyboard: go on (refused while anyone picks).
    Continue,
    Chosen(u64),
    Create(String),
}

impl<Id: Copy + PartialEq> Party<Id> {
    pub fn owners(&self) -> &PadOwners<Id> {
        &self.owners
    }

    /// The seats as a match left them (a reclaimed pad's new id). The seats' profiles follow
    /// on the next [`Party::step`].
    pub fn set_owners(&mut self, owners: PadOwners<Id>) {
        self.owners = owners;
        self.unsure = [false; input::owners::MAX_LOCAL_PLAYERS];
    }

    /// Does waiting seat `i` ask whoever takes it for their profile, as its returning pad
    /// can't be told from another seat's ([`Party::join_pad_alike`])?
    #[cfg(test)]
    pub fn is_unsure(&self, i: usize) -> bool {
        self.unsure.get(i).copied().unwrap_or(false)
    }

    pub fn count(&self) -> usize {
        self.owners.count()
    }

    /// Seat `i`'s profile.
    pub fn profile(&self, i: usize) -> &SeatProfile {
        &self.profiles[i.min(input::owners::MAX_LOCAL_PLAYERS - 1)]
    }

    /// Two or more are seated and every seated player is Ready (the original's rule), and no
    /// two seats are Ready on one profile (a waiting seat whose pick was freed while its pad
    /// could not be told apart, `Party::is_unsure`, and another seat took that profile).
    pub fn can_start(&self) -> bool {
        self.owners.count() >= 2
            && self.twice().is_empty()
            && (0..input::owners::MAX_LOCAL_PLAYERS)
                .filter(|&i| self.owners.is_seated(i))
                .all(|i| self.profiles[i].is_ready())
    }

    /// The seated seats Ready on a profile a lower seated seat is Ready on too ([`can_start`]'s
    /// refusal): the later of each pair, so its card can say so and its player changes profile.
    ///
    /// [`can_start`]: Party::can_start
    pub fn twice(&self) -> Vec<usize> {
        let id = |i: usize| match &self.profiles[i] {
            SeatProfile::Ready(p) if self.owners.is_seated(i) => p.id(),
            _ => None,
        };
        (0..input::owners::MAX_LOCAL_PLAYERS)
            .filter(|&i| id(i).is_some_and(|me| (0..i).any(|j| id(j) == Some(me))))
            .collect()
    }

    /// Is seated seat `i` Ready on a profile another seated seat is Ready on too? Every such
    /// card says so (one of them must change profile before Continue).
    pub fn shares_profile(&self, i: usize) -> bool {
        let id = |j: usize| match &self.profiles[j] {
            SeatProfile::Ready(p) if self.owners.is_seated(j) => p.id(),
            _ => None,
        };
        id(i).is_some_and(|me| {
            (0..input::owners::MAX_LOCAL_PLAYERS).any(|j| j != i && id(j) == Some(me))
        })
    }

    /// Can a deliberate hold ([`PartyPress::remove`]) empty lost seat `i`? Any guest seat whose
    /// pad is gone; never seat 0, the host, while anyone else sits (the host rule: seat 0 is
    /// never a hole while others are seated). Another pad's A or Start still takes seat 0.
    pub fn removable(&self, i: usize) -> bool {
        i != 0 && self.owners.is_lost(i)
    }

    /// A hold from seat `by` (`None`: the free keyboard) empties the lowest removable seat that
    /// is not its own. Only that seat changes; nobody is renumbered.
    fn remove_lost(&mut self, by: Option<usize>, out: &mut PartyOutcome) {
        let Some(i) =
            (0..input::owners::MAX_LOCAL_PLAYERS).find(|&i| Some(i) != by && self.removable(i))
        else {
            return;
        };
        self.unseat(i);
        out.cues.push(MenuSound::Exit);
    }

    /// The ids seats other than `seat` hold: their Ready and lent profiles, and the current
    /// profile's `host_id` while seat 0 is seated (as the host or choosing). A waiting seat
    /// that will ask for its profile again (`Party::is_unsure`) holds no guest pick: its
    /// player may be the one choosing now.
    pub fn held_ids(&self, seat: usize, host_id: Option<u64>) -> Vec<u64> {
        (0..input::owners::MAX_LOCAL_PLAYERS)
            .filter(|&j| j != seat)
            .filter(|&j| j == 0 || !self.unsure[j])
            .filter_map(|j| match &self.profiles[j] {
                SeatProfile::Ready(p) => p.id(),
                SeatProfile::Lent(id) => *id,
                SeatProfile::Host | SeatProfile::Picking(_) if j == 0 => host_id,
                _ => None,
            })
            .collect()
    }

    /// The ids P2-P4 hold: the title picker greys them and refuses Select and Delete on them.
    pub fn guest_ids(&self) -> Vec<u64> {
        self.held_ids(0, None)
    }

    /// The keyboard seat is on its name keyboard: typed letters go there.
    pub fn keyboard_typing(&self) -> bool {
        self.owners.keyboard_player().is_some_and(|i| {
            matches!(
                &self.profiles[i],
                SeatProfile::Picking(p) if matches!(p.page, Page::Name { .. })
            )
        })
    }

    /// A launch moves seat `seat`'s Ready profile out (never a copy): the seat holds its id
    /// as lent until [`Party::give_back`]. Seat 0 lends nothing (the host's is `App.profile`).
    pub fn lend(&mut self, seat: usize) -> Option<Profile> {
        if seat == 0 || seat >= input::owners::MAX_LOCAL_PLAYERS {
            return None;
        }
        match std::mem::take(&mut self.profiles[seat]) {
            SeatProfile::Ready(p) => {
                self.profiles[seat] = SeatProfile::Lent(p.id());
                Some(p)
            }
            other => {
                self.profiles[seat] = other;
                None
            }
        }
    }

    /// The battle is over: a lent seat's profile comes back as it was left.
    pub fn give_back(&mut self, seat: usize, profile: Profile) {
        if let Some(sp) = self.profiles.get_mut(seat) {
            if matches!(sp, SeatProfile::Lent(_)) {
                *sp = SeatProfile::Ready(profile);
            }
        }
    }

    /// A seat that has just been taken: the host's on seat 0, a picker elsewhere.
    fn fresh(&self, seat: usize, env: &PartyEnv<'_>) -> SeatProfile {
        if seat == 0 {
            return SeatProfile::Host;
        }
        match env.store {
            Some(_) => SeatProfile::Picking(self.picker(seat, env, None)),
            None => {
                let mut guest = Profile::default().into_seat();
                guest.name = format!("Player {}", seat + 1);
                SeatProfile::Ready(guest)
            }
        }
    }

    /// Seat `seat`'s picker over the catalog, on `focus` when listed.
    fn picker(&self, seat: usize, env: &PartyEnv<'_>, focus: Option<u64>) -> Picker {
        let mut pick = match env.store.map(|s| s.list()) {
            Some(Ok(list)) => Picker::new(list.names, None),
            Some(Err(error)) => {
                eprintln!("profiles: {error:#}");
                let mut p = Picker::new(Vec::new(), None);
                p.message = Some("Could not read profiles".into());
                p
            }
            None => Picker::new(Vec::new(), None),
        };
        pick.seat = true;
        pick.focus_id(focus);
        pick.taken = self.held_ids(seat, env.host_id);
        pick
    }

    /// The seats' profiles follow the seats: a seat filled from outside (a match's hand-back,
    /// the debug flag) gets its fresh profile, an emptied one is open.
    fn sync(&mut self, env: &PartyEnv<'_>) {
        for i in 0..input::owners::MAX_LOCAL_PLAYERS {
            let seated = self.owners.is_seated(i);
            match (&self.profiles[i], seated) {
                (SeatProfile::Open, true) => self.profiles[i] = self.fresh(i, env),
                (SeatProfile::Open, false) => {}
                (_, false) => {
                    self.profiles[i] = SeatProfile::Open;
                    self.unsure[i] = false;
                }
                _ => {}
            }
        }
    }

    /// A pad pressed its join button: the player it drives, the seat it reclaims, or a new
    /// seat; `None` when four are seated and none waits.
    pub fn join_pad(&mut self, pad: Id, env: &PartyEnv<'_>) -> Option<usize> {
        self.join_pad_alike(pad, env, |old| old == pad)
    }

    /// [`Party::join_pad`] knowing which lost pads are `alike` the joining one (its model): when
    /// two or more waiting seats lost a pad of its model, its id is no proof of whose it is (the
    /// platform hands a returning pad the lowest old id of its model), so the seat it takes asks
    /// its player for their profile as any other pad's would, and nobody plays on somebody
    /// else's profile.
    pub fn join_pad_alike(
        &mut self,
        pad: Id,
        env: &PartyEnv<'_>,
        alike: impl Fn(Id) -> bool,
    ) -> Option<usize> {
        if let Some(i) = self.owners.player_of(pad) {
            return Some(i);
        }
        // Two or more waiting seats lost a pad of this model: none of them can trust its
        // returning pad any more, this one or a later one (the first back changes the count).
        let group = self.owners.alike_waiting(alike);
        if group.len() >= 2 {
            for &i in &group {
                self.unsure[i] = true;
            }
        }
        let own = (0..input::owners::MAX_LOCAL_PLAYERS)
            .find(|&i| self.owners.is_lost(i) && self.owners.lost_pad(i) == Some(pad))
            .filter(|&i| !self.unsure[i]);
        if let Some(i) = self.owners.reclaim(pad) {
            let asks = own != Some(i);
            // Taken: this seat's question, if any, is answered by the picker it opens now.
            self.unsure[i] = false;
            if asks {
                // Somebody else's pad took a waiting seat: they choose their own profile. With
                // no catalog there is nothing to choose from, so the seat starts afresh (the
                // host on seat 0, an unsaved guest elsewhere) rather than on an empty picker.
                self.profiles[i] = match env.store {
                    Some(_) => {
                        let host = env.host_id.filter(|_| i == 0);
                        SeatProfile::Picking(self.picker(i, env, host))
                    }
                    None => self.fresh(i, env),
                };
            }
            return Some(i);
        }
        let i = self.owners.join_pad(pad)?;
        self.profiles[i] = self.fresh(i, env);
        Some(i)
    }

    /// The keyboard and mouse join: their seat, the one they already hold or the lowest free
    /// one; `None` when four are seated.
    pub fn join_keyboard(&mut self, env: &PartyEnv<'_>) -> Option<usize> {
        if let Some(i) = self.owners.keyboard_player() {
            return Some(i);
        }
        let i = self.owners.join_keyboard()?;
        self.profiles[i] = self.fresh(i, env);
        Some(i)
    }

    /// Seat `i` empties: the presser's own, never another's.
    fn unseat(&mut self, i: usize) {
        self.owners.leave(i);
        self.profiles[i] = SeatProfile::Open;
        self.unsure[i] = false;
    }

    /// B on seat `i`'s Ready card opens its picker again rather than leaving the seat: a guest
    /// seat with a catalog, and seat 0 while others sit (its help says "Change profile").
    pub fn back_rechooses(&self, i: usize, has_catalog: bool) -> bool {
        has_catalog && (i != 0 || self.others_seated(0))
    }

    /// Anyone but seat `i` is seated.
    fn others_seated(&self, i: usize) -> bool {
        (0..input::owners::MAX_LOCAL_PLAYERS).any(|j| j != i && self.owners.is_seated(j))
    }

    /// One frame of the screen.
    pub fn step(&mut self, f: &PartyFrame<Id>, env: &PartyEnv<'_>) -> PartyOutcome {
        let mut env = *env;
        let mut out = PartyOutcome {
            step: PartyStep::Stay,
            cues: Vec::new(),
            host: None,
        };
        // An unplugged pad: its player keeps the seat and the pick, and waits.
        for i in 0..input::owners::MAX_LOCAL_PLAYERS {
            if let Some(pad) = self.owners.pad_of(i) {
                if !f.connected.contains(&pad) {
                    self.owners.disconnected(pad);
                }
            }
        }
        self.sync(&env);
        let mut go_on = f.click_continue;
        let mut leave = false;
        for (pad, press) in &f.pads {
            match self.owners.player_of(*pad) {
                Some(i) if press.remove => self.remove_lost(Some(i), &mut out),
                Some(i) => {
                    let input = SeatFrame::default();
                    self.seat_input(i, press, &input, &mut env, &mut out, &mut go_on)
                }
                None if press.join || press.start => {
                    let model = f.models.iter().find(|(id, _)| id == pad).map(|(_, m)| *m);
                    let alike = |old: Id| {
                        model.is_some_and(|m| f.models.iter().any(|(id, n)| *id == old && *n == m))
                    };
                    if self.join_pad_alike(*pad, &env, alike).is_some() {
                        out.cues.push(MenuSound::Accept);
                    }
                }
                None => leave |= press.back && self.count() == 0,
            }
        }
        let k = &f.keyboard;
        match self.owners.keyboard_player() {
            Some(i) if k.remove => self.remove_lost(Some(i), &mut out),
            None if k.remove => self.remove_lost(None, &mut out),
            Some(i) => {
                // While the keyboard seat types a name Space is a letter, so Enter accepts it
                // (the title picker's Enter does the same), never the focused key.
                let k = if self.keyboard_typing() && k.join {
                    PartyPress {
                        join: false,
                        start: true,
                        ..*k
                    }
                } else {
                    *k
                };
                let input = SeatFrame {
                    typed: &f.typed,
                    backspaces: f.backspaces,
                    pointer: f
                        .pointer
                        .filter(|(seat, _, _)| *seat == i)
                        .map(|(_, t, click)| (t, click)),
                    wheel: f.wheel,
                };
                self.seat_input(i, &k, &input, &mut env, &mut out, &mut go_on);
            }
            None if k.join => {
                if self.join_keyboard(&env).is_some() {
                    out.cues.push(MenuSound::Accept);
                }
            }
            // With nobody on the keyboard, its Space continues when everyone is Ready (it drives
            // the menus, and Enter would seat it), and Esc backs the whole screen out to the
            // main menu, every seat emptied (integration finding: the screen never looks
            // stuck). An unseated pad's B leaves only an empty screen.
            None if k.start => go_on = true,
            None if k.back => out.step = PartyStep::Leave,
            None => {}
        }
        // Every picker greys what the others hold now (a pick this frame included).
        for i in 0..input::owners::MAX_LOCAL_PLAYERS {
            let held = self.held_ids(i, env.host_id);
            if let SeatProfile::Picking(p) = &mut self.profiles[i] {
                p.taken = held;
            }
        }
        if out.step == PartyStep::Leave {
            // Backing out empties every seat; the next visit starts from nobody.
            for i in 0..input::owners::MAX_LOCAL_PLAYERS {
                self.unseat(i);
            }
            out.cues.push(MenuSound::Exit);
        } else if leave && self.count() == 0 {
            out.step = PartyStep::Leave;
        } else if go_on {
            if self.can_start() {
                out.step = PartyStep::Continue;
            } else if self.count() >= 2 {
                out.cues.push(MenuSound::Error);
            }
        }
        out
    }

    /// Seat `i`'s own input this frame.
    fn seat_input(
        &mut self,
        i: usize,
        press: &PartyPress,
        input: &SeatFrame<'_>,
        env: &mut PartyEnv<'_>,
        out: &mut PartyOutcome,
        go_on: &mut bool,
    ) {
        match std::mem::take(&mut self.profiles[i]) {
            SeatProfile::Open => {}
            SeatProfile::Picking(mut pick) => {
                pick.taken = self.held_ids(i, env.host_id);
                let act = step_picker(&mut pick, i, press, input, &mut out.cues);
                self.profiles[i] = SeatProfile::Picking(pick);
                match act {
                    PickAct::Stay => {}
                    PickAct::Continue => *go_on = true,
                    // P1 backs out of their list while others sit: the whole screen goes back
                    // to the main menu, every seat emptied (integration finding: one exit a
                    // pad can reach; the others' B only leaves their own seat).
                    PickAct::Back if i == 0 && self.others_seated(0) => {
                        out.step = PartyStep::Leave;
                    }
                    PickAct::Back => {
                        self.unseat(i);
                        out.cues.push(MenuSound::Exit);
                    }
                    PickAct::Chosen(id) => self.choose(i, Ok(id), env, out),
                    PickAct::Create(name) => self.choose(i, Err(name), env, out),
                }
            }
            ready => {
                let host = matches!(ready, SeatProfile::Host);
                let id = match &ready {
                    SeatProfile::Ready(p) => p.id(),
                    SeatProfile::Lent(id) => *id,
                    _ => env.host_id,
                };
                self.profiles[i] = ready;
                // With no catalog there is no picker to go back to: B unseats.
                let pickers = env.store.is_some();
                let held = i == 0 && self.others_seated(0);
                if press.back && !held && (host || !pickers) {
                    // Alone, seat 0's B leaves the seat as before profiles.
                    self.unseat(i);
                    out.cues.push(MenuSound::Exit);
                } else if press.back && !pickers {
                    // No picker to go back to: P1's B backs the whole screen out, as on their
                    // list.
                    out.step = PartyStep::Leave;
                } else if (press.back || press.west) && pickers {
                    self.profiles[i] = SeatProfile::Picking(self.picker(i, env, id));
                    out.cues.push(if press.back {
                        MenuSound::Exit
                    } else {
                        MenuSound::Accept
                    });
                } else if press.join || press.start {
                    *go_on = true;
                }
            }
        }
    }

    /// Seat `i` chose a listed profile (`Ok(id)`) or made one (`Err(name)`): seat 0's becomes
    /// the current profile (moving the catalog's last-used, as the title picker does), the
    /// others are bound quietly.
    fn choose(
        &mut self,
        i: usize,
        pick: Result<u64, String>,
        env: &mut PartyEnv<'_>,
        out: &mut PartyOutcome,
    ) {
        let Some(store) = env.store else { return };
        if let Ok(id) = pick {
            if self.held_ids(i, env.host_id).contains(&id) {
                if let SeatProfile::Picking(p) = &mut self.profiles[i] {
                    p.message = Some(TAKEN.into());
                }
                out.cues.push(MenuSound::Error);
                return;
            }
        }
        let result = match (&pick, i) {
            (Ok(id), 0) => store.select(*id),
            (Ok(id), _) => store.bind(*id),
            (Err(name), 0) => store.create(name, env.difficulty),
            (Err(name), _) => store.create_quiet(name, env.difficulty),
        };
        match result {
            Ok(profile) if i == 0 => {
                env.host_id = profile.id();
                self.profiles[0] = SeatProfile::Host;
                out.host = Some(profile);
                out.cues.push(MenuSound::Accept);
            }
            Ok(profile) => {
                self.profiles[i] = SeatProfile::Ready(profile);
                out.cues.push(MenuSound::Accept);
            }
            Err(error) => {
                eprintln!("profiles: {error:#}");
                if let SeatProfile::Picking(p) = &mut self.profiles[i] {
                    p.message = Some(error.to_string());
                }
                out.cues.push(MenuSound::Error);
            }
        }
    }
}

/// The title picker (Back on the main menu) refuses Select and Delete on a profile another
/// seat holds ([`Party::guest_ids`] in `pick.taken`), so it can neither delete a held profile
/// nor make the current profile the same as another seat's.
pub fn title_refuses(pick: &Picker, action: Target) -> bool {
    match action {
        Target::Profile(i) => pick.is_taken(i),
        Target::Delete => pick.selected_taken(),
        _ => false,
    }
}

/// The keyboard seat's extras this frame (typing, the pointer and the wheel); a pad's are empty.
#[derive(Clone, Copy, Default)]
struct SeatFrame<'a> {
    typed: &'a str,
    backspaces: usize,
    pointer: Option<(Target, bool)>,
    wheel: f32,
}

/// One frame of a seat's picker from its own presses: the title picker's rules without
/// Delete or the Difficulty page, B as Back everywhere, North the symbols page and West the
/// name keyboard's Backspace. `seat` (0 is P1): Create suggests "Player {seat + 1}" first.
fn step_picker(
    pick: &mut Picker,
    seat: usize,
    p: &PartyPress,
    input: &SeatFrame<'_>,
    cues: &mut Vec<MenuSound>,
) -> PickAct {
    let SeatFrame {
        typed,
        backspaces,
        pointer,
        wheel,
    } = *input;
    let editing = matches!(pick.page, Page::Name { .. });
    if editing {
        if backspaces != 0 || p.west {
            for _ in 0..backspaces.max(1) {
                pick.backspace();
            }
            cues.push(MenuSound::Backspace);
        }
        if !typed.is_empty() {
            pick.type_name(typed, NAME_LIMIT);
            cues.push(MenuSound::Key);
        }
        if p.north {
            pick.toggle_symbols();
            cues.push(MenuSound::Key);
            return PickAct::Stay;
        }
    } else if p.start {
        return PickAct::Continue;
    }
    if p.back {
        if editing {
            pick.page = Page::List;
            pick.set_focus(Target::Create);
            pick.message = None;
            cues.push(MenuSound::Exit);
            return PickAct::Stay;
        }
        return PickAct::Back;
    }
    let old = pick.focus;
    let mut x = isize::from(p.right) - isize::from(p.left);
    if editing {
        x += isize::from(p.r1) - isize::from(p.l1);
    }
    let y = isize::from(p.down) - isize::from(p.up);
    if x != 0 || y != 0 {
        pick.move_focus(x, y);
    }
    if !editing {
        if p.l1 {
            pick.page_list(-1);
        } else if p.r1 {
            pick.page_list(1);
        }
        if wheel != 0.0 {
            pick.wheel(wheel);
        }
    }
    let mut action = if editing && p.start {
        Some(Target::Accept)
    } else if p.join {
        Some(pick.focus)
    } else {
        None
    };
    if let Some((target, click)) = pointer {
        if !matches!(
            target,
            Target::Delete | Target::Previous | Target::Next | Target::Symbols
        ) {
            pick.point_focus(target);
        }
        if click {
            action = Some(target);
        }
    }
    if pick.focus != old {
        cues.push(MenuSound::Select);
    }
    let Some(action) = action else {
        return PickAct::Stay;
    };
    match action {
        Target::Profile(i) => {
            if pick.is_taken(i) {
                pick.message = Some(TAKEN.into());
                cues.push(MenuSound::Error);
                return PickAct::Stay;
            }
            match pick.names.get(i) {
                Some((id, _)) => PickAct::Chosen(*id),
                None => PickAct::Stay,
            }
        }
        Target::Create => {
            // The seat's own number first ("Player 3" beside the P3 tag), then the next free.
            let suggestion = (seat + 1..)
                .map(|i| format!("Player {i}"))
                .find(|name| !pick.names.iter().any(|(_, n)| n.eq_ignore_ascii_case(name)))
                .unwrap_or_default();
            pick.edit_name(suggestion);
            cues.push(MenuSound::Accept);
            PickAct::Stay
        }
        Target::Key(i) => {
            if let Some(c) = pick.keys().as_bytes().get(i) {
                let mut key = [0; 1];
                pick.type_name(char::from(*c).encode_utf8(&mut key), NAME_LIMIT);
            }
            cues.push(MenuSound::Key);
            PickAct::Stay
        }
        Target::Symbols => {
            pick.toggle_symbols();
            cues.push(MenuSound::Key);
            PickAct::Stay
        }
        Target::Backspace => {
            pick.backspace();
            cues.push(MenuSound::Backspace);
            PickAct::Stay
        }
        Target::Cancel => {
            pick.page = Page::List;
            pick.set_focus(Target::Create);
            cues.push(MenuSound::Exit);
            PickAct::Stay
        }
        Target::Accept => {
            let Page::Name { text, .. } = &pick.page else {
                return PickAct::Stay;
            };
            let name = text.trim().to_owned();
            let refusal = if name.is_empty() {
                Some("Enter at least one character")
            } else if pick
                .names
                .iter()
                .any(|(_, n)| n.trim().eq_ignore_ascii_case(&name))
            {
                Some("That profile name already exists")
            } else {
                None
            };
            if let Some(message) = refusal {
                pick.message = Some(message.into());
                cues.push(MenuSound::Error);
                return PickAct::Stay;
            }
            PickAct::Create(name)
        }
        Target::Previous | Target::Next => {
            pick.page_list(if action == Target::Previous { -1 } else { 1 });
            cues.push(MenuSound::Select);
            PickAct::Stay
        }
        Target::Delete | Target::Difficulty(_) | Target::Yes | Target::No => PickAct::Stay,
    }
}

/// What the window must do to the walk for a player whose controller went or came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// The controller is gone: `WalkSim::suspend_local_player(i)`.
    Suspend(usize),
    /// The controller is back: `WalkSim::resume_local_player(i, ..)`, then the spawn screens.
    Resume(usize),
}

/// Which players the walk has suspended, and the changes that bring it in line with the seats.
/// Pure, so the state machine from connect and disconnect events to suspend and resume calls
/// tests without a window.
#[derive(Clone, Debug, Default)]
pub struct Presence {
    away: Vec<bool>,
}

impl Presence {
    pub fn new(players: usize) -> Self {
        Presence {
            away: vec![false; players],
        }
    }

    /// Is player `i` suspended in the walk?
    pub fn is_away(&self, i: usize) -> bool {
        self.away.get(i).copied().unwrap_or(false)
    }

    /// The calls still to make so the walk matches the seats, in player order.
    pub fn pending<Id: Copy + PartialEq>(&self, seats: &Seats<Id>) -> Vec<Change> {
        (0..self.away.len())
            .filter_map(|i| match (seats.is_lost(i), self.away[i]) {
                (true, false) => Some(Change::Suspend(i)),
                (false, true) => Some(Change::Resume(i)),
                _ => None,
            })
            .collect()
    }

    /// The walk carried out `change`; a call that failed is simply not recorded and comes back
    /// from [`Presence::pending`] next frame.
    pub fn done(&mut self, change: Change) {
        match change {
            Change::Suspend(i) => self.away[i] = true,
            Change::Resume(i) => self.away[i] = false,
        }
    }
}

#[cfg(test)]
mod tests;
