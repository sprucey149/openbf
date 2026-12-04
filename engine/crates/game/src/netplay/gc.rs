//! Galactic Conquest LAN transport, chunking, content intersection, and hybrid
//! peer saves (`analysis/plan/GALACTIC_CONQUEST.md` §4.9, §7 P7).
//!
//! Rules:
//! - The host builds the session [`galactic::Galaxy`] from the intersection of
//!   every seated peer's [`ContentManifest`] via [`installed_maps_from_content`].
//! - The frozen `Galaxy` is zstd-compressed and split into numbered
//!   [`GcLobbyMessage::GalaxyChunk`] frames so every frame fits well under
//!   [`net::msg::MAX_LOBBY`] (64 KiB) even for a maximum-size galaxy (18 stock
//!   bodies + 141 mod bodies).
//! - After each applied action, the host sends only [`GcLobbyMessage::State`]
//!   (the mutable state without the frozen galaxy), fitting in a single payload
//!   under [`net::msg::MAX_LOBBY`].
//! - Commanders submit closed [`galactic::GcAction`] requests encoded under
//!   [`net::msg::MAX_REQUEST`] (4 KiB). Only the active side's commander (or
//!   either side's commander for [`galactic::GcAction::PlayCard`]) is accepted.
//! - Late joiners lacking a battle's map are benched ([`peer_can_play_battle`])
//!   without altering the session galaxy.
//! - Leaving peers hand command to the next lowest-numbered human on their side,
//!   or fall back to [`galactic::SideController::Ai`].
//! - Peers can save a read-only hybrid fork copy ([`save_peer_fork_copy`]) that
//!   loads solo via [`galactic::read_save`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use galactic::{
    apply, apply_outcome, write_save, ActionEffect, BattleResult, Galaxy, GcAction, GcBattle,
    GcHeader, GcMutableState, GcOutcome, GcState, SideController, STATE_FORMAT_VERSION,
};
use manifest::galactic::MapRef;
use serde::{Deserialize, Serialize};

use super::ContentManifest;

/// Maximum raw compressed bytes per [`GcLobbyMessage::GalaxyChunk`].
///
/// Sized at 12 KiB so that even worst-case JSON array-of-u8 serialization
/// (~4 bytes per raw byte + envelope overhead) stays well below
/// [`net::msg::MAX_LOBBY`] (64 KiB).
pub const MAX_GALAXY_CHUNK_BYTES: usize = 12 * 1024;

/// Zstd compression level for galaxy chunks and lobby envelopes.
const ZSTD_LEVEL: i32 = 3;

/// Upper bound on decompressed `Galaxy` RON payload to guard against malformed inputs.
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
        manifest.active_mods.is_empty()
            || manifest.active_mods.iter().any(|(id, _)| id == mod_id)
    };

    let mut out = BTreeSet::new();
    for raw_key in &manifest.maps {
        let key = raw_key.trim();
        if let Some(code) = key.strip_prefix("bf1_") {
            if !code.is_empty() && game_allowed("bf1") {
                out.insert(MapRef {
                    game: "bf1".to_owned(),
                    code: code.to_ascii_lowercase(),
                });
            }
        } else if let Some(code) = key.strip_prefix("bf2_") {
            if !code.is_empty() && game_allowed("bf2") {
                out.insert(MapRef {
                    game: "bf2".to_owned(),
                    code: code.to_ascii_lowercase(),
                });
            }
        } else if key.eq_ignore_ascii_case("tat1") {
            if game_allowed("bf1") {
                out.insert(MapRef {
                    game: "bf1".to_owned(),
                    code: "tat1".to_owned(),
                });
            }
        } else if key.eq_ignore_ascii_case("tat2") {
            if game_allowed("bf2") {
                out.insert(MapRef {
                    game: "bf2".to_owned(),
                    code: "tat2".to_owned(),
                });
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

/// Lobby-channel Galactic Conquest payload carried alongside or inside `Msg::Lobby`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GcLobbyMessage {
    /// One numbered chunk of the zstd-compressed canonical [`Galaxy`].
    GalaxyChunk {
        digest: String,
        index: u16,
        total: u16,
        data: Vec<u8>,
    },
    /// Whole mutable campaign state (without the frozen galaxy), sent after each action.
    State(GcMutableState),
}

impl GcLobbyMessage {
    /// Encode to JSON bytes and assert it fits within [`net::msg::MAX_LOBBY`].
    pub fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self).context("encode GcLobbyMessage")?;
        if bytes.len() > net::msg::MAX_LOBBY {
            bail!(
                "GcLobbyMessage size {} exceeds MAX_LOBBY ({})",
                bytes.len(),
                net::msg::MAX_LOBBY
            );
        }
        Ok(bytes)
    }

    /// Decode from JSON bytes bounded by [`net::msg::MAX_LOBBY`].
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > net::msg::MAX_LOBBY {
            bail!(
                "GcLobbyMessage size {} exceeds MAX_LOBBY ({})",
                bytes.len(),
                net::msg::MAX_LOBBY
            );
        }
        serde_json::from_slice(bytes).context("decode GcLobbyMessage")
    }
}

/// Compress `galaxy` with zstd and split it into [`GcLobbyMessage::GalaxyChunk`]s,
/// each guaranteed to encode under [`net::msg::MAX_LOBBY`].
pub fn chunk_galaxy(galaxy: &Galaxy) -> Result<Vec<GcLobbyMessage>> {
    let ron_str = ron::to_string(galaxy).context("serialize galaxy to RON")?;
    let compressed =
        zstd::bulk::compress(ron_str.as_bytes(), ZSTD_LEVEL).context("compress galaxy")?;

    let slices: Vec<&[u8]> = if compressed.is_empty() {
        vec![&[][..]]
    } else {
        compressed.chunks(MAX_GALAXY_CHUNK_BYTES).collect()
    };

    let total = u16::try_from(slices.len())
        .map_err(|_| anyhow!("galaxy requires too many chunks ({})", slices.len()))?;

    let mut out = Vec::with_capacity(slices.len());
    for (idx, slice) in slices.into_iter().enumerate() {
        let msg = GcLobbyMessage::GalaxyChunk {
            digest: galaxy.digest.clone(),
            index: idx as u16,
            total,
            data: slice.to_vec(),
        };
        // Sanity check that each chunk fits under MAX_LOBBY when wire-encoded.
        let encoded = msg.encode()?;
        debug_assert!(encoded.len() <= net::msg::MAX_LOBBY);
        out.push(msg);
    }
    Ok(out)
}

