//! The multiplayer pages and the lobby (issue #168,
//! `analysis/plan/LAN_MULTIPLAYER.md` §3, §4.1-§4.3, §4.8; FEATURE_SET
//! "Host (P1) sessions", "Host-only session authority", "Post-match
//! results"):
//!
//! - **Host Game** (Main → Multiplayer → LAN: Host Game): max players, the
//!   port, the guests' cheat policy and the award policy
//!   ([`ui::lobby::HostSetup`]; lag compensation is always on); Start Hosting opens the session and the
//!   lobby.
//! - **Join Game**: the LAN browser (`Find` to the limited broadcast, every
//!   adapter's directed broadcast and, by unicast, every recent game's
//!   address, which is what finds a game over Tailscale or WireGuard), this
//!   computer's recent games (`game::netplay::recent`: each with its host's
//!   answer, or "not hosting now"; Square / Space / a right-click forgets
//!   one), Join by address (resolved off the frame loop) and Test
//!   Connection. A recent game is written when the host accepts the player.
//! - **The lobby** ([`Screen::Lobby`]): the host's own Instant Action
//!   screen with a roster panel (name, ping, addon, team, ready; Kick). Its
//!   map list and the addon heroes option are the intersection of every
//!   connected player's content ([`game::netplay::lobby::restrict`]); LAUNCH
//!   plays the playlist as networked rounds. Guests draw the same screen
//!   read-only from the host's [`LobbyState`] ("The host is choosing…") and
//!   can only leave; a round's load takes them to the loading screen.
//! - **Round end**: every peer sees its own team board and personal and
//!   career pages, then waits here ("Waiting for other players"); a guest
//!   sends `Ready`. The host continues the playlist once it and every
//!   connected guest are ready, or 60 s after the round was decided, and
//!   returns everyone to its setup screen after the last row.
//!
//! Rules:
//! - The lobby never touches a sim. The host's state goes out whole when
//!   it changes (the net core throttles it to 10 Hz), maps by key.
//! - A text box has the keyboard while focused: the menu keys wait.
//! - A session that ends shows its banner, then the Multiplayer page
//!   (Join Game for a guest, with why).

#[cfg(test)]
use super::front::FrontShell;
#[cfg(test)]
use super::lan::NetplaySession;
use super::{front, lan, lan_gc, App, Camera, Screen};
use game::netplay::gc::{self as gc_lan, GcEnvelope, GcLanPeer};
use game::netplay::lobby::{LobbyPhase, LobbyState};
use game::netplay::ContentManifest;
#[cfg(test)]
use game::netplay::{reach, Link, PlayerProfile};
use std::collections::{BTreeSet, VecDeque};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Instant;
use ui::shell::{InstantAction, Launch, MapEntry, SessionOptions};

/// How long a lobby line stays in the roster panel.
const LINE_SECS: f32 = 12.0;

