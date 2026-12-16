//! Galactic Conquest LAN transport, authority, content intersection and peer
//! fork saves (`analysis/plan/GALACTIC_CONQUEST.md` §4.9, §7 P7).
//!
//! Rules:
//! - The host builds the session [`galactic::Galaxy`] from the intersection of
//!   every seated peer's [`ContentManifest`] via [`installed_maps_from_content`].
//! - Everything the guests need rides in one [`GcEnvelope`] inside the host's
//!   lobby state. The net core sends only the latest lobby state (at most every
//!   100 ms, reliably), so any one envelope may never arrive: each envelope is
//!   whole by itself. It always carries the latest mutable state (whole, never a
//!   delta, its battle log cut to the last [`LAN_LOG_KEEP`] entries) and at most
//!   one numbered chunk of the zstd-compressed frozen galaxy.
//! - Galaxy delivery is reliable by repetition: a [`GalaxySender`] on the host
//!   keeps cycling through the chunks some guest still lacks. Guests accept
//!   chunks in any order ([`GalaxyReassembler`]) and report what they hold with
//!   a [`GcRequest::Galaxy`] (`Msg::Request` is reliable); a guest that never
//!   reports keeps being sent chunks, so lost frames, coalesced frames and late
//!   joiners all converge. The chunk count is capped before anything is
//!   decompressed ([`MAX_GALAXY_CHUNKS`] x [`MAX_GALAXY_CHUNK_BYTES`]).
//! - Commanders submit closed [`galactic::GcAction`]s as [`GcRequest::Action`]
//!   under [`net::msg::MAX_REQUEST`] (4 KiB). The host accepts one only from
//!   the machine holding the commander seat of the side it concerns
//!   ([`GcLanHost::authorize`]): the active side's for a turn action, the
//!   card's side for [`galactic::GcAction::PlayCard`].
//! - Each side's commander is its lowest-numbered seated human; a side with
//!   no human is the AI's. A leaving machine's seats are removed and command
//!   passes on the same rule.
//! - Late joiners lacking a battle's map are benched ([`peer_can_play_battle`])
//!   without altering the session galaxy.
//! - Guests keep a solo-loadable fork copy of the latest state
//!   ([`save_peer_fork_copy`]), one file per host and campaign.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use galactic::{
    write_save, BattleResult, Galaxy, GcAction, GcBattle, GcHeader, GcMutableState, GcState,
    SideController, STATE_FORMAT_VERSION,
};
use manifest::galactic::MapRef;
use serde::{Deserialize, Serialize};

use super::ContentManifest;

/// Maximum raw compressed bytes per galaxy chunk. Sent as hex (two characters
/// a byte), so a chunk costs 16 KiB of the lobby state's 64 KiB beside the
/// mutable state and the Instant Action screen.
pub const MAX_GALAXY_CHUNK_BYTES: usize = 8 * 1024;

/// Most chunks a galaxy may take: 2 MiB compressed. A guest refuses a larger
/// count before it stores or decompresses anything.
pub const MAX_GALAXY_CHUNKS: u16 = 256;

/// Battle log entries kept in the state sent over the wire. The log is for the
/// end screen only (the rules never read it); the whole log's tally goes with
/// it ([`GcLogTally`]) so the end screen's counts stay right.
pub const LAN_LOG_KEEP: usize = 32;

/// The opt-in for LAN Galactic Conquest: the lobby offers it only when this is `1`.
pub const LAN_GC_ENV: &str = "OPENBF_LAN_GC";

