//! The windowed game's LAN session (issue #168, `analysis/plan/LAN_MULTIPLAYER.md`
//! §4-§9): `game --lan-host` / `--lan-join` straight into a networked
//! Instant Action round, and everything the battle loop does differently
//! with a [`NetplaySession`].
//!
//!   --lan-host [--port P] [--map KEY] [--mode M] [--teams a,b]
//!              [--players N] [--cheats none|all|id,id..] [--name NAME]
//!   --lan-join ADDR[:PORT] [--name NAME]
//!   both: [--assets DIR] [--missions DIR]
//!
//! Rules:
//! - The host starts its round at once (or when `--players` humans are
//!   connected); a guest that connects later joins it mid-round (catch-up
//!   from the round log, then `AddHuman`). Every round is built from the
//!   host's `RoundSetup` (`round_setup::build_round`) on every peer.
//! - Each frame the battle steps through [`LocalView::frame`] (never the
//!   single-player accumulator). Pausing never stops the sim: the menu
//!   overlays, the local pad is neutral while it is open, and bundles keep
//!   stepping.
//! - Pause-menu actions that change the sim become host commands or guest
//!   requests ([`NetplaySession::pause_action`]); Respawn is the next
//!   input's RESPAWN bit. Guests see only the cheats the host allows; the
//!   host's Cheats page applies to a target it cycles: everyone, itself or
//!   one guest. Morse words go the same way; `slow` is the host's alone,
//!   `hud` and the no-op display words stay local.
//! - The net meter (F7, Options → Network meter) and the black box read
//!   [`NetMeter`]; neither touches the sim.
//! - Joins, leaves, refusals and desyncs are HUD lines; a session that ends
//!   (the host left, kicked, fell behind, rejected, timed out) shows a
//!   centred banner for [`ENDED_SECS`] and returns to the shell.
//! - A round start (not a join or a rejoin) is one moment everywhere: each
//!   peer plays at least its loading presentation, builds and reports
//!   `Loaded`, and holds its last image until the host's `Start` names
//!   tick 0 ([`NetplaySession::start_at`]); then every screen goes to the
//!   battle together. Only the host skips the presentation (the
//!   single-player two presses), and its skip ends every peer's
//!   (`Peer::skip_loading`); the build and the start are unchanged. A
//!   guest's presses do nothing. A peer still building then (the
//!   barrier's timeout) enters when built, behind its spawn screen. Joins
//!   enter as soon as they are built and catch up.
//! - Between rounds every peer waits in the lobby (`lobby.rs`): a round's
//!   end, a copy that plays differently (§4.3: the host benches that guest
//!   and tells it which group differs; a mid-round joiner's build is
//!   checked too), a map a mid-round joiner lacks, a round a
//!   guest could not build or a guest's second desync in one round (within
//!   5 minutes, §4.7). A
//!   guest that leaves a round on its own tells the host, which benches it
//!   so its barrier and seat do not wait.
//!   The host ends a decided round with `EndRound` and keeps the round's
//!   ready check ([`NetplaySession::round_decided`]).
//! - A desync rejoin rebuilds the round in play: the abandoned copy is not
//!   recorded into the career (the rebuilt one is, at its outcome).
//! - The host checks its own game first on a desync (`netplay::selfcheck`,
//!   a worker thread with its own copy of the map,
//!   `round_setup::rebuilder`): a host game that parted is corrected in
//!   place and the guests play on; a second in one round ends it.

use super::{menu_actions, split, App, Screen};
use anyhow::{bail, Context, Result};
use core::sim::PadState;
#[cfg(test)]
use game::netplay::LobbyPhase;
use game::netplay::{
    cheat_index, GameRequest, HumanSeat, Link, LinkEvent, LocalView, NetMeter, Peer, PlayerProfile,
    RoundSetup, ALL_CHEATS, ALL_SLOTS,
};
#[cfg(test)]
use game::walk::WalkSim;
use net::{ClientConfig, ClientCore, HostCommand, HostConfig, HostCore, NetSession, UdpTransport};
use std::path::PathBuf;
use std::time::Instant;