/// Reassembles incoming [`GcLobbyMessage::GalaxyChunk`] frames in order and
/// verifies the SHA-256 digest against [`Galaxy::digest`].
#[derive(Clone, Debug, Default)]
pub struct GalaxyReassembler {
    expected_digest: Option<String>,
    total: u16,
    next_index: u16,
    buffer: Vec<u8>,
}

impl GalaxyReassembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.expected_digest = None;
        self.total = 0;
        self.next_index = 0;
        self.buffer.clear();
    }

    /// Feed the next chunk in sequence. Returns `Ok(Some(galaxy))` once the final
    /// chunk arrives and the SHA-256 digest is verified.
    pub fn push(
        &mut self,
        digest: String,
        index: u16,
        total: u16,
        data: Vec<u8>,
    ) -> Result<Option<Galaxy>> {
        if total == 0 {
            bail!("galaxy chunk has total == 0");
        }
        if index >= total {
            bail!("galaxy chunk index {index} out of bounds for total {total}");
        }

        if index == 0 {
            self.expected_digest = Some(digest);
            self.total = total;
            self.next_index = 0;
            self.buffer.clear();
        } else {
            let Some(ref expected) = self.expected_digest else {
                bail!("received galaxy chunk {index} before chunk 0");
            };
            if expected != &digest {
                bail!(
                    "galaxy chunk digest mismatch: expected {expected}, got {digest}"
                );
            }
            if self.total != total {
                bail!(
                    "galaxy chunk total mismatch: expected {}, got {total}",
                    self.total
                );
            }
            if index != self.next_index {
                bail!(
                    "out-of-order galaxy chunk: expected index {}, got {index}",
                    self.next_index
                );
            }
        }

        self.buffer.extend_from_slice(&data);
        self.next_index += 1;

        if self.next_index < self.total {
            return Ok(None);
        }

        let expected_digest = self
            .expected_digest
            .take()
            .expect("expected_digest set on chunk 0");
        let compressed = std::mem::take(&mut self.buffer);
        self.total = 0;
        self.next_index = 0;

        let decompressed =
            zstd::bulk::decompress(&compressed, MAX_DECOMPRESSED_GALAXY_BYTES)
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
        if computed != expected_digest {
            bail!(
                "galaxy chunk SHA-256 digest mismatch: computed {computed}, announced {expected_digest}"
            );
        }

        Ok(Some(galaxy))
    }
}

/// Encode a [`GcAction`] for transport inside `net::msg::Msg::Request`.
///
/// Fails if the encoded payload would exceed [`net::msg::MAX_REQUEST`] (4 KiB).
pub fn encode_gc_action_request(action: &GcAction) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(action).context("encode GcAction")?;
    if bytes.len() > net::msg::MAX_REQUEST {
        bail!(
            "encoded GcAction size {} exceeds MAX_REQUEST ({})",
            bytes.len(),
            net::msg::MAX_REQUEST
        );
    }
    Ok(bytes)
}

/// Decode a [`GcAction`] received inside `net::msg::Msg::Request`.
pub fn decode_gc_action_request(bytes: &[u8]) -> Result<GcAction> {
    if bytes.len() > net::msg::MAX_REQUEST {
        bail!(
            "GcAction request size {} exceeds MAX_REQUEST ({})",
            bytes.len(),
            net::msg::MAX_REQUEST
        );
    }
    serde_json::from_slice(bytes).context("decode GcAction")
}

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

/// Host-side Galactic Conquest LAN session coordinator (§4.9).
///
/// Owns the authoritative [`GcState`], tracks seated human peers per side,
/// elects the lowest-numbered human peer per side as commander, validates
/// incoming [`GcAction`] requests, and handles peer disconnects.
#[derive(Clone, Debug)]
pub struct GcLanHost {
    state: GcState,
    /// Human peer IDs seated on `[side 0, side 1]`.
    side_peers: [BTreeSet<u64>; 2],
    /// Elected commander per side (lowest-numbered human peer on that side).
    commanders: [Option<u64>; 2],
}

impl GcLanHost {
    /// Create a new authoritative LAN GC host from `state` and initial seated peers.
    pub fn new(state: GcState, side_peers: [BTreeSet<u64>; 2]) -> Self {
        let mut host = Self {
            state,
            side_peers,
            commanders: [None, None],
        };
        host.recompute_commanders();
        host
    }

    pub fn state(&self) -> &GcState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut GcState {
        &mut self.state
    }

    /// Commander peer IDs for `[side 0, side 1]`.
    pub fn commanders(&self) -> [Option<u64>; 2] {
        self.commanders
    }

    /// Commander peer ID for `state.active_side`, or `None` if AI-controlled.
    pub fn active_commander(&self) -> Option<u64> {
        self.commanders
            .get(self.state.active_side as usize)
            .copied()
            .flatten()
    }

    /// Seat `peer_id` on `side` (`0` or `1`), removing it from the other side if present.
    pub fn assign_peer(&mut self, peer_id: u64, side: u8) -> Result<()> {
        if side > 1 {
            bail!("invalid GC side {side}");
        }
        self.side_peers[0].remove(&peer_id);
        self.side_peers[1].remove(&peer_id);
        self.side_peers[side as usize].insert(peer_id);
        self.recompute_commanders();
        Ok(())
    }