/// Whether `OPENBF_LAN_GC`'s value opts in: only `1` does.
pub fn lan_gc_flag(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Whether LAN Galactic Conquest is offered, from the environment.
pub fn lan_gc_enabled() -> bool {
    lan_gc_flag(std::env::var(LAN_GC_ENV).ok().as_deref())
}

/// The GC side that won a LAN battle. With no outcome the round was ended
/// early, which counts as a loss for the side of the seat that ended it
/// (`quitter_side`, the host's side: a guest cannot end a LAN round), as a
/// quit does in single player; with no such side, mission team 0's side
/// loses, as single player falls back to.
pub fn lan_battle_winner(
    winning_team: Option<u8>,
    gc_side_for_team: [u8; 2],
    quitter_side: Option<u8>,
) -> u8 {
    match winning_team {
        Some(t) => gc_side_for_team.get(usize::from(t)).copied().unwrap_or(0),
        None => 1 - quitter_side.unwrap_or(gc_side_for_team[0]).min(1),
    }
}

/// Zstd compression level for galaxy chunks.
const ZSTD_LEVEL: i32 = 3;

/// Upper bound on the decompressed `Galaxy` RON, against malformed input.
const MAX_DECOMPRESSED_GALAXY_BYTES: usize = 8 * 1024 * 1024;

/// Convert a [`ContentManifest`] (typically the host's [`ContentManifest::intersect`])
/// into the [`BTreeSet<MapRef>`] expected by [`galactic::Galaxy::build`].
///
/// Recognizes:
/// - Stock BF1 keys (`bf1_<code>` and legacy `tat1`) when `games` allows `"bf1"`.
/// - Stock BF2 keys (`bf2_<code>` and legacy `tat2`) when `games` allows `"bf2"`.
/// - Mod map keys (`mod_<mod_id>__<code>` or `mod:<mod_id>:<code>`) when `active_mods`
///   is empty or contains `<mod_id>`.
pub fn installed_maps_from_content(manifest: &ContentManifest) -> BTreeSet<MapRef> {
    let game_allowed = |g: &str| -> bool {
        manifest.games.is_empty() || manifest.games.iter().any(|x| x.eq_ignore_ascii_case(g))
    };
    let mod_allowed = |mod_id: &str| -> bool {
        manifest.active_mods.is_empty() || manifest.active_mods.iter().any(|(id, _)| id == mod_id)
    };
    let stock = |game: &str, code: &str| MapRef {
        game: game.to_owned(),
        code: code.to_ascii_lowercase(),
    };

    let mut out = BTreeSet::new();
    for raw_key in &manifest.maps {
        let key = raw_key.trim();
        if let Some(code) = key.strip_prefix("bf1_") {
            if !code.is_empty() && game_allowed("bf1") {
                out.insert(stock("bf1", code));
            }
        } else if let Some(code) = key.strip_prefix("bf2_") {
            if !code.is_empty() && game_allowed("bf2") {
                out.insert(stock("bf2", code));
            }
        } else if key.eq_ignore_ascii_case("tat1") {
            if game_allowed("bf1") {
                out.insert(stock("bf1", "tat1"));
            }
        } else if key.eq_ignore_ascii_case("tat2") {
            if game_allowed("bf2") {
                out.insert(stock("bf2", "tat2"));
            }
        } else if let Some(rest) = key.strip_prefix("mod_") {
            if let Some((mod_id, code)) = rest.split_once("__") {
                if !mod_id.is_empty() && !code.is_empty() && mod_allowed(mod_id) {
                    out.insert(MapRef {
                        game: format!("mod:{mod_id}"),
                        code: code.to_ascii_lowercase(),
                    });
                }
            }
        } else if let Some(rest) = key.strip_prefix("mod:") {
            if let Some((mod_id, code)) = rest.split_once(':') {
                if !mod_id.is_empty() && !code.is_empty() && mod_allowed(mod_id) {
                    out.insert(MapRef {
                        game: format!("mod:{mod_id}"),
                        code: code.to_ascii_lowercase(),
                    });
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------

/// Where a LAN campaign stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcLanPhase {
    /// The host is on the setup screens; nothing to show yet.
    #[default]
    Setup,
    /// Every seat picks a side on the sides screen and readies; the host
    /// starts once every seat is ready.
    Sides,
    /// The galaxy screens and battles.
    Playing,
}

/// One seated human of a LAN campaign.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcLanSeat {
    /// The lobby slot (`HumanSeat::slot`).
    pub slot: u8,
    /// The machine's first slot (its connection); the host's is 0.
    pub machine: u8,
    pub name: String,
    /// GC side 0 or 1.
    pub side: u8,
    /// The seat pressed Select on the sides screen (its side is then fixed).
    pub ready: bool,
}

/// The whole battle log's counts, beside the cut log on the wire.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcLogTally {
    pub battles: u32,
    pub wins: [u32; 2],
}

impl GcLogTally {
    pub fn of(state: &GcState) -> Self {
        let mut t = Self {
            battles: state.log.len() as u32,
            wins: [0, 0],
        };
        for e in &state.log {
            t.wins[usize::from(e.winner.min(1))] += 1;
        }
        t
    }
}

/// One numbered piece of the compressed galaxy, hex encoded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalaxyChunk {
    pub index: u16,
    pub data: String,
}

/// The Galactic Conquest part of the host's lobby state (module rules).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GcEnvelope {
    pub phase: GcLanPhase,
    /// The frozen galaxy's digest and chunk count (empty and 0 in `Setup`).
    pub digest: String,
    pub chunks: u16,
    /// At most one galaxy chunk, for a guest that still lacks it.
    pub chunk: Option<GalaxyChunk>,
    pub seats: Vec<GcLanSeat>,
    /// Bumped on every applied change (diagnostic; the state is whole anyway).
    pub seq: u32,
    /// The latest mutable state, its log cut to [`LAN_LOG_KEEP`].
    pub state: Option<Box<GcMutableState>>,
    pub tally: GcLogTally,
    /// Which sides chose their battle card for the pending battle.
    pub card_picked: [bool; 2],
    /// The last battle's result and its number: every guest shows it once,
    /// after the round's own stats pages and ready check.
    pub result: Option<(u32, BattleResult)>,
}

impl GcEnvelope {
    /// The host is still on the setup screens.
    pub fn setup() -> Self {
        Self {
            phase: GcLanPhase::Setup,
            digest: String::new(),
            chunks: 0,
            chunk: None,
            seats: Vec::new(),
            seq: 0,
            state: None,
            tally: GcLogTally::default(),
            card_picked: [false, false],
            result: None,
        }
    }
}

/// The mutable state as it goes over the wire: the whole state but the frozen
/// galaxy, the battle log cut to its last [`LAN_LOG_KEEP`] entries, and the
/// whole log's tally.
pub fn wire_state(state: &GcState) -> (GcMutableState, GcLogTally) {
    let mut m = state.to_mutable();
    let cut = m.log.len().saturating_sub(LAN_LOG_KEEP);
    m.log.drain(..cut);
    (m, GcLogTally::of(state))
}

/// What a guest sends the host in `Msg::Request` (all under 4 KiB).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcRequest {
    /// A commander's action (turn, purchase or card pick).
    GcAction(GcAction),
    /// The galaxy this guest holds or is gathering, and the chunks it still
    /// lacks (empty: it has the whole galaxy). Capped at
    /// [`GcRequest::MAX_MISSING`] entries; the host sends any chunk it lacks.
    GcGalaxy { digest: String, missing: Vec<u16> },
    /// One of the guest machine's own seats picks a side on the sides screen,
    /// and whether it is ready.
    GcSide { slot: u8, side: u8, ready: bool },
}

