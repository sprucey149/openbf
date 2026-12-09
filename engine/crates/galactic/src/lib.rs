//! Galactic Conquest rules, state model, economy, AI and save format.
//!
//! Pure, deterministic Rust with no wall clock, no `HashMap` and no `serde(default)`.

pub mod ai;
pub mod battle;
pub mod economy;
pub mod galaxy;
pub mod mods;
pub mod rng;
pub mod rules;
pub mod save;
pub mod state;
pub mod victory;

pub use ai::{ai_turn, body_values, choose_battle_card, scored_moves};
pub use battle::{apply_outcome, next_battle, pick_space_map, BattleResult, GcBattle, GcOutcome};
pub use economy::{
    apply_planet_income, apply_space_income, can_build_fleet, can_buy_card, can_buy_unit,
    card_on_sale, fleet_cost, IncomeBreakdown,
};
pub use galaxy::{is_baked, load_galaxy_def, Galaxy};
pub use mods::{
    apply_mod_content, missing_era_mod, missing_mods, scene_positions, ModEraInput, ModMapInput,
    FRONTIER_SLOTS,
};
pub use rng::GcRng;
pub use rules::{actions, apply, move_actions, ActionEffect, GcAction};
pub use save::{decode_save, encode_save, list_saves, read_save, write_save, SaveError};
pub use state::{
    new_game, Approach, BattleKind, BattleLogEntry, CustomSetup, FleetPresence, GcDifficulty,
    GcHeader, GcMutableState, GcSetup, GcSetupKind, GcState, LayoutKind, ModStamp, PendingBattle,
    SideController, SideState, SiteOwner, SiteState, VictoryRule, STATE_FORMAT_VERSION,
};
pub use victory::{active_sites_owned, bodies_held, check_victory};

#[cfg(test)]
mod tests;