/// How long the "session ended" banner shows before the shell.
pub(super) const ENDED_SECS: f32 = 4.0;
/// How long a centred notice shows.
const BANNER_SECS: f32 = 4.0;
/// A joiner's catch-up steps per frame in the window.
const CATCH_UP_PER_FRAME: usize = 90;

/// A session's network side.
pub(super) enum NetLink {
    Host(NetSession<HostCore>),
    Client(NetSession<ClientCore>),
}

macro_rules! link {
    ($s:expr, $x:ident => $e:expr) => {
        match $s {
            NetLink::Host($x) => $e,
            NetLink::Client($x) => $e,
        }
    };
}

impl Link for NetLink {
    fn is_host(&self) -> bool {
        matches!(self, NetLink::Host(_))
    }
    fn poll(&mut self) -> Option<LinkEvent> {
        link!(self, x => x.poll())
    }
    fn submit_input(&mut self, pad: PadState, view_tick: u32) {
        link!(self, x => x.submit_input(pad, view_tick))
    }
    fn submit_inputs(&mut self, pads: &[(u8, PadState)], view_tick: u32) {
        link!(self, x => x.submit_inputs(pads, view_tick))
    }
    fn pacing(&self) -> (u8, u32) {
        link!(self, x => x.pacing())
    }
    fn slack_us(&self) -> Option<i64> {
        link!(self, x => x.slack_us())
    }
    fn jitter_ticks(&self) -> f64 {
        link!(self, x => x.jitter_ticks())
    }
    fn report_hash(&mut self, tick: u32, hash: u64) {
        link!(self, x => x.report_hash(tick, hash))
    }
    fn loaded(&mut self, round_id: u32, static_digest: u64, hash0: u64) {
        link!(self, x => x.loaded(round_id, static_digest, hash0))
    }
    fn caught_up(&mut self, tick: u32) {
        link!(self, x => x.caught_up(tick))
    }
    fn request(&mut self, data: Vec<u8>) {
        link!(self, x => x.request(data))
    }
    fn request_resync(&mut self) {
        link!(self, x => x.request_resync())
    }
    fn desync_hashes(&mut self, tick: u32, first_tick: u32, width: u8, values: Vec<u64>) {
        link!(self, x => x.desync_hashes(tick, first_tick, width, values))
    }
    fn host(&mut self, cmd: HostCommand) {
        link!(self, x => Link::host(x, cmd))
    }
    fn set_local_away(&mut self, local: u8, slot: u8, away: bool) {
        link!(self, x => Link::set_local_away(x, local, slot, away))
    }
}

/// Thin [`Link`] wrapper used during [`NetplaySession::poll`] to take
/// Galactic Conquest requests (`netplay::gc::GcRequest`) carried over
/// `Msg::Request` before `Peer::poll` treats them as malformed Instant Action
/// `GameRequest`s.
struct GcPollLink<'a> {
    inner: &'a mut NetLink,
    gc_requests: &'a mut Vec<(u8, game::netplay::gc::GcRequest)>,
}