impl GcRequest {
    pub const MAX_MISSING: usize = 64;

    /// JSON under [`net::msg::MAX_REQUEST`]; its variant names differ from
    /// every [`super::GameRequest`]'s, so neither decodes as the other.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).context("encode GcRequest")?;
        if bytes.len() > net::msg::MAX_REQUEST {
            bail!(
                "encoded GcRequest size {} exceeds MAX_REQUEST ({})",
                bytes.len(),
                net::msg::MAX_REQUEST
            );
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > net::msg::MAX_REQUEST {
            bail!(
                "GcRequest size {} exceeds MAX_REQUEST ({})",
                bytes.len(),
                net::msg::MAX_REQUEST
            );
        }
        serde_json::from_slice(bytes).context("decode GcRequest")
    }
}

// ---------------------------------------------------------------------------
// Galaxy chunks
// ---------------------------------------------------------------------------

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[usize::from(b >> 4)] as char);
        s.push(DIGITS[usize::from(b & 15)] as char);
    }
    s
}

fn hex_decode(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        bail!("odd hex length {}", s.len());
    }
    let digit = |c: u8| -> Result<u8> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => bail!("bad hex digit {c}"),
        }
    };
    s.as_bytes()
        .chunks(2)
        .map(|p| Ok((digit(p[0])? << 4) | digit(p[1])?))
        .collect()
}