    /// Chunk the frozen galaxy for initial broadcast or a newly joined peer.
    pub fn galaxy_chunks(&self) -> Result<Vec<GcLobbyMessage>> {
        chunk_galaxy(&self.state.galaxy)
    }

    /// Build the per-action mutable state lobby payload.
    pub fn state_message(&self) -> GcLobbyMessage {
        GcLobbyMessage::State(self.state.to_mutable())
    }

    /// Validate authority and apply an incoming [`GcAction`] from `from_peer`.
    ///
    /// Returns the resulting [`ActionEffect`] and the updated [`GcLobbyMessage::State`]
    /// to broadcast to all peers.
    pub fn handle_action_request(
        &mut self,
        from_peer: u64,
        action: GcAction,
    ) -> Result<(ActionEffect, GcLobbyMessage)> {
        match &action {
            GcAction::PlayCard { side, .. } => {
                if *side > 1 {
                    bail!("invalid side {side} in PlayCard");
                }
                if self.commanders[*side as usize] != Some(from_peer) {
                    bail!(
                        "peer {from_peer} is not the commander of side {side} (commander: {:?})",
                        self.commanders[*side as usize]
                    );
                }
            }
            _ => {
                let active = self.state.active_side;
                if self.commanders[active as usize] != Some(from_peer) {
                    bail!(
                        "peer {from_peer} is not the active side {active} commander (commander: {:?})",
                        self.commanders[active as usize]
                    );
                }
            }
        }

        let effect = apply(&mut self.state, action).map_err(|e| anyhow!(e))?;
        Ok((effect, self.state_message()))
    }

    /// Decode a raw `Msg::Request` payload and apply it via [`Self::handle_action_request`].
    pub fn handle_action_request_bytes(
        &mut self,
        from_peer: u64,
        bytes: &[u8],
    ) -> Result<(ActionEffect, GcLobbyMessage)> {
        let action = decode_gc_action_request(bytes)?;
        self.handle_action_request(from_peer, action)
    }

    /// Apply a completed battle outcome on the host and return the broadcast state.
    pub fn apply_battle_outcome(
        &mut self,
        outcome: GcOutcome,
    ) -> Result<(BattleResult, GcLobbyMessage)> {
        let result = apply_outcome(&mut self.state, outcome).map_err(|e| anyhow!(e))?;
        Ok((result, self.state_message()))
    }

    /// Handle a peer disconnecting: removes the peer from its side and promotes
    /// the next lowest-numbered human on that side, or falls back that side to
    /// [`SideController::Ai`] if no humans remain.
    ///
    /// Returns the side index the peer belonged to, if any.
    pub fn handle_peer_disconnect(&mut self, peer_id: u64) -> Option<u8> {
        let mut left_side = None;
        for side_idx in 0u8..2 {
            if self.side_peers[side_idx as usize].remove(&peer_id) {
                left_side = Some(side_idx);
            }
        }
        if left_side.is_some() {
            self.recompute_commanders();
        }
        left_side
    }

    /// Bench check for a peer against the currently pending battle (if any).
    pub fn peer_can_play_pending(&self, peer_content: &ContentManifest) -> bool {
        let Some(battle) = galactic::next_battle(&self.state) else {
            return true;
        };
        peer_can_play_battle(peer_content, &battle)
    }

    fn recompute_commanders(&mut self) {
        for side_idx in 0..2 {
            let cmd = self.side_peers[side_idx].first().copied();
            self.commanders[side_idx] = cmd;
            self.state.sides[side_idx].controller = match cmd {
                Some(peer_id) => SideController::LanCommander(peer_id),
                None => SideController::Ai,
            };
        }
    }
}

/// Peer-side Galactic Conquest LAN receiver and hybrid fork-save writer (§4.9).
#[derive(Clone, Debug)]
pub struct GcLanPeer {
    reassembler: GalaxyReassembler,
    galaxy: Option<Galaxy>,
    latest_state: Option<GcMutableState>,
    build_id: String,
}

impl GcLanPeer {
    pub fn new(build_id: impl Into<String>) -> Self {
        Self {
            reassembler: GalaxyReassembler::new(),
            galaxy: None,
            latest_state: None,
            build_id: build_id.into(),
        }
    }

    pub fn galaxy(&self) -> Option<&Galaxy> {
        self.galaxy.as_ref()
    }

    pub fn latest_state(&self) -> Option<&GcMutableState> {
        self.latest_state.as_ref()
    }

    /// Process an incoming [`GcLobbyMessage`].
    ///
    /// Returns `Ok(true)` when either a complete `Galaxy` or a `State` snapshot
    /// was accepted, and `Ok(false)` when waiting for further galaxy chunks.
    pub fn on_lobby_message(&mut self, msg: GcLobbyMessage) -> Result<bool> {
        match msg {
            GcLobbyMessage::GalaxyChunk {
                digest,
                index,
                total,
                data,
            } => {
                if let Some(galaxy) = self.reassembler.push(digest, index, total, data)? {
                    if self
                        .latest_state
                        .as_ref()
                        .is_some_and(|s| s.galaxy_digest != galaxy.digest)
                    {
                        self.latest_state = None;
                    }
                    self.galaxy = Some(galaxy);
                    return Ok(true);
                }
                Ok(false)
            }
            GcLobbyMessage::State(mutable) => {
                let Some(ref galaxy) = self.galaxy else {
                    bail!("received GcLobbyMessage::State before Galaxy was reassembled");
                };
                if mutable.galaxy_digest != galaxy.digest {
                    bail!(
                        "state galaxy_digest {} does not match local galaxy {}",
                        mutable.galaxy_digest,
                        galaxy.digest
                    );
                }
                self.latest_state = Some(mutable);
                Ok(true)
            }
        }
    }