impl Link for GcPollLink<'_> {
    fn is_host(&self) -> bool {
        self.inner.is_host()
    }
    fn poll(&mut self) -> Option<LinkEvent> {
        loop {
            let ev = self.inner.poll()?;
            if let LinkEvent::Host(net::NetEvent::Request { slot, ref data }) = ev {
                if GameRequest::decode(data).is_none() {
                    if let Ok(req) = game::netplay::gc::GcRequest::decode(data) {
                        self.gc_requests.push((slot, req));
                        continue;
                    }
                }
            }
            return Some(ev);
        }
    }
    fn submit_input(&mut self, pad: PadState, view_tick: u32) {
        self.inner.submit_input(pad, view_tick);
    }
    fn submit_inputs(&mut self, pads: &[(u8, PadState)], view_tick: u32) {
        self.inner.submit_inputs(pads, view_tick);
    }
    fn pacing(&self) -> (u8, u32) {
        self.inner.pacing()
    }
    fn slack_us(&self) -> Option<i64> {
        self.inner.slack_us()
    }
    fn jitter_ticks(&self) -> f64 {
        self.inner.jitter_ticks()
    }
    fn report_hash(&mut self, tick: u32, hash: u64) {
        self.inner.report_hash(tick, hash);
    }
    fn loaded(&mut self, round_id: u32, static_digest: u64, hash0: u64) {
        self.inner.loaded(round_id, static_digest, hash0);
    }
    fn caught_up(&mut self, tick: u32) {
        self.inner.caught_up(tick);
    }
    fn request(&mut self, data: Vec<u8>) {
        self.inner.request(data);
    }
    fn request_resync(&mut self) {
        self.inner.request_resync();
    }
    fn desync_hashes(&mut self, tick: u32, first_tick: u32, width: u8, values: Vec<u64>) {
        self.inner.desync_hashes(tick, first_tick, width, values);
    }
    fn host(&mut self, cmd: HostCommand) {
        self.inner.host(cmd);
    }
    fn set_local_away(&mut self, local: u8, slot: u8, away: bool) {
        self.inner.set_local_away(local, slot, away);
    }
}

/// `--lan-host` / `--lan-join`'s flags (module header).
#[derive(Clone, Debug)]
pub(super) struct LanArgs {
    pub host: bool,
    pub addr: Option<String>,
    pub port: u16,
    pub map: String,
    pub mode: String,
    pub teams: Option<[String; 2]>,
    pub players: usize,
    pub cheats: u32,
    pub name: Option<String>,
    /// Hidden testing switch (`--no-lag-comp`): lag compensation off.
    pub no_lag_comp: bool,
    pub assets: PathBuf,
    pub missions: PathBuf,
}

impl LanArgs {
    pub fn parse(args: &[String], host: bool) -> Result<Self> {
        let mut a = LanArgs {
            host,
            addr: None,
            port: net::DEFAULT_PORT,
            map: "bf2_kas2".into(),
            mode: "con".into(),
            teams: None,
            players: 1,
            cheats: 0,
            name: None,
            no_lag_comp: false,
            assets: "assets_baked".into(),
            missions: "missions".into(),
        };
        let mut it = args.iter();
        if !host {
            a.addr = Some(it.next().context("--lan-join ADDR[:PORT]")?.clone());
        }
        while let Some(f) = it.next() {
            let mut val = || it.next().with_context(|| format!("{f} <value>"));
            match f.as_str() {
                "--port" if host => a.port = val()?.parse()?,
                "--map" if host => a.map = val()?.clone(),
                "--mode" if host => a.mode = val()?.clone(),
                "--teams" if host => {
                    let v = val()?;
                    let (x, y) = v.split_once(',').context("--teams a,b")?;
                    a.teams = Some([x.trim().into(), y.trim().into()]);
                }
                "--players" if host => a.players = val()?.parse()?,
                "--cheats" if host => {
                    a.cheats = match val()?.as_str() {
                        "none" => 0,
                        "all" => ALL_CHEATS,
                        list => list.split(',').try_fold(0u32, |b, id| {
                            cheat_index(id.trim())
                                .map(|i| b | 1 << i)
                                .with_context(|| format!("unknown cheat {id}"))
                        })?,
                    }
                }
                "--name" => a.name = Some(val()?.clone()),
                "--no-lag-comp" if host => a.no_lag_comp = true,
                "--assets" => a.assets = val()?.into(),
                "--missions" => a.missions = val()?.into(),
                other => bail!("unknown flag: {other}"),
            }
        }
        anyhow::ensure!((1..=32).contains(&a.players), "--players wants 1..=32");
        Ok(a)
    }
}