/// Compress `galaxy` with zstd and split it into numbered chunks.
pub fn galaxy_chunks(galaxy: &Galaxy) -> Result<Vec<GalaxyChunk>> {
    let ron_str = ron::to_string(galaxy).context("serialize galaxy to RON")?;
    let compressed =
        zstd::bulk::compress(ron_str.as_bytes(), ZSTD_LEVEL).context("compress galaxy")?;
    let slices: Vec<&[u8]> = compressed.chunks(MAX_GALAXY_CHUNK_BYTES).collect();
    if slices.is_empty() || slices.len() > usize::from(MAX_GALAXY_CHUNKS) {
        bail!(
            "galaxy needs {} chunks (at most {MAX_GALAXY_CHUNKS})",
            slices.len()
        );
    }
    Ok(slices
        .into_iter()
        .enumerate()
        .map(|(i, s)| GalaxyChunk {
            index: i as u16,
            data: hex_encode(s),
        })
        .collect())
}

/// The host's galaxy delivery (module rules): which chunks each guest
/// machine still lacks, and the next one to send.
#[derive(Clone, Debug)]
pub struct GalaxySender {
    digest: String,
    chunks: Vec<GalaxyChunk>,
    /// Per guest machine, the chunks it still lacks.
    need: BTreeMap<u8, BTreeSet<u16>>,
    /// The last index sent, for the round robin.
    cursor: u16,
    /// The chunk in the lobby state now, and since when ([`Self::chunk_at`]).
    held: Option<(GalaxyChunk, f64)>,
}