    /// Reconstruct a full [`GcState`] from the reassembled galaxy and latest mutable state.
    pub fn snapshot_state(&self) -> Result<GcState> {
        let galaxy = self
            .galaxy
            .as_ref()
            .ok_or_else(|| anyhow!("peer has not received a Galaxy yet"))?
            .clone();
        let mutable = self
            .latest_state
            .as_ref()
            .ok_or_else(|| anyhow!("peer has not received a GcMutableState yet"))?
            .clone();

        if mutable.galaxy_digest != galaxy.digest {
            bail!(
                "state galaxy_digest {} does not match galaxy {}",
                mutable.galaxy_digest,
                galaxy.digest
            );
        }

        let header = GcHeader {
            format: STATE_FORMAT_VERSION,
            build_id: self.build_id.clone(),
            galaxy_digest: galaxy.digest.clone(),
        };

        Ok(GcState {
            header,
            galaxy,
            setup: mutable.setup,
            rng: mutable.rng,
            turn: mutable.turn,
            active_side: mutable.active_side,
            sides: mutable.sides,
            sites: mutable.sites,
            fleets: mutable.fleets,
            space_recent: mutable.space_recent,
            pending: mutable.pending,
            winner: mutable.winner,
            log: mutable.log,
            seats: mutable.seats,
        })
    }

    /// Save the peer's current snapshot as a solo-loadable hybrid fork copy (`.gcs`).
    pub fn save_fork_copy(&self, dir: &Path, origin_host_name: &str) -> Result<PathBuf> {
        let state = self.snapshot_state()?;
        save_peer_fork_copy(dir, origin_host_name, &state)
    }
}