/// `game --lan-host` / `--lan-join`: the windowed game in a LAN session.
pub(in super::super) fn run_lan(args: &[String], host: bool, no_mods: bool) -> Result<()> {
    let a = LanArgs::parse(args, host)?;
    let _ = game::mods_runtime::mount_enabled_mods(
        &extensions::profile::discover_data_dir(),
        &a.assets,
        &a.missions,
        no_mods,
    );
    let (event_loop, mut app) = super::shell_app(a.assets.clone(), a.missions.clone())?;
    let mut profile = PlayerProfile::from_profile(&app.profile);
    if let Some(n) = &a.name {
        profile.name = n.chars().take(net::msg::MAX_NAME_CHARS).collect();
    }
    if profile.name.is_empty() {
        profile.name = if host { "Host" } else { "Guest" }.into();
    }
    let session = NetplaySession::open(a, profile)?;
    println!("lan: {}", session.status);
    app.netplay = Some(session);
    app.screen = Screen::NetWait;
    super::run_app(event_loop, &mut app)?;
    super::end_after_close(&app)
}

/// Whether a `LoadRound` (`round_id`, `joining`) rebuilds the round in play
/// (a desync's or a reconnect's rejoin), given the last one's id in `last`,
/// which it becomes.
fn note_load(last: &mut Option<u32>, round_id: u32, joining: bool) -> bool {
    let rejoin = joining && *last == Some(round_id);
    *last = Some(round_id);
    rejoin
}

/// A diagnostic line for the session log only (`netplay::diag`).
fn log(line: &str) {
    println!("lan: {line}");
}

/// A pause-menu cheat row's meaning on the host's Cheats page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CheatRow {
    /// The first row: cycles who the rows apply to.
    Target,
    /// The host's award policy for everyone (LAN §5b).
    Awards,
    Cheat(u8),
}

/// A further player of this machine in a LAN session (splitscreen, issue
/// #194 B19): a Players-screen seat (1-3) with its profile. The host's get
/// their slot and unique name from `HostCommand::AddLocal`; a guest's go
/// in its `Hello` and get their slots with `Welcome`.
#[derive(Clone, Debug)]
pub(super) struct LanLocal {
    pub seat: u8,
    /// The name asked for, then the unique one the host gave.
    pub name: String,
    pub profile: PlayerProfile,
    /// Its slot once the host gave one.
    pub slot: Option<u8>,
}

/// The windowed game's LAN session (module header).
pub(super) struct NetplaySession {
    pub peer: Peer,
    pub link: NetLink,
    pub view: LocalView,
    pub args: LanArgs,
    pub profile: PlayerProfile,
    /// This machine's further players, seat order (splitscreen B19).
    pub locals: Vec<LanLocal>,
    /// The round the loading screen is building.
    pub loading: Option<RoundSetup>,
    /// The round's start (`Notice::Started`): when it was heard and how
    /// long after that tick 0 begins. Every peer's loading screen ends then.
    pub start: Option<(Instant, f64)>,
    /// The host started its round.
    started: bool,
    pub meter: NetMeter,
    /// A centred notice and when it was raised.
    pub banner: Option<(String, Instant)>,
    /// The session is over: why, and since when.
    pub ended: Option<(String, Instant)>,
    /// The pause menu's Respawn: the next input carries RESPAWN.
    pub respawn: bool,
    /// The host's Cheats page target ([`ALL_SLOTS`] or a slot).
    cheat_target: u8,
    /// The host's Cheats page rows as drawn.
    cheat_rows: Vec<CheatRow>,
    last_hash: Option<(u32, Instant)>,
    rate: (Instant, u64, u64),
    rates: (f32, f32),
    /// The waiting screen's line.
    pub status: String,
    /// The lobby between rounds (`lobby.rs`).
    pub lobby: super::lobby::Lobby,
    /// The round id of the last `LoadRound` (a joining one with the same
    /// id is a rejoin of the round in play).
    round_in_play: Option<u32>,
    /// Every human's session name this peer has heard, by slot: the
    /// rounds' seats, the joins and the roster (issue #168). Kept after a
    /// player leaves, for his lines and the stats pages. Presentation only.
    names: std::collections::BTreeMap<u8, String>,
    /// A guest's entry in this computer's recent games (`lobby.rs`).
    pub recent: super::lobby::RecentNote,
    /// The session's diagnostic log lines (`netplay::diag`) and its clock.
    diag: game::netplay::diag::Diag,
    began: Instant,
}