impl GalaxySender {
    pub fn new(galaxy: &Galaxy) -> Result<Self> {
        Ok(Self {
            digest: galaxy.digest.clone(),
            chunks: galaxy_chunks(galaxy)?,
            need: BTreeMap::new(),
            cursor: u16::MAX,
            held: None,
        })
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn total(&self) -> u16 {
        self.chunks.len() as u16
    }

    fn all(&self) -> BTreeSet<u16> {
        (0..self.total()).collect()
    }

    /// A guest machine joined (or rejoined): it needs every chunk until it says otherwise.
    pub fn add_machine(&mut self, machine: u8) {
        let all = self.all();
        self.need.insert(machine, all);
    }

    pub fn remove_machine(&mut self, machine: u8) {
        self.need.remove(&machine);
    }

    /// A guest's [`GcRequest::GcGalaxy`]. Another digest means it holds an
    /// older galaxy: it needs all of this one. A guest the host did not know
    /// is added.
    pub fn on_report(&mut self, machine: u8, digest: &str, missing: &[u16]) {
        let need = if digest != self.digest {
            self.all()
        } else {
            let total = self.total();
            missing.iter().copied().filter(|&i| i < total).collect()
        };
        self.need.insert(machine, need);
    }

    /// Whether every known guest holds the whole galaxy.
    pub fn complete(&self) -> bool {
        self.need.values().all(BTreeSet::is_empty)
    }

    /// The chunk to put in this frame's lobby state. One chunk stays for
    /// [`Self::HOLD_S`], longer than the net core's 100 ms lobby interval, so
    /// every chunk in the rotation is sent at least once (the lobby channel is
    /// reliable but keeps only the latest state); then the next one some
    /// guest lacks.
    pub fn chunk_at(&mut self, now_s: f64) -> Option<GalaxyChunk> {
        let still_wanted = |s: &Self, i: u16| s.need.values().any(|n| n.contains(&i));
        if let Some((chunk, since)) = &self.held {
            if now_s - since < Self::HOLD_S && still_wanted(self, chunk.index) {
                return Some(chunk.clone());
            }
        }
        let next = self.next_chunk();
        self.held = next.clone().map(|c| (c, now_s));
        next
    }

    /// How long one chunk stays in the lobby state.
    pub const HOLD_S: f64 = 0.15;

    /// The next chunk some guest lacks, round robin from the last one sent.
    pub fn next_chunk(&mut self) -> Option<GalaxyChunk> {
        let wanted: BTreeSet<u16> = self.need.values().flatten().copied().collect();
        let next = wanted
            .range(self.cursor.wrapping_add(1)..)
            .next()
            .or_else(|| wanted.iter().next())
            .copied()?;
        self.cursor = next;
        self.chunks.get(usize::from(next)).cloned()
    }
}

/// Gathers galaxy chunks in any order and checks the result against its digest.
#[derive(Clone, Debug, Default)]
pub struct GalaxyReassembler {
    digest: String,
    parts: Vec<Option<Vec<u8>>>,
}

impl GalaxyReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// The digest being gathered ("" before the first envelope).
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// The chunk indices still missing.
    pub fn missing(&self) -> Vec<u16> {
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_none())
            .map(|(i, _)| i as u16)
            .collect()
    }

    /// Start (or keep) gathering galaxy `digest` of `total` chunks. A count
    /// past [`MAX_GALAXY_CHUNKS`] is refused before anything is stored.
    pub fn expect(&mut self, digest: &str, total: u16) -> Result<()> {
        if total == 0 || total > MAX_GALAXY_CHUNKS {
            bail!("galaxy chunk count {total} out of range (1..={MAX_GALAXY_CHUNKS})");
        }
        if self.digest != digest || self.parts.len() != usize::from(total) {
            self.digest = digest.to_owned();
            self.parts = vec![None; usize::from(total)];
        }
        Ok(())
    }

    /// Store `chunk` of the galaxy being gathered; once every chunk is here,
    /// decompress (capped), parse and check the galaxy's own and announced
    /// digest. `Ok(Some(galaxy))` exactly once per galaxy.
    pub fn push(&mut self, chunk: &GalaxyChunk) -> Result<Option<Galaxy>> {
        let i = usize::from(chunk.index);
        if i >= self.parts.len() {
            bail!(
                "galaxy chunk {} out of bounds for total {}",
                chunk.index,
                self.parts.len()
            );
        }
        if chunk.data.len() > MAX_GALAXY_CHUNK_BYTES * 2 {
            bail!(
                "galaxy chunk {} too large ({} hex)",
                chunk.index,
                chunk.data.len()
            );
        }
        if self.parts[i].is_some() {
            return Ok(None);
        }
        self.parts[i] = Some(hex_decode(&chunk.data)?);
        if self.parts.iter().any(Option::is_none) {
            return Ok(None);
        }
        let compressed: Vec<u8> = self.parts.iter().flatten().flatten().copied().collect();
        let expected = std::mem::take(&mut self.digest);
        self.parts.clear();
        let decompressed = zstd::bulk::decompress(&compressed, MAX_DECOMPRESSED_GALAXY_BYTES)
            .context("decompress reassembled galaxy")?;
        let ron_str =
            std::str::from_utf8(&decompressed).context("reassembled galaxy is not valid UTF-8")?;
        let galaxy: Galaxy =
            ron::from_str(ron_str).context("deserialize reassembled galaxy RON")?;
        let computed = galaxy
            .compute_digest()
            .map_err(|e| anyhow!("compute galaxy digest: {e}"))?;
        if computed != galaxy.digest {
            bail!(
                "galaxy internal SHA-256 digest mismatch: computed {computed}, field {}",
                galaxy.digest
            );
        }
        if computed != expected {
            bail!("galaxy SHA-256 digest mismatch: computed {computed}, announced {expected}");
        }
        Ok(Some(galaxy))
    }
}

// ---------------------------------------------------------------------------
// Authority
// ---------------------------------------------------------------------------

/// Late-joiner / resume bench check (§4.9): returns `true` iff `peer_content`
/// has the map required for `battle`.
pub fn peer_can_play_battle(peer_content: &ContentManifest, battle: &GcBattle) -> bool {
    installed_maps_from_content(peer_content).contains(&battle.map)
}

/// User-facing bench notice when a peer lacks the map for a queued GC battle (§4.9).
pub fn bench_notice_text(battle: &GcBattle) -> String {
    format!(
        "you do not have {}_{}; you join the next round",
        battle.map.game, battle.map.code
    )
}

/// A side's commander among `seats`: its lowest-numbered seated human.
pub fn commander_seat(seats: &[GcLanSeat], side: u8) -> Option<&GcLanSeat> {
    seats
        .iter()
        .filter(|s| s.side == side.min(1))
        .min_by_key(|s| s.slot)
}

/// The host's seat table and command rule (module rules). The state itself
/// is the caller's: this only decides who commands and who may act.
#[derive(Clone, Debug, Default)]
pub struct GcLanHost {
    seats: Vec<GcLanSeat>,
}

