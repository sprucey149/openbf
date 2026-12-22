//! Galactic Conquest session controller (`GALACTIC_CONQUEST.md` §4.4-§4.10, P6/P7).
//!
//! Owns the active [`galactic::GcState`], installed-map and mod snapshots, save
//! directory persistence (autosave on turn end, pre-battle, and post-battle),
//! AI turn & card-pick automation, read-only handling for saves whose custom era
//! mod is absent, and bidirectional synchronization with `ui::shell_ps2::galactic`.
//!
//! One set of screens serves every way of playing (§4.9): the screens issue
//! the same commands, a mutating command becomes one [`GcAction`], and only
//! its authority differs ([`GcDriver`]): applied here (single player and
//! splitscreen), applied here as the LAN host and sent to every guest in the
//! next lobby state, or sent to the host as a request by a LAN guest and shown
//! when the host's state comes back.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

#[cfg(test)]
use galactic::{apply, read_save, write_save, GcAction};
use galactic::{
    can_build_fleet, can_buy_card, can_buy_unit, move_actions, BattleKind, BattleResult, GcState,
    ModStamp, SideController,
};
#[cfg(test)]
use game::netplay::gc::{commander_seat, GcLanPeer};
use game::netplay::gc::{GalaxySender, GcLanHost, GcLanPhase, GcLanSeat, GcLogTally, GcRequest};
#[cfg(test)]
use manifest::galactic::{BodyKind, SiteRole};
use manifest::galactic::{GalaxyDef, MapRef};
use ui::shell_ps2::galactic::{GcSaveSummary, GcScreen, GcUiCommand, GcUiState};

/// Result of handling one [`GcUiCommand`] against [`GcSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum GcCommandResult {
    Stay,
    LaunchBattle,
    ReturnToShell,
}

/// One Galactic Conquest advisor request for the shell's voice player (`gc_voice.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum GcVoice {
    /// Play this `mtg_*` line from the galaxy bank, after the others asked with it.
    Say(String),
    /// Stop the line playing and drop the ones waiting.
    Stop,
}

/// Who applies a campaign's actions (module header).
pub(in super::super) enum GcDriver {
    /// This machine alone: single player and splitscreen.
    Local,
    /// This machine is the LAN host: the only authority.
    LanHost(Box<LanHostDriver>),
    /// A LAN guest: actions go to the host, its states come back.
    LanPeer(Box<LanPeerDriver>),
}

/// The LAN host's side of a campaign.
pub(in super::super) struct LanHostDriver {
    pub auth: GcLanHost,
    pub phase: GcLanPhase,
    /// The galaxy delivery, from the sides screen on.
    pub sender: Option<GalaxySender>,
    pub seq: u32,
    /// The last battle's result, numbered, for the guests' result screens.
    pub result: Option<(u32, BattleResult)>,
    /// A battle was asked for and not yet played (no second launch while it loads).
    pub battle_asked: bool,
}

/// A LAN guest's side of a campaign.
pub(in super::super) struct LanPeerDriver {
    /// This machine's slots (its first is its machine).
    pub my_slots: Vec<u8>,
    pub phase: GcLanPhase,
    pub seats: Vec<GcLanSeat>,
    pub tally: GcLogTally,
    /// The last result number this guest has seen (or skipped by joining after it).
    pub result_seen: u32,
    /// Requests for the host, taken by the frame loop.
    pub outbox: Vec<GcRequest>,
    pub host_name: String,
}

/// The seats and phase both LAN drivers share, for the screens.
struct LanView<'a> {
    seats: &'a [GcLanSeat],
    my_slots: Vec<u8>,
    phase: GcLanPhase,
    guest: bool,
}