impl NetplaySession {
    /// Opens the session: binds and hosts, or resolves and joins.
    pub fn open(args: LanArgs, profile: PlayerProfile) -> Result<Self> {
        if args.host {
            let lag_comp = !args.no_lag_comp;
            return Self::host(args, profile, net::host::DEFAULT_MAX_PLAYERS, lag_comp);
        }
        let addr = args.addr.clone().unwrap_or_default();
        let host = net::transport::resolve(&addr, net::DEFAULT_PORT)
            .with_context(|| format!("resolve {addr}"))?;
        Self::join(args, profile, host)
    }

    /// Hosts on `args.port`: at most `max_players` humans, lag
    /// compensation on or off.
    pub fn host(
        args: LanArgs,
        profile: PlayerProfile,
        max_players: u8,
        lag_comp: bool,
    ) -> Result<Self> {
        let build = game::netplay::build_id();
        let transport = UdpTransport::host(args.port)
            .with_context(|| format!("UDP port {} is in use or not allowed", args.port))?;
        let mut config = HostConfig::new(build.clone(), profile.name.clone());
        config.profile = profile.encode();
        config.max_players = max_players;
        if !lag_comp {
            config.lag_comp_cap = 0;
        }
        let status = format!(
            "Hosting {} {} on UDP {} (build {build})",
            args.map, args.mode, args.port
        );
        let content = game::netplay::ContentManifest::scan(&args.assets);
        let link = NetLink::Host(NetSession::host(config, transport));
        let mut peer = Peer::host();
        // Its self-check rebuilds rounds as every peer does (module rules).
        peer.rebuild = Some(super::super::round_setup::rebuilder(
            args.assets.clone(),
            args.missions.clone(),
        ));
        let mut n = Self::with(args, profile, link, peer, status);
        n.lobby.content = content;
        n.lobby.max_players = max_players;
        n.lobby.lag_comp = lag_comp;
        Ok(n)
    }

    /// Joins the host at `host`.
    pub fn join(args: LanArgs, profile: PlayerProfile, host: std::net::SocketAddr) -> Result<Self> {
        Self::join_locals(args, profile, host, Vec::new())
    }

    /// Joins the host at `host` with this machine's further players
    /// `locals` (splitscreen B19): its `Hello` asks a slot for each, all or
    /// none.
    pub fn join_locals(
        args: LanArgs,
        profile: PlayerProfile,
        host: std::net::SocketAddr,
        locals: Vec<LanLocal>,
    ) -> Result<Self> {
        let build = game::netplay::build_id();
        let transport = UdpTransport::client().context("bind a UDP port")?;
        // One token per game process (LAN §4.5): a rejoin reclaims the slot
        // and name the host keeps for it.
        let token = game::netplay::lobby::session_token();
        let mut config = ClientConfig::new(build.clone(), profile.name.clone(), token);
        config.profile = profile.encode();
        let content = game::netplay::ContentManifest::scan(&args.assets);
        config.content = content.encode();
        config.locals = locals
            .iter()
            .map(|l| net::msg::LocalHello {
                seat: l.seat,
                name: l.name.clone(),
                profile: l.profile.encode(),
            })
            .collect();
        let status = format!("Connecting to {host}\u{2026}");
        let link = NetLink::Client(NetSession::join(config, host, transport));
        let mut n = Self::with(args, profile, link, Peer::client(), status);
        n.lobby.content = content;
        n.locals = locals;
        Ok(n)
    }