impl GcLanHost {
    pub fn new(seats: Vec<GcLanSeat>) -> Self {
        let mut h = Self { seats: Vec::new() };
        for s in seats {
            h.seat(s);
        }
        h
    }

    pub fn seats(&self) -> &[GcLanSeat] {
        &self.seats
    }

    /// Seat (or move) one human; seats stay sorted by slot.
    pub fn seat(&mut self, seat: GcLanSeat) {
        let seat = GcLanSeat {
            side: seat.side.min(1),
            ..seat
        };
        match self.seats.iter_mut().find(|s| s.slot == seat.slot) {
            Some(s) => *s = seat,
            None => self.seats.push(seat),
        }
        self.seats.sort_by_key(|s| s.slot);
    }

    /// Move `slot` to `side`; `false` if it is not seated or is ready (a ready
    /// seat's side is fixed until it deselects).
    pub fn set_side(&mut self, slot: u8, side: u8) -> bool {
        match self.seats.iter_mut().find(|s| s.slot == slot && !s.ready) {
            Some(s) => {
                s.side = side.min(1);
                true
            }
            None => false,
        }
    }

    /// Ready or deselect `slot`; `false` if it is not seated.
    pub fn set_ready(&mut self, slot: u8, ready: bool) -> bool {
        match self.seats.iter_mut().find(|s| s.slot == slot) {
            Some(s) => {
                s.ready = ready;
                true
            }
            None => false,
        }
    }

    /// Machine `machine`'s pick for one of its own seats: deselect, move, then
    /// ready, in that order. `false` if the seat is not that machine's.
    pub fn pick(&mut self, machine: u8, slot: u8, side: u8, ready: bool) -> bool {
        if !self
            .seats
            .iter()
            .any(|s| s.slot == slot && s.machine == machine)
        {
            return false;
        }
        if !ready {
            self.set_ready(slot, false);
        }
        self.set_side(slot, side);
        self.set_ready(slot, ready)
    }

    /// The sides screen opens: nobody is ready.
    pub fn clear_ready(&mut self) {
        for s in &mut self.seats {
            s.ready = false;
        }
    }

    /// Every seated human is ready: the host may start.
    pub fn all_ready(&self) -> bool {
        !self.seats.is_empty() && self.seats.iter().all(|s| s.ready)
    }

    /// A machine left: its seats go; returns the sides they were on.
    pub fn remove_machine(&mut self, machine: u8) -> BTreeSet<u8> {
        let sides = self
            .seats
            .iter()
            .filter(|s| s.machine == machine)
            .map(|s| s.side)
            .collect();
        self.seats.retain(|s| s.machine != machine);
        sides
    }

    /// One player left (a further local on a guest, or the machine's own
    /// slot): its seat goes; returns the side it was on.
    pub fn remove_slot(&mut self, slot: u8) -> Option<u8> {
        let side = self.side_of(slot)?;
        self.seats.retain(|s| s.slot != slot);
        Some(side)
    }

    /// The side a seat is on.
    pub fn side_of(&self, slot: u8) -> Option<u8> {
        self.seats.iter().find(|s| s.slot == slot).map(|s| s.side)
    }

    /// The commander slot of each side: its lowest-numbered seated human.
    pub fn commanders(&self) -> [Option<u8>; 2] {
        [0, 1].map(|side| commander_seat(&self.seats, side).map(|s| s.slot))
    }

    /// A side's commander seat, if a human commands it.
    pub fn commander_seat(&self, side: u8) -> Option<&GcLanSeat> {
        commander_seat(&self.seats, side)
    }

    /// Write the command rule into `state`: each side's controller is its
    /// commander's slot, or the AI; `state.seats` records every seated name.
    pub fn apply_controllers(&self, state: &mut GcState) {
        for (i, cmd) in self.commanders().into_iter().enumerate() {
            state.sides[i].controller = match cmd {
                Some(slot) => SideController::LanCommander(u64::from(slot)),
                None => SideController::Ai,
            };
        }
        for s in &self.seats {
            state.seats.insert(s.name.clone(), s.side);
        }
    }