/// The lobby's state on either side (module header).
pub(super) struct Lobby {
    /// The setup screen: the host's own, or the guest's read-only copy.
    pub ia: Option<InstantAction>,
    /// This install's whole catalog (the restriction's and the mirror's
    /// source).
    full: Vec<MapEntry>,
    /// This install's content.
    pub content: ContentManifest,
    /// The intersection last applied (the host).
    common: Option<ContentManifest>,
    /// The host's latest state (a guest), and whether it is drawn yet.
    pub state: Option<LobbyState>,
    state_new: bool,
    missing_said: bool,
    /// What the host last sent.
    sent: Vec<u8>,
    info_sent: Vec<u8>,
    pub phase: LobbyPhase,
    /// The host's playlist still to play, its options and rows played.
    playlist: VecDeque<Launch>,
    session: Option<SessionOptions>,
    played: u32,
    pub ready: BTreeSet<u8>,
    pub results_at: Option<Instant>,
    lines: VecDeque<(String, Instant)>,
    /// The static digest groups of the round this peer last built.
    pub groups: Vec<(&'static str, u64)>,
    /// The round in play (key, label), the host's.
    pub round_map: Option<(String, String)>,
    /// The round in play's mode ("Conquest"), the host's discovery info.
    pub round_mode: String,
    /// This hosting session's random number (`HostInfo::session`).
    pub host_session: u64,
    /// The round a guest sent its `Ready` for.
    ready_sent: Option<u32>,
    pub max_players: u8,
    pub lag_comp: bool,
    /// The host's award policy (LAN §5b): the next round's, and the round
    /// in play's since the pause menu last switched it.
    pub awards: bool,
    /// The pointer was over a panel of the lobby's own last frame.
    over_panel: bool,
    /// The roster panel's pad and key state (issue #168): open or closed,
    /// and the row the pad is on while the list holds the input.
    pub roster_nav: ui::lobby::RosterNav,
    /// A guest's view of the host's Galactic Conquest campaign (the
    /// campaign itself, and its screens, are `App::active_gc`'s).
    pub gc_peer: Option<GcLanPeer>,
    /// The envelope a guest last took (the host repeats it).
    pub gc_last_recv: Option<GcEnvelope>,
    /// A guest took a new envelope (or the host ended its campaign).
    pub gc_new: bool,
    /// A guest's fork copy is due, and the state number it last saved.
    pub gc_fork_dirty: bool,
    pub gc_fork_seq: Option<u32>,
    /// Path of the most recently written peer fork copy, if any.
    pub gc_last_fork_path: Option<PathBuf>,
    /// The host's GC battle in play and its `gc_side_for_team` mapping.
    pub gc_active_battle: Option<(galactic::GcBattle, [u8; 2])>,
    /// When this session began (the galaxy delivery's clock).
    pub gc_clock: Instant,
    /// The host asked for Galactic Conquest (the lobby's button, or Select / Tab).
    pub gc_open: bool,
}

impl Default for Lobby {
    fn default() -> Self {
        Self {
            ia: None,
            full: Vec::new(),
            content: ContentManifest::default(),
            common: None,
            state: None,
            state_new: false,
            missing_said: false,
            sent: Vec::new(),
            info_sent: Vec::new(),
            phase: LobbyPhase::Choosing,
            playlist: VecDeque::new(),
            session: None,
            played: 0,
            ready: BTreeSet::new(),
            results_at: None,
            lines: VecDeque::new(),
            groups: Vec::new(),
            round_map: None,
            round_mode: String::new(),
            host_session: net::fresh_u64(),
            ready_sent: None,
            max_players: ui::lobby::DEFAULT_MAX_PLAYERS,
            lag_comp: true,
            awards: true,
            over_panel: false,
            roster_nav: Default::default(),
            gc_peer: None,
            gc_last_recv: None,
            gc_new: false,
            gc_fork_dirty: false,
            gc_fork_seq: None,
            gc_last_fork_path: None,
            gc_active_battle: None,
            gc_clock: Instant::now(),
            gc_open: false,
        }
    }
}

impl Lobby {
    /// A lobby line (the roster panel and the console).
    pub fn say(&mut self, line: String) {
        println!("lan lobby: {line}");
        self.lines.push_back((line, Instant::now()));
        while self.lines.len() > 6 {
            self.lines.pop_front();
        }
    }

    /// The host's lobby state arrived (a guest).
    pub fn receive(&mut self, bytes: &[u8]) {
        if let Some(s) = LobbyState::decode(bytes) {
            if let Some(m) = s.message.clone() {
                if self.state.as_ref().and_then(|o| o.message.as_ref()) != Some(&m) {
                    self.say(m);
                }
            }
            // Without the opt-in a guest ignores a host's GC traffic.
            match s.gc.clone().filter(|_| gc_lan::lan_gc_enabled()) {
                Some(env) => {
                    if self.gc_last_recv.as_ref() != Some(&env) {
                        self.gc_last_recv = Some(env.clone());
                        let seq = env.seq;
                        let peer = self
                            .gc_peer
                            .get_or_insert_with(|| GcLanPeer::new(game::netplay::build_id()));
                        match peer.on_envelope(env) {
                            Ok(up) => {
                                self.gc_new = true;
                                if up.state && self.gc_fork_seq != Some(seq) {
                                    self.gc_fork_seq = Some(seq);
                                    self.gc_fork_dirty = true;
                                }
                            }
                            Err(e) => self.say(format!("Galactic Conquest: {e:#}")),
                        }
                    }
                }
                // The host ended its campaign (or never ran one).
                None => {
                    if self.gc_peer.take().is_some() {
                        self.gc_last_recv = None;
                        self.gc_fork_seq = None;
                        self.gc_new = true;
                    }
                }
            }
            self.state = Some(s);
            self.state_new = true;
        }
    }

    pub(super) fn lines(&mut self) -> Vec<String> {
        self.lines
            .retain(|(_, at)| at.elapsed().as_secs_f32() < LINE_SECS);
        self.lines.iter().map(|(l, _)| l.clone()).collect()
    }
}

/// What a Multiplayer page asks of the App.
pub(super) enum MpDone {
    Host(ui::lobby::HostCommand),
    Join(ui::lobby::JoinCommand),
    /// An address lookup finished.
    Resolved(String, std::io::Result<SocketAddr>),
}

#[path = "lobby/app.rs"]
mod app;
pub(super) use app::common_content;
#[cfg(test)]
use app::{lobby_kick, roster_rows};

#[path = "lobby/join.rs"]
mod join;
#[cfg(test)]
use join::resolve_v4;
#[cfg(test)]
pub(super) use join::{browse_targets, join_targets};
pub(super) use join::{draw_mp, MpPage, RecentNote, TestRun};

#[cfg(test)]
#[path = "lobby/host_layout_tests.rs"]
mod host_layout_tests;

#[cfg(test)]
#[path = "lobby/tests.rs"]
pub(crate) mod tests;