    fn with(
        args: LanArgs,
        profile: PlayerProfile,
        link: NetLink,
        peer: Peer,
        status: String,
    ) -> Self {
        let mut peer = peer;
        peer.cheat_policy = args.cheats;
        // A joiner's catch-up keeps the window drawing (LAN §4.5): a few
        // frames a second while it steps the round log.
        peer.catch_up_budget = CATCH_UP_PER_FRAME;
        Self {
            peer,
            link,
            view: LocalView::new(),
            args,
            profile,
            locals: Vec::new(),
            loading: None,
            start: None,
            started: false,
            meter: NetMeter::default(),
            banner: None,
            ended: None,
            respawn: false,
            cheat_target: ALL_SLOTS,
            cheat_rows: Vec::new(),
            last_hash: None,
            rate: (Instant::now(), 0, 0),
            rates: (0.0, 0.0),
            status,
            lobby: Default::default(),
            round_in_play: None,
            names: Default::default(),
            recent: Default::default(),
            diag: Default::default(),
            began: Instant::now(),
        }
    }

    /// The host seats this machine's further players `locals`
    /// (splitscreen B19), between frames: each asks the network core for a
    /// slot ([`Notice::LocalAdded`] answers). Called as the session opens,
    /// before any round's inputs.
    pub fn add_host_locals(&mut self, locals: Vec<LanLocal>) {
        if !self.is_host() {
            return;
        }
        for l in &locals {
            self.link.host(HostCommand::AddLocal {
                seat: l.seat,
                name: l.name.clone(),
                profile: l.profile.encode(),
            });
        }
        self.locals.extend(locals);
    }

    /// When this peer's loading screen ends for the round's start (module
    /// rules): `Start` heard plus its wait. None before `Start`.
    pub fn start_at(&self) -> Option<Instant> {
        // The wait is a `u32` of microseconds over 1e6: never negative.
        self.start
            .map(|(heard, wait)| heard + std::time::Duration::from_secs_f64(wait))
    }

    pub fn is_host(&self) -> bool {
        self.peer.is_host()
    }

    /// Says goodbye (the network thread delivers the `Leave`).
    pub fn shutdown(self) {
        match self.link {
            NetLink::Host(s) => s.shutdown(),
            NetLink::Client(s) => s.shutdown(),
        }
    }

    /// The host's round setup now: Instant Action of the flags' map with
    /// the shell's session options, every connected human seated.
    pub fn host_setup(
        &self,
        source_game: &str,
        session: &ui::shell::SessionOptions,
        profile: &game::profile::Profile,
    ) -> RoundSetup {
        let armies = self.args.teams.clone().unwrap_or_else(|| {
            if source_game.eq_ignore_ascii_case("bf1") {
                ["all".into(), "imp".into()]
            } else {
                ["rep".into(), "cis".into()]
            }
        });
        let setup =
            RoundSetup::instant_action(&self.args.map, &self.args.mode, armies, session, profile);
        self.seat_humans(setup, profile)
    }

    /// The host's round for a playlist row (the lobby's Launch): the row's
    /// map, mode and armies with the launched session options.
    pub fn host_row_setup(
        &self,
        row: &ui::shell::Launch,
        session: &ui::shell::SessionOptions,
        profile: &game::profile::Profile,
        pos: u32,
    ) -> RoundSetup {
        let mut setup = RoundSetup::instant_action(
            &row.key,
            row.mode.subst(),
            row.armies.clone(),
            session,
            profile,
        );
        setup.era = row.era.clone();
        setup.difficulty = game::shell_ia::port_difficulty(session.difficulty);
        setup.playlist_pos = pos;
        self.seat_humans(setup, profile)
    }