    /// Whether machine `machine` may submit `action` now: it must hold the
    /// commander seat of the active side (a turn action) or of the card's
    /// side ([`GcAction::PlayCard`]).
    pub fn authorize(&self, state: &GcState, machine: u8, action: &GcAction) -> Result<()> {
        let side = match action {
            GcAction::PlayCard { side, .. } => {
                if *side > 1 {
                    bail!("invalid side {side} in PlayCard");
                }
                *side
            }
            _ => state.active_side,
        };
        match self.commander_seat(side) {
            Some(s) if s.machine == machine => Ok(()),
            Some(s) => bail!("side {side} is commanded by {} (slot {})", s.name, s.slot),
            None => bail!("side {side} is the AI's"),
        }
    }
}

// ---------------------------------------------------------------------------
// Guest side
// ---------------------------------------------------------------------------

/// What a new envelope changed on a guest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PeerUpdate {
    /// The whole galaxy arrived with this envelope.
    pub galaxy: bool,
    /// A state this guest can show (galaxy and state agree).
    pub state: bool,
}

/// A guest's view of the host's campaign: the galaxy being gathered or held,
/// and the latest envelope.
#[derive(Clone, Debug)]
pub struct GcLanPeer {
    reassembler: GalaxyReassembler,
    galaxy: Option<Galaxy>,
    envelope: Option<GcEnvelope>,
    build_id: String,
    /// When the last report went, and what it said.
    reported: Option<(f64, String, usize)>,
}

impl GcLanPeer {
    /// How often a guest repeats its galaxy report while the host still sends chunks.
    pub const REPORT_EVERY_S: f64 = 1.0;

    pub fn new(build_id: impl Into<String>) -> Self {
        Self {
            reassembler: GalaxyReassembler::new(),
            galaxy: None,
            envelope: None,
            build_id: build_id.into(),
            reported: None,
        }
    }

    pub fn galaxy(&self) -> Option<&Galaxy> {
        self.galaxy.as_ref()
    }

    pub fn envelope(&self) -> Option<&GcEnvelope> {
        self.envelope.as_ref()
    }

    /// The galaxy this guest holds matches the host's.
    pub fn has_galaxy(&self) -> bool {
        match (&self.galaxy, &self.envelope) {
            (Some(g), Some(e)) => g.digest == e.digest,
            _ => false,
        }
    }

    /// Take one envelope from the host's lobby state.
    pub fn on_envelope(&mut self, env: GcEnvelope) -> Result<PeerUpdate> {
        let mut up = PeerUpdate::default();
        if env.phase != GcLanPhase::Setup && !env.digest.is_empty() {
            let held = self.galaxy.as_ref().is_some_and(|g| g.digest == env.digest);
            if !held {
                self.reassembler.expect(&env.digest, env.chunks)?;
                if let Some(chunk) = &env.chunk {
                    if let Some(galaxy) = self.reassembler.push(chunk)? {
                        self.galaxy = Some(galaxy);
                        up.galaxy = true;
                    }
                }
            }
        }
        if let (Some(st), Some(g)) = (&env.state, &self.galaxy) {
            if st.galaxy_digest != g.digest {
                // Still gathering this campaign's galaxy: nothing to show yet.
            } else {
                up.state = true;
            }
        }
        self.envelope = Some(env);
        Ok(up)
    }

    /// The report to send now, if one is due: whenever what this guest holds
    /// changed, and every [`Self::REPORT_EVERY_S`] while the host still sends
    /// chunks (a lost report or a host that restarted its delivery).
    pub fn due_report(&mut self, now_s: f64) -> Option<GcRequest> {
        let env = self.envelope.as_ref()?;
        if env.phase == GcLanPhase::Setup || env.digest.is_empty() {
            return None;
        }
        let (digest, missing) = if self.has_galaxy() {
            (env.digest.clone(), Vec::new())
        } else {
            let mut m = self.reassembler.missing();
            if self.reassembler.digest() != env.digest {
                m = (0..env.chunks).collect();
            }
            (env.digest.clone(), m)
        };
        let changed = self
            .reported
            .as_ref()
            .is_none_or(|(_, d, n)| *d != digest || *n != missing.len());
        let repeat = env.chunk.is_some()
            && self
                .reported
                .as_ref()
                .is_none_or(|(t, _, _)| now_s - t >= Self::REPORT_EVERY_S);
        if !(changed || repeat) {
            return None;
        }
        self.reported = Some((now_s, digest.clone(), missing.len()));
        let mut missing = missing;
        missing.truncate(GcRequest::MAX_MISSING);
        Some(GcRequest::GcGalaxy { digest, missing })
    }