/// Active Galactic Conquest session living on `App`.
pub(in super::super) struct GcSession {
    pub def: GalaxyDef,
    /// The baked data folder (read through `pak`), for site map keys.
    assets_dir: PathBuf,
    pub installed_maps: BTreeSet<MapRef>,
    pub active_mod_ids: BTreeSet<String>,
    pub active_mod_stamps: Vec<ModStamp>,
    /// Maps custom era id -> supplying mod id (for `GcSetup.era_mod`).
    era_mod_map: BTreeMap<String, String>,
    /// Optional custom era display names from mod `era_overrides`.
    era_display_names: BTreeMap<String, String>,
    /// Scenario id -> its title text (`gc_scenarios.rs`).
    scenario_titles: BTreeMap<String, String>,
    pub state: Option<GcState>,
    /// The manual save last written or loaded. Autosave never writes it: it
    /// has the campaign's own slot ([`autosave_id`]).
    pub save_id: Option<String>,
    pub last_result: Option<BattleResult>,
    pub selected_fleet_body: Option<String>,
    /// The turn and side the fleet was picked up in (`gc_pick.rs`).
    fleet_pick: Option<(u32, u8)>,
    pub splitscreen: bool,
    pub read_only_reason: Option<String>,
    /// Whether the victory cutscene for the current finished campaign has already been checked/queued.
    victory_movie_queued: bool,
    /// Tracks which side `[0, 1]` has already confirmed its card pick for `state.pending`.
    card_picked: [bool; 2],
    /// Cached save summaries for `GcScreen::Saves`.
    cached_saves: Vec<GcSaveSummary>,
    /// Next deterministic-friendly seed offset for new campaigns in this session.
    seed_counter: u64,
    /// Who applies the actions (module header).
    pub driver: GcDriver,
    /// Advisor lines asked for since the shell last took them (`gc_voice.rs`).
    voice: Vec<GcVoice>,
    /// What the voice observer saw last (`gc_voice.rs`).
    voice_seen: voice::VoiceSeen,
    /// Show the AI's turns on the map before carrying on (`gc_replay.rs`);
    /// the windowed game sets it, tests and LAN apply them at once.
    pub show_ai_turns: bool,
    /// The AI turns being shown (`gc_replay.rs`).
    replay: Option<replay::AiReplay>,
}

#[path = "galactic/commands.rs"]
mod commands;
pub(super) use commands::same_file;

#[path = "galactic/mods.rs"]
mod mods;
pub(super) use mods::site_is_listed;
use mods::{
    active_mod_stamps_runtime, card_display_name, difficulty_from_tier, era_display_name,
    gather_mod_inputs, map_source_label, overlay_era_inputs, side_display_name, site_display_name,
    unit_display_name, victory_from_custom, victory_goal_label, ModInputs,
};
pub(in super::super) use mods::{
    autosave_id, gc_tier_from_profile, installed_maps_in, is_lan_state,
    load_overlays_from_data_dir, saves_dir, victory_movie_name,
};

#[path = "galactic/session.rs"]
mod session;

#[path = "galactic/seats.rs"]
mod seats;
pub(in super::super) use seats::{
    gc_extra_input, gc_keyboard_seat, gc_pointer_press, gc_seat_id, gc_seat_presses, step_gc_seats,
    GcSeatPress,
};
#[cfg(test)]
pub(in super::super) use seats::{gc_focus, gc_mouse_drives, side_commander, GcFocus};

#[path = "gc_planet_text.rs"]
mod planet_text;
#[path = "gc_voice.rs"]
mod voice;

#[path = "gc_scenarios.rs"]
mod scenarios;

#[path = "gc_replay.rs"]
mod replay;

#[path = "gc_pick.rs"]
mod pick;

#[path = "gc_sides.rs"]
mod sides;

#[cfg(test)]
#[path = "galactic_lan_tests.rs"]
mod lan_tests;

#[cfg(test)]
#[path = "galactic_key_tests.rs"]
mod key_tests;

#[cfg(test)]
#[path = "galactic/tests.rs"]
pub(in super::super) mod tests;