/// Write a read-only hybrid peer fork copy of `state` under `dir` that the peer
/// can later load solo via [`galactic::read_save`] (§4.9, decision D11).
///
/// Any [`SideController::LanCommander`] controllers are converted to a solo-playable
/// setup (active side -> `Local(vec![0])`, other side -> `Ai`) so the forked `.gcs`
/// save can be continued offline without a LAN host.
pub fn save_peer_fork_copy(
    dir: &Path,
    origin_host_name: &str,
    state: &GcState,
) -> Result<PathBuf> {
    let mut forked = state.clone();
    let human_side = usize::from(forked.active_side.min(1));
    for (idx, side) in forked.sides.iter_mut().enumerate() {
        if matches!(side.controller, SideController::LanCommander(_)) {
            side.controller = if idx == human_side {
                SideController::Local(vec![0])
            } else {
                SideController::Ai
            };
        }
    }

    let slug = sanitize_origin_slug(origin_host_name);
    let filename = format!(
        "fork_{slug}_t{}.{}",
        forked.turn,
        galactic::save::SAVE_EXTENSION
    );
    let path = dir.join(filename);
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
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use galactic::{
        actions, apply, new_game, next_battle, read_save, CustomSetup, Galaxy, GcAction,
        GcDifficulty, GcSetup, GcSetupKind, LayoutKind, SideController, VictoryRule,
    };
    use manifest::galactic::{
        AiTuning, Anchor, Body, BodyKind, BonusDef, Card, CardHint, Economy, EraDef, GalaxyDef,
        Lane, LaneEras, MapRef, Scenario, SideDef, Site, SiteMarker, SiteRole, SiteValues,
        DEFAULT_SKY_WORLD, GALAXY_FORMAT,
    };

    use super::*;

    fn make_site(game: &str, code: &str, role: SiteRole) -> Site {
        Site {
            map: MapRef {
                game: game.into(),
                code: code.into(),
            },
            role,
            marker: SiteMarker::Ring,
            values: None,
            tags: Vec::new(),
            links: None,
        }
    }

    fn test_economy() -> Economy {
        let mut units = BTreeMap::new();
        units.insert("soldier".into(), 0);
        units.insert("pilot".into(), 0);
        units.insert("assault".into(), 40);
        units.insert("sniper".into(), 60);

        let mut cards = BTreeMap::new();
        cards.insert(
            "adrenaline".into(),
            Card {
                order: 0,
                bonus: "energy_boost".into(),
                cost: 20,
                mesh: "card_adrenaline".into(),
                hints: vec![CardHint {
                    tag: "any".into(),
                    weight: 10,
                }],
            },
        );
        cards.insert(
            "bacta".into(),
            Card {
                order: 1,
                bonus: "bacta_tanks".into(),
                cost: 40,
                mesh: "card_bacta".into(),
                hints: vec![CardHint {
                    tag: "con".into(),
                    weight: 20,
                }],
            },
        );

        Economy {
            start_credits: 200,
            fleet_cost_step: 100,
            units,
            cards,
            card_slots: 3,
            site_values: SiteValues {
                victory: 50,
                defeat: 20,
                turn: 2,
            },
            base_values: SiteValues {
                victory: 100,
                defeat: 35,
                turn: 6,
            },
            space_values: SiteValues {
                victory: 30,
                defeat: 10,
                turn: 0,
            },
            hold_bonus: 2,
            base_hold_bonus: 4,
        }
    }

    fn test_bonuses() -> BTreeMap<String, BonusDef> {
        let mut bonuses = BTreeMap::new();
        let mut p1 = BTreeMap::new();
        p1.insert("stamina_mult".into(), 3000);
        bonuses.insert("energy_boost".into(), BonusDef { params: p1 });

        let mut p2 = BTreeMap::new();
        p2.insert("regen_per_sec".into(), 50);
        bonuses.insert("bacta_tanks".into(), BonusDef { params: p2 });
        bonuses
    }

    fn test_side_def(code: &str) -> SideDef {
        SideDef {
            name_key: format!("common.sides.{code}.name"),
            fleet_name_key: format!("common.sides.{code}.fleet"),
            base_name_key: format!("common.sides.{code}.base"),
            fleet_class: format!("{code}_fleet"),
            fleet_icon: format!("{code}_fleet_icon"),
            fleet_stroke: format!("{code}_fleet_stroke"),
            fleet_explosion: format!("{code}_fleet_exp"),
        }
    }

    /// Synthetic galaxy with BF2 + BF1 sites including Bespin (`bes`) and Rhen Var (`rhn`).
    fn bf1_bf2_galaxy_def() -> GalaxyDef {
        let mut bodies = BTreeMap::new();

        // Hoth (BF1 + BF2 + Space)
        let mut hot_sites = BTreeMap::new();
        hot_sites.insert("bf2.hot1".into(), make_site("bf2", "hot1", SiteRole::Ground));
        hot_sites.insert("bf1.hot1".into(), make_site("bf1", "hot1", SiteRole::Ground));
        hot_sites.insert("bf2.spa8".into(), make_site("bf2", "spa8", SiteRole::Space));
        bodies.insert(
            "hot".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Hoth".into(),
                name_key: Some("planetname.hot".into()),
                anchor: Anchor::Entity("hot".into()),
                model: Some("gal_prp_hoth".into()),
                sky_world: "hot".into(),
                hold_bonus: None,
                sites: hot_sites,
            },
        );

        // Tatooine (BF1 + BF2 + Orbital + Space)
        let mut tat_sites = BTreeMap::new();
        tat_sites.insert("bf2.tat2".into(), make_site("bf2", "tat2", SiteRole::Ground));
        tat_sites.insert("bf1.tat1".into(), make_site("bf1", "tat1", SiteRole::Ground));
        tat_sites.insert("bf2.tan1".into(), make_site("bf2", "tan1", SiteRole::Orbital));
        tat_sites.insert("bf2.spa9".into(), make_site("bf2", "spa9", SiteRole::Space));
        bodies.insert(
            "tat".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Tatooine".into(),
                name_key: Some("planetname.tat".into()),
                anchor: Anchor::Entity("tat".into()),
                model: Some("gal_prp_tatooine".into()),
                sky_world: "tat".into(),
                hold_bonus: None,
                sites: tat_sites,
            },
        );

        // Endor (BF1 + BF2)
        let mut end_sites = BTreeMap::new();
        end_sites.insert("bf2.end1".into(), make_site("bf2", "end1", SiteRole::Ground));
        end_sites.insert("bf1.end1".into(), make_site("bf1", "end1", SiteRole::Ground));
        bodies.insert(
            "end".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Endor".into(),
                name_key: Some("planetname.end".into()),
                anchor: Anchor::Entity("end".into()),
                model: Some("gal_prp_endormoon".into()),
                sky_world: "end".into(),
                hold_bonus: None,
                sites: end_sites,
            },
        );

        // Yavin 4 (BF1 + BF2 + Space)
        let mut yav_sites = BTreeMap::new();
        yav_sites.insert("bf2.yav1".into(), make_site("bf2", "yav1", SiteRole::Ground));
        yav_sites.insert("bf1.yav1".into(), make_site("bf1", "yav1", SiteRole::Ground));
        yav_sites.insert("bf2.spa1".into(), make_site("bf2", "spa1", SiteRole::Space));
        bodies.insert(
            "yav".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Yavin 4".into(),
                name_key: Some("planetname.yav".into()),
                anchor: Anchor::Entity("yav".into()),
                model: Some("gal_prp_yavin".into()),
                sky_world: "yav".into(),
                hold_bonus: None,
                sites: yav_sites,
            },
        );

        // Bespin (BF1-only)
        let mut bes_sites = BTreeMap::new();
        bes_sites.insert("bf1.bes1".into(), make_site("bf1", "bes1", SiteRole::Ground));
        bes_sites.insert("bf1.bes2".into(), make_site("bf1", "bes2", SiteRole::Ground));
        bodies.insert(
            "bes".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Bespin".into(),
                name_key: None,
                anchor: Anchor::Slot("star01".into()),
                model: None,
                sky_world: DEFAULT_SKY_WORLD.into(),
                hold_bonus: None,
                sites: bes_sites,
            },
        );

        // Rhen Var (BF1-only)
        let mut rhn_sites = BTreeMap::new();
        rhn_sites.insert("bf1.rhn1".into(), make_site("bf1", "rhn1", SiteRole::Ground));
        rhn_sites.insert("bf1.rhn2".into(), make_site("bf1", "rhn2", SiteRole::Ground));
        bodies.insert(
            "rhn".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Rhen Var".into(),
                name_key: None,
                anchor: Anchor::Slot("star16".into()),
                model: None,
                sky_world: DEFAULT_SKY_WORLD.into(),
                hold_bonus: None,
                sites: rhn_sites,
            },
        );

        // Star node
        bodies.insert(
            "star02".into(),
            Body {
                kind: BodyKind::Star,
                name: "Star 02".into(),
                name_key: None,
                anchor: Anchor::Entity("star02".into()),
                model: None,
                sky_world: DEFAULT_SKY_WORLD.into(),
                hold_bonus: None,
                sites: BTreeMap::new(),
            },
        );

        let lanes = vec![
            Lane { a: "bes".into(), b: "hot".into(), eras: LaneEras::All },
            Lane { a: "bes".into(), b: "star02".into(), eras: LaneEras::All },
            Lane { a: "end".into(), b: "star02".into(), eras: LaneEras::All },
            Lane { a: "end".into(), b: "tat".into(), eras: LaneEras::All },
            Lane { a: "hot".into(), b: "star02".into(), eras: LaneEras::All },
            Lane { a: "hot".into(), b: "tat".into(), eras: LaneEras::All },
            Lane { a: "rhn".into(), b: "yav".into(), eras: LaneEras::All },
            Lane { a: "rhn".into(), b: "end".into(), eras: LaneEras::All },
            Lane { a: "tat".into(), b: "yav".into(), eras: LaneEras::All },
            Lane { a: "end".into(), b: "yav".into(), eras: LaneEras::All },
        ];

        let mut side_defs = BTreeMap::new();
        side_defs.insert("all".into(), test_side_def("all"));
        side_defs.insert("imp".into(), test_side_def("imp"));

        let mut bases = BTreeMap::new();
        bases.insert("all".into(), "bf2.hot1".into());
        bases.insert("imp".into(), "bf2.end1".into());

        let mut starts = BTreeMap::new();
        starts.insert("all".into(), vec!["hot".into()]);
        starts.insert("imp".into(), vec!["end".into()]);

        let mut eras = BTreeMap::new();
        eras.insert(
            "gcw".into(),
            EraDef {
                sides: ["all".into(), "imp".into()],
                side_defs,
                bases,
                starts,
            },
        );

        let mut scenarios = BTreeMap::new();
        scenarios.insert(
            "all".into(),
            Scenario {
                era: "gcw".into(),
                name_key: "gc.all".into(),
                human_side: "all".into(),
                holds: vec!["hot".into()],
            },
        );

        GalaxyDef {
            format: GALAXY_FORMAT,
            scene: "bf2_gal1".into(),
            bodies,
            lanes,
            eras,
            scenarios,
            economy: test_economy(),
            bonuses: test_bonuses(),
            ai: AiTuning {
                turn_count: 1,
                fleet_score: 10,
                enemy_value_scale_permille: 1000,
                threat_scale_permille: 500,
                aggression_permille: 1000,
            },
        }
    }

    fn bf2_only_manifest() -> ContentManifest {
        ContentManifest {
            maps: [
                "bf2_hot1",
                "bf2_tat2",
                "bf2_tan1",
                "bf2_end1",
                "bf2_yav1",
                "bf2_spa1",
                "bf2_spa8",
                "bf2_spa9",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            games: ["bf2"].into_iter().map(String::from).collect(),
            addon_heroes: false,
            active_mods: Vec::new(),
            override_digest: String::new(),
            target: "linux-x86_64".into(),
        }
    }

    fn bf1_and_bf2_manifest() -> ContentManifest {
        let mut m = bf2_only_manifest();
        m.games.insert("bf1".into());
        for k in [
            "bf1_bes1",
            "bf1_bes2",
            "bf1_rhn1",
            "bf1_rhn2",
            "bf1_hot1",
            "tat1", // legacy BF1 Dune Sea key
            "bf1_end1",
            "bf1_yav1",
        ] {
            m.maps.insert(k.into());
        }
        m
    }

    fn default_setup() -> GcSetup {
        GcSetup {
            kind: GcSetupKind::Scenario("all".into()),
            victory: VictoryRule::TotalConquest,
            difficulty: GcDifficulty::Normal,
            seed: 42,
            mods: Vec::new(),
            era_mod: None,
            splitscreen: false,
        }
    }

    #[test]
    fn bf1_plus_bf2_host_intersected_with_bf2_only_peer_drops_bespin_rhen_var_and_bf1_sites() {
        let def = bf1_bf2_galaxy_def();
        let host_content = bf1_and_bf2_manifest();
        let peer_content = bf2_only_manifest();

        // Confirm host alone DOES include Bespin, Rhen Var, and BF1 sites.
        let host_maps = installed_maps_from_content(&host_content);
        let host_only_galaxy = Galaxy::build(&def, "gcw", &host_maps).expect("host galaxy");
        assert!(host_only_galaxy.bodies.contains_key("bes"));
        assert!(host_only_galaxy.bodies.contains_key("rhn"));
        assert!(host_only_galaxy.find_site("bf1.tat1").is_some());

        // Intersect host (BF1+BF2) with peer (BF2-only).
        let common = ContentManifest::intersect([&host_content, &peer_content]);
        let installed = installed_maps_from_content(&common);
        assert!(installed.iter().all(|m| m.game != "bf1"));

        let galaxy = Galaxy::build(&def, "gcw", &installed).expect("intersected galaxy");
        assert!(!galaxy.bodies.contains_key("bes"), "Bespin must be dropped");
        assert!(!galaxy.bodies.contains_key("rhn"), "Rhen Var must be dropped");
        for body in galaxy.bodies.values() {
            for (site_id, site) in &body.sites {
                assert_ne!(
                    site.map.game, "bf1",
                    "BF1 site {site_id} must not exist in intersected galaxy"
                );
            }
        }

        // Start a campaign on the intersected galaxy and verify no legal move can launch on BF1 content.
        let mut state = new_game(&def, &installed, default_setup(), "test-build").expect("new_game");
        let legal = actions(&state);
        for action in &legal {
            if let GcAction::Move {
                land: Some(site_id),
                ..
            } = action
            {
                let (_, _, site) = state.galaxy.find_site(site_id).expect("site exists");
                assert_ne!(site.map.game, "bf1", "legal move must never target BF1 site");
            }
        }
        let attack = legal
            .into_iter()
            .find(|a| matches!(a, GcAction::Move { land: Some(_), .. }))
            .expect("should have a landing move");
        apply(&mut state, attack).expect("apply attack");
        let battle = next_battle(&state).expect("battle queued");
        assert_ne!(battle.map.game, "bf1");
        assert!(peer_can_play_battle(&peer_content, &battle));
    }

    #[test]
    fn late_joiner_missing_site_map_is_benched() {
        let def = bf1_bf2_galaxy_def();
        let full_maps = installed_maps_from_content(&bf1_and_bf2_manifest());
        let mut state = new_game(&def, &full_maps, default_setup(), "test-build").expect("new_game");

        // Move fleet from hot -> bes and land on bf1.bes1.
        apply(
            &mut state,
            GcAction::Move {
                from: "hot".into(),
                to: "bes".into(),
                land: Some("bf1.bes1".into()),
            },
        )
        .expect("attack Bespin");
        let battle = next_battle(&state).expect("pending battle on bf1.bes1");
        assert_eq!(battle.map.game, "bf1");
        assert_eq!(battle.map.code, "bes1");

        let late_joiner = bf2_only_manifest();
        assert!(
            !peer_can_play_battle(&late_joiner, &battle),
            "BF2-only late joiner must be benched for a Bespin battle"
        );
        assert!(bench_notice_text(&battle).contains("bf1_bes1"));

        let host = GcLanHost::new(state, [BTreeSet::from([1]), BTreeSet::from([2])]);
        assert!(!host.peer_can_play_pending(&late_joiner));
        assert!(host.peer_can_play_pending(&bf1_and_bf2_manifest()));
    }

    #[test]
    fn leaving_peer_falls_back_to_ai_and_command_authority_enforced() {
        let def = bf1_bf2_galaxy_def();
        let maps = installed_maps_from_content(&bf2_only_manifest());
        let state = new_game(&def, &maps, default_setup(), "test-build").expect("new_game");

        // Side 0 has peers 10 and 20 (commander = 10); Side 1 has peer 30 (commander = 30).
        let mut host = GcLanHost::new(
            state,
            [BTreeSet::from([10, 20]), BTreeSet::from([30])],
        );
        assert_eq!(host.commanders(), [Some(10), Some(30)]);
        assert_eq!(host.state().sides[0].controller, SideController::LanCommander(10));
        assert_eq!(host.state().sides[1].controller, SideController::LanCommander(30));

        // Non-commander peer 20 and opposing commander 30 are rejected during side 0's turn.
        assert!(host.handle_action_request(20, GcAction::Skip).is_err());
        assert!(host.handle_action_request(30, GcAction::Skip).is_err());

        // Commander 10 is accepted.
        let (effect, _) = host
            .handle_action_request(10, GcAction::BuyUnit { unit: "assault".into() })
            .expect("commander 10 can buy unit");
        assert_eq!(effect, ActionEffect::Purchased);

        // Peer 10 disconnects -> side 0 promotes next lowest human (20).
        assert_eq!(host.handle_peer_disconnect(10), Some(0));
        assert_eq!(host.commanders(), [Some(20), Some(30)]);
        assert_eq!(host.state().sides[0].controller, SideController::LanCommander(20));

        // Peer 30 disconnects -> side 1 has no humans left -> falls back to AI.
        assert_eq!(host.handle_peer_disconnect(30), Some(1));
        assert_eq!(host.commanders(), [Some(20), None]);
        assert_eq!(host.state().sides[1].controller, SideController::Ai);

        // Peer 20 disconnects -> side 0 also falls back to AI.
        assert_eq!(host.handle_peer_disconnect(20), Some(0));
        assert_eq!(host.commanders(), [None, None]);
        assert_eq!(host.state().sides[0].controller, SideController::Ai);
    }

    #[test]
    fn peer_saves_hybrid_fork_copy_and_reloads_solo() {
        let def = bf1_bf2_galaxy_def();
        let maps = installed_maps_from_content(&bf2_only_manifest());
        let state = new_game(&def, &maps, default_setup(), "test-build").expect("new_game");

        let mut host = GcLanHost::new(state, [BTreeSet::from([1]), BTreeSet::from([2])]);
        let mut peer = GcLanPeer::new("test-build");

        // Transfer frozen galaxy chunks to peer.
        for chunk in host.galaxy_chunks().expect("chunk galaxy") {
            let wire = chunk.encode().expect("encode chunk");
            assert!(wire.len() <= net::msg::MAX_LOBBY);
            let decoded = GcLobbyMessage::decode(&wire).expect("decode chunk");
            peer.on_lobby_message(decoded).expect("ingest chunk");
        }
        assert!(peer.galaxy().is_some());

        // Host applies an action and broadcasts mutable state.
        let (_, state_msg) = host
            .handle_action_request(1, GcAction::Skip)
            .expect("host skip");
        let wire = state_msg.encode().expect("encode state");
        assert!(wire.len() <= net::msg::MAX_LOBBY);
        peer.on_lobby_message(GcLobbyMessage::decode(&wire).expect("decode state"))
            .expect("apply state");

        // Peer writes a hybrid fork copy and reloads it solo via galactic::read_save.
        let dir = std::env::temp_dir().join(format!(
            "openbf_gc_lan_peer_fork_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let path = peer
            .save_fork_copy(&dir, "Host Alpha")
            .expect("save peer fork copy");
        assert!(path.exists());
        assert_eq!(path.extension().and_then(|e| e.to_str()), Some("gcs"));

        let reloaded = read_save(&path).expect("reload fork copy solo");
        assert_eq!(reloaded.galaxy.digest, host.state().galaxy.digest);
        assert_eq!(reloaded.turn, host.state().turn);
        assert_eq!(reloaded.active_side, host.state().active_side);
        // Converted from LanCommander to solo-playable Local(0) + Ai.
        assert_eq!(
            reloaded.sides[reloaded.active_side as usize].controller,
            SideController::Local(vec![0])
        );
        assert_eq!(
            reloaded.sides[1 - reloaded.active_side as usize].controller,
            SideController::Ai
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn max_size_galaxy_18_stock_plus_141_mod_bodies_chunks_and_reassembles_under_max_lobby() {
        let mut def = bf1_bf2_galaxy_def();
        let mut installed = installed_maps_from_content(&bf1_and_bf2_manifest());

        // Expand stock bodies to 18 total (bf1_bf2_galaxy_def has 7; add 11 more).
        let mut prev = "yav".to_owned();
        for i in 0..11 {
            let body_id = format!("stk{i:02}");
            let code = format!("stk{i:02}");
            let site_id = format!("bf2.{code}");
            let mut sites = BTreeMap::new();
            sites.insert(site_id, make_site("bf2", &code, SiteRole::Ground));
            def.bodies.insert(
                body_id.clone(),
                Body {
                    kind: BodyKind::Planet,
                    name: format!("Stock Planet {i:02}"),
                    name_key: Some(format!("planetname.{body_id}")),
                    anchor: Anchor::Pos([i as f32 * 2.0, 0.0, 1.0]),
                    model: Some(format!("gal_prp_stk{i:02}")),
                    sky_world: DEFAULT_SKY_WORLD.into(),
                    hold_bonus: None,
                    sites,
                },
            );
            installed.insert(MapRef {
                game: "bf2".into(),
                code,
            });
            let (a, b) = if prev < body_id {
                (prev.clone(), body_id.clone())
            } else {
                (body_id.clone(), prev.clone())
            };
            def.lanes.push(Lane {
                a,
                b,
                eras: LaneEras::All,
            });
            prev = body_id;
        }

        // Add 141 mod frontier bodies (total 18 + 141 = 159 bodies).
        for i in 0..141 {
            let mod_id = format!("modpack_{i:03}");
            let code = format!("m{i:03}");
            let body_id = format!("frontier_{i:03}");
            let site_id = format!("mod.{mod_id}.{code}");
            let mut sites = BTreeMap::new();
            sites.insert(
                site_id,
                make_site(&format!("mod:{mod_id}"), &code, SiteRole::Ground),
            );
            def.bodies.insert(
                body_id.clone(),
                Body {
                    kind: BodyKind::Planet,
                    name: format!("Frontier World {i:03}"),
                    name_key: None,
                    anchor: Anchor::Pos([
                        24.0 * (i as f32 * 0.7).cos(),
                        0.0,
                        24.0 * (i as f32 * 0.7).sin(),
                    ]),
                    model: None,
                    sky_world: DEFAULT_SKY_WORLD.into(),
                    hold_bonus: None,
                    sites,
                },
            );
            installed.insert(MapRef {
                game: format!("mod:{mod_id}"),
                code,
            });
            let (a, b) = if prev < body_id {
                (prev.clone(), body_id.clone())
            } else {
                (body_id.clone(), prev.clone())
            };
            def.lanes.push(Lane {
                a,
                b,
                eras: LaneEras::All,
            });
            prev = body_id;
        }

        assert_eq!(def.bodies.len(), 18 + 141);

        let setup = GcSetup {
            kind: GcSetupKind::Custom(CustomSetup {
                era: "gcw".into(),
                layout: LayoutKind::Fixed,
                victory: VictoryRule::TotalConquest,
                include_mod_sites: true,
            }),
            victory: VictoryRule::TotalConquest,
            difficulty: GcDifficulty::Normal,
            seed: 99,
            mods: Vec::new(),
            era_mod: None,
            splitscreen: false,
        };
        let state = new_game(&def, &installed, setup, "max-test").expect("max galaxy new_game");
        assert_eq!(state.galaxy.bodies.len(), 18 + 141);

        // Chunk the max-size galaxy: every encoded chunk must be < MAX_LOBBY.
        let chunks = chunk_galaxy(&state.galaxy).expect("chunk max galaxy");
        assert!(!chunks.is_empty());
        let mut reassembler = GalaxyReassembler::new();
        let mut rebuilt = None;
        for chunk in chunks {
            let wire = chunk.encode().expect("encode chunk");
            assert!(
                wire.len() < net::msg::MAX_LOBBY,
                "chunk wire size {} must be < MAX_LOBBY ({})",
                wire.len(),
                net::msg::MAX_LOBBY
            );
            let GcLobbyMessage::GalaxyChunk {
                digest,
                index,
                total,
                data,
            } = GcLobbyMessage::decode(&wire).expect("decode chunk")
            else {
                panic!("expected GalaxyChunk");
            };
            if let Some(g) = reassembler
                .push(digest, index, total, data)
                .expect("push chunk")
            {
                rebuilt = Some(g);
            }
        }
        let rebuilt = rebuilt.expect("galaxy should reassemble completely");
        assert_eq!(rebuilt, state.galaxy);

        // Per-action GcMutableState must fit in ONE payload < MAX_LOBBY.
        let state_msg = GcLobbyMessage::State(state.to_mutable());
        let state_wire = state_msg.encode().expect("encode max GcMutableState");
        assert!(
            state_wire.len() < net::msg::MAX_LOBBY,
            "GcMutableState wire size {} must be < MAX_LOBBY ({})",
            state_wire.len(),
            net::msg::MAX_LOBBY
        );
        assert_eq!(
            GcLobbyMessage::decode(&state_wire).expect("decode state"),
            state_msg
        );
    }

    #[test]
    fn every_gc_action_variant_encodes_under_max_request() {
        let variants = [
            GcAction::BuyUnit {
                unit: "assault".into(),
            },
            GcAction::BuyCard {
                card: "adrenaline".into(),
            },
            GcAction::BuildFleet {
                body: "frontier_140".into(),
            },
            GcAction::Move {
                from: "frontier_139".into(),
                to: "frontier_140".into(),
                land: Some("mod.modpack_140.m140".into()),
            },
            GcAction::Land {
                body: "frontier_140".into(),
                site: "mod.modpack_140.m140".into(),
            },
            GcAction::Push {
                from_site: "bf2.tat2".into(),
                to_site: "bf2.tan1".into(),
            },
            GcAction::Skip,
            GcAction::PlayCard {
                side: 0,
                slot: Some(2),
            },
        ];

        for action in variants {
            let wire = encode_gc_action_request(&action).expect("encode action");
            assert!(
                wire.len() < net::msg::MAX_REQUEST,
                "action {action:?} encoded to {} bytes >= MAX_REQUEST ({})",
                wire.len(),
                net::msg::MAX_REQUEST
            );
            let decoded = decode_gc_action_request(&wire).expect("decode action");
            assert_eq!(decoded, action);
        }
    }

    #[test]
    fn reassembler_rejects_corrupted_digest() {
        let def = bf1_bf2_galaxy_def();
        let maps = installed_maps_from_content(&bf2_only_manifest());
        let galaxy = Galaxy::build(&def, "gcw", &maps).expect("build galaxy");
        let chunks = chunk_galaxy(&galaxy).expect("chunk galaxy");

        let mut reassembler = GalaxyReassembler::new();
        let mut last_res = Ok(None);
        for chunk in chunks {
            let GcLobbyMessage::GalaxyChunk {
                index, total, data, ..
            } = chunk
            else {
                unreachable!()
            };
            last_res = reassembler.push("0".repeat(64), index, total, data);
        }
        assert!(last_res.is_err(), "corrupted digest must be rejected");
    }
}