    /// The full state from the held galaxy and the latest envelope.
    pub fn snapshot_state(&self) -> Result<GcState> {
        let galaxy = self
            .galaxy
            .as_ref()
            .ok_or_else(|| anyhow!("peer has not received a Galaxy yet"))?;
        let m = self
            .envelope
            .as_ref()
            .and_then(|e| e.state.as_deref())
            .ok_or_else(|| anyhow!("peer has not received a GcMutableState yet"))?;
        state_from_parts(galaxy, m, &self.build_id)
    }

    /// Save the current snapshot as a solo-loadable fork copy, with
    /// `own_side` (this machine's GC side) as the local player.
    pub fn save_fork_copy(
        &self,
        dir: &Path,
        origin_host_name: &str,
        own_side: Option<u8>,
    ) -> Result<PathBuf> {
        let state = self.snapshot_state()?;
        save_peer_fork_copy(dir, origin_host_name, &state, own_side)
    }
}

/// A full [`GcState`] from a galaxy and a host's mutable snapshot, refusing a
/// snapshot of another galaxy or with impossible sides.
pub fn state_from_parts(galaxy: &Galaxy, m: &GcMutableState, build_id: &str) -> Result<GcState> {
    if m.galaxy_digest != galaxy.digest {
        bail!(
            "state galaxy_digest {} does not match galaxy {}",
            m.galaxy_digest,
            galaxy.digest
        );
    }
    let m = m.clone();
    let state = GcState {
        header: GcHeader {
            format: STATE_FORMAT_VERSION,
            build_id: build_id.to_owned(),
            galaxy_digest: galaxy.digest.clone(),
        },
        galaxy: galaxy.clone(),
        setup: m.setup,
        rng: m.rng,
        turn: m.turn,
        active_side: m.active_side,
        sides: m.sides,
        sites: m.sites,
        fleets: m.fleets,
        space_recent: m.space_recent,
        pending: m.pending,
        winner: m.winner,
        log: m.log,
        seats: m.seats,
    };
    // A host snapshot naming side 2 would panic the rules later; refuse it here.
    state.check_side_indices().map_err(|e| anyhow!(e))?;
    Ok(state)
}

/// The file name of a guest's fork copy of `state` from host `origin`: one per
/// host and campaign, so a long campaign keeps one file.
pub fn fork_save_id(origin_host_name: &str, state: &GcState) -> String {
    let campaign = match &state.setup.kind {
        galactic::GcSetupKind::Scenario(id) => id.clone(),
        galactic::GcSetupKind::Custom(c) => format!("custom_{}", c.era),
    };
    format!(
        "lan_{}_{}",
        sanitize_origin_slug(origin_host_name),
        sanitize_origin_slug(&campaign)
    )
}

/// Write a hybrid guest fork copy of `state` under `dir` that loads solo via
/// [`galactic::read_save`] (§4.9, decision D11).
///
/// The guest's own side (`own_side`) becomes `Local(vec![0])` and any other
/// [`SideController::LanCommander`] becomes `Ai`, so it continues offline as a
/// new campaign. A guest on no known side keeps the side whose turn it is.
pub fn save_peer_fork_copy(
    dir: &Path,
    origin_host_name: &str,
    state: &GcState,
    own_side: Option<u8>,
) -> Result<PathBuf> {
    let mut forked = state.clone();
    let human_side = usize::from(own_side.unwrap_or(forked.active_side).min(1));
    for (idx, side) in forked.sides.iter_mut().enumerate() {
        if idx == human_side {
            side.controller = SideController::Local(vec![0]);
        } else if matches!(side.controller, SideController::LanCommander(_)) {
            side.controller = SideController::Ai;
        }
    }
    let path = dir.join(format!(
        "{}.{}",
        fork_save_id(origin_host_name, &forked),
        galactic::save::SAVE_EXTENSION
    ));
    write_save(&path, &forked).map_err(|e| anyhow!("write peer fork save: {e}"))?;
    Ok(path)
}

fn sanitize_origin_slug(origin: &str) -> String {
    let slug: String = origin
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .take(24)
        .collect();
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "host".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
#[path = "gc_tests.rs"]
mod tests;