    /// The host's round setup for a Galactic Conquest battle: maps each seated
    /// human to their GC side's mission team, attaches `setup.gc = Some(battle)`,
    /// and returns `(RoundSetup, gc_side_for_team, benched_guest_slots)`.
    pub fn host_gc_setup(
        &self,
        battle: &galactic::GcBattle,
        seats: &[game::netplay::gc::GcLanSeat],
        assets_dir: &std::path::Path,
        missions_dir: &std::path::Path,
        profile: &game::profile::Profile,
    ) -> Result<(RoundSetup, [u8; 2], Vec<u8>)> {
        let (map_key, preview) =
            super::super::round_setup::gc_setup(missions_dir, assets_dir, battle, true)?;
        let gc_side_for_team = preview.gc.as_ref().map_or([0, 1], |g| g.gc_side_for_team);
        let team_for_gc_side = |gc_side: u8| -> u8 {
            if gc_side_for_team[0] == gc_side {
                0
            } else {
                1
            }
        };
        // Every human plays on its seat's GC side (a seat the campaign has
        // not met yet: the host's).
        let host_side = seats.iter().find(|s| s.slot == 0).map_or(0, |s| s.side);
        let side_of = |slot: u8| -> u8 {
            seats
                .iter()
                .find(|s| s.slot == slot)
                .map_or(host_side, |s| s.side)
        };
        let mode = match battle.kind {
            galactic::BattleKind::Space => "ass",
            galactic::BattleKind::Ground => "con",
        };
        let mut setup = RoundSetup::instant_action(
            &map_key,
            mode,
            battle.era_sides.clone(),
            &ui::shell::SessionOptions::default(),
            profile,
        );
        setup.era = Some(battle.era_id.clone());
        setup.seed = battle.seed as u32;
        setup.difficulty = game::gc_battle::difficulty_to_core(battle.difficulty);
        setup.cheat_policy = self.args.cheats;
        setup.awards = self.lobby.awards;
        setup.gc = Some(battle.clone());

        setup.humans.push(HumanSeat {
            slot: 0,
            name: self.profile.name.clone(),
            team: Some(team_for_gc_side(side_of(0))),
            cheats: 0,
            profile: self.current_profile(profile),
        });
        for l in &self.locals {
            if let Some(slot) = l.slot.filter(|s| self.peer.host_local(*s)) {
                setup.humans.push(HumanSeat {
                    slot,
                    name: l.name.clone(),
                    team: Some(team_for_gc_side(side_of(slot))),
                    cheats: 0,
                    profile: l.profile.clone(),
                });
            }
        }
        let mut benched = Vec::new();
        for (&slot, g) in self.peer.guests() {
            let can_play = g
                .content
                .as_ref()
                .is_none_or(|c| game::netplay::gc::peer_can_play_battle(c, battle));
            if can_play {
                setup.humans.push(HumanSeat {
                    slot,
                    name: g.name.clone(),
                    team: Some(team_for_gc_side(side_of(slot))),
                    cheats: 0,
                    profile: g.profile.clone(),
                });
            } else {
                benched.push(slot);
            }
        }
        Ok((setup, gc_side_for_team, benched))
    }

    pub(super) fn current_profile(&self, profile: &game::profile::Profile) -> PlayerProfile {
        let mut current = PlayerProfile::from_profile(profile);
        current.name.clone_from(&self.profile.name);
        current
    }

    /// Each further local's session profile from its seat's lent profile as the round left it
    /// (issue #194 B20): its medals, class unlocks, assist and awards row carry into the next
    /// round (the host seats its own from `locals`, a guest sends them in [`Self::ready_locals`]).
    /// The session name stays.
    pub(super) fn refresh_local_profiles(
        &mut self,
        seat_profiles: &[Option<game::profile::Profile>; 4],
    ) {
        for l in &mut self.locals {
            if let Some(p) = seat_profiles
                .get(usize::from(l.seat))
                .and_then(Option::as_ref)
                .filter(|_| l.seat != 0)
            {
                let mut fresh = PlayerProfile::from_profile(p);
                fresh.name.clone_from(&l.profile.name);
                for (count, had) in fresh.medals.iter_mut().zip(l.profile.medals) {
                    *count = (*count).max(had);
                }
                l.profile = fresh;
            }
        }
    }

    /// A guest's Ready for each of its further locals, with its own profile (issue #194 B20,
    /// `ClientCommand::ReadyLocal`): the host seats each of this machine's players on its own
    /// medals and unlocks next round.
    pub(super) fn ready_locals(&self, round_id: u32) {
        let NetLink::Client(s) = &self.link else {
            return;
        };
        for i in 1..net::MAX_LOCALS {
            let Some(slot) = self.peer.local_slot_of(i) else {
                break;
            };
            if let Some(l) = self.locals.iter().find(|l| l.slot == Some(slot)) {
                s.send(net::ClientCommand::ReadyLocal {
                    local: i as u8,
                    round_id,
                    profile: l.profile.encode(),
                });
            }
        }
    }

    /// Every connected human seated, the host's cheat policy.
    fn seat_humans(&self, mut setup: RoundSetup, profile: &game::profile::Profile) -> RoundSetup {
        setup.map = game::mods_runtime::select_world_variant(
            &setup.map,
            &setup.mode,
            &setup.armies,
            setup.era.as_deref(),
            setup.seed,
            true,
        );
        setup.cheat_policy = self.args.cheats;
        setup.awards = self.lobby.awards;
        setup.humans.push(HumanSeat {
            slot: 0,
            name: self.profile.name.clone(),
            team: None,
            cheats: 0,
            profile: self.current_profile(profile),
        });
        // The host machine's further players (B19), each with its seat's profile.
        for l in &self.locals {
            if let Some(slot) = l.slot.filter(|s| self.peer.host_local(*s)) {
                setup.humans.push(HumanSeat {
                    slot,
                    name: l.name.clone(),
                    team: None,
                    cheats: 0,
                    profile: l.profile.clone(),
                });
            }
        }
        for (slot, g) in self.peer.guests() {
            setup.humans.push(HumanSeat {
                slot: *slot,
                name: g.name.clone(),
                team: None,
                cheats: 0,
                profile: g.profile.clone(),
            });
        }
        setup
    }
}

/// What a frame's session events ask of the App.
pub(super) enum NetAction {
    /// Build this round (a guest's `LoadRound`); `rejoin`: the round in
    /// play again (a desync's or a reconnect's catch-up).
    Load {
        setup: Box<RoundSetup>,
        rejoin: bool,
    },
    /// A HUD line.
    Line(String),
    /// The session is over.
    Ended(String),
    /// The host accepted this guest (a recent game from now on).
    Welcomed,
    /// Back to the lobby with this line (benched by the host).
    ToLobby(String),
    /// The round ended without being decided (the host abandoned it): to
    /// the lobby's results with this line, as after a decided round.
    RoundOver(String),
    /// This machine's further players changed (splitscreen B19): a round
    /// in play makes its walk's locals the peer's.
    LocalsChanged,
    /// The host: a guest machine's Galactic Conquest request.
    GcRequest {
        machine: u8,
        req: game::netplay::gc::GcRequest,
    },
    /// The host: a player joined (or rejoined); its machine joins a LAN campaign.
    GcJoined { slot: u8 },
    /// The host: a player left; its machine's seats leave a LAN campaign.
    GcLeft { slot: u8 },
}

#[path = "lan/app.rs"]
mod app;
pub(super) use app::{draw_banner, draw_meter};

#[path = "lan/session.rs"]
mod session;

#[cfg(test)]
#[path = "lan/tests.rs"]
mod tests;
