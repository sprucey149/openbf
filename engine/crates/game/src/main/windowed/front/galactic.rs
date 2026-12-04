//! Galactic Conquest session controller (`GALACTIC_CONQUEST.md` §4.4-§4.10, P6/P7).
//!
//! Owns the active [`galactic::GcState`], installed-map and mod snapshots, save
//! directory persistence (autosave on turn end, pre-battle, and post-battle),
//! AI turn & card-pick automation, read-only handling for saves whose custom era
//! mod is absent, and bidirectional synchronization with `ui::shell_ps2::galactic`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use galactic::{
    ai_turn, apply, apply_mod_content, apply_outcome, can_build_fleet, can_buy_card, can_buy_unit,
    choose_battle_card, fleet_cost, list_saves, load_galaxy_def, missing_era_mod, missing_mods,
    move_actions, new_game, next_battle, read_save, write_save, ActionEffect, BattleKind,
    BattleResult, CustomSetup, GcAction, GcBattle, GcDifficulty, GcOutcome, GcSetup, GcSetupKind,
    GcState, LayoutKind, ModEraInput, ModMapInput, ModStamp, SideController, SiteOwner,
    VictoryRule,
};
use manifest::galactic::{BodyKind, GalaxyDef, GalaxyLayer, MapRef, SiteRole};
use ui::shell_ps2::galactic::{
    GcBodySummary, GcCardChoice, GcCustomSetup, GcEndSummary, GcResultSummary, GcSaveSummary,
    GcScenarioOption, GcScreen, GcShopItem, GcSiteSummary, GcUiCommand, GcUiState, GcVictoryType,
};

/// Result of handling one [`GcUiCommand`] against [`GcSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum GcCommandResult {
    Stay,
    LaunchBattle,
    ReturnToShell,
}

/// Active Galactic Conquest session living on `App`.
pub(in super::super) struct GcSession {
    pub def: GalaxyDef,
    pub installed_maps: BTreeSet<MapRef>,
    pub active_mod_ids: BTreeSet<String>,
    pub active_mod_stamps: Vec<ModStamp>,
    /// Maps custom era id -> supplying mod id (for `GcSetup.era_mod`).
    era_mod_map: BTreeMap<String, String>,
    /// Optional custom era display names from mod `era_overrides`.
    era_display_names: BTreeMap<String, String>,
    pub state: Option<GcState>,
    pub save_id: Option<String>,
    pub last_result: Option<BattleResult>,
    pub selected_fleet_body: Option<String>,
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
}

/// Per-profile Galactic Conquest save directory: `<data_dir>/galactic/<owner_profile>/`.
pub(in super::super) fn saves_dir(data_dir: &Path, owner_profile: &str) -> PathBuf {
    let sanitized: String = owner_profile
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let folder = if sanitized.is_empty() {
        "default"
    } else {
        sanitized.as_str()
    };
    data_dir.join("galactic").join(folder)
}

/// Scan `assets_dir` (and mounted content mods) for installed maps as `MapRef`s.
pub(in super::super) fn installed_maps_in(assets_dir: &Path) -> BTreeSet<MapRef> {
    let mut maps = BTreeSet::new();
    for (key, source_game, _) in game::assets::discover_maps(assets_dir) {
        if key == "tat1" {
            maps.insert(MapRef {
                game: "bf1".into(),
                code: "tat1".into(),
            });
        } else if key == "tat2" {
            maps.insert(MapRef {
                game: "bf2".into(),
                code: "tat2".into(),
            });
        } else if let Some(code) = key.strip_prefix("bf1_") {
            maps.insert(MapRef {
                game: "bf1".into(),
                code: code.to_owned(),
            });
        } else if let Some(code) = key.strip_prefix("bf2_") {
            maps.insert(MapRef {
                game: "bf2".into(),
                code: code.to_owned(),
            });
        } else if source_game.starts_with("mod:") {
            maps.insert(MapRef {
                game: source_game,
                code: key,
            });
        }
    }
    for mounted in game::mods_runtime::active_mods() {
        let game_tag = format!("mod:{}", mounted.mod_id);
        for m in &mounted.maps {
            if !m.map_key.is_empty() {
                maps.insert(MapRef {
                    game: game_tag.clone(),
                    code: m.map_key.clone(),
                });
            }
        }
    }
    maps
}

fn active_mod_stamps_runtime() -> Vec<ModStamp> {
    game::mods_runtime::active_mods()
        .into_iter()
        .map(|m| ModStamp {
            id: m.mod_id,
            version: m.source_fingerprint,
        })
        .collect()
}

/// Victory movie name for a GC winning side (`gcwinrep1`, `gcwincis1`, `gcwinall1`, `gcwinimp1`).
pub(in super::super) fn victory_movie_name(side_code: &str) -> String {
    format!("gcwin{}1", side_code.to_ascii_lowercase())
}

fn parse_overlay_file(path: &Path) -> Option<GalaxyLayer> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("galactic overlay warning ({}): {e}", path.display());
            return None;
        }
    };
    match ron::from_str::<GalaxyLayer>(&text) {
        Ok(layer) => Some(layer),
        Err(e) => {
            eprintln!("galactic overlay parse warning ({}): {e}", path.display());
            None
        }
    }
}

/// Scan `<data_dir>/mods/<mod_id>/galactic.ron` for each active mod and
/// `<data_dir>/galactic/overlays/*.ron` for user overlays, parsing each existing file
/// as a [`GalaxyLayer`]. Read/parse errors are logged and skipped.
pub(in super::super) fn load_overlays_from_data_dir(
    data_dir: &Path,
    active_mod_folders: &[(String, String)],
) -> Vec<GalaxyLayer> {
    let mut overlays = Vec::new();
    let mods_root = data_dir.join("mods");
    for (mod_id, folder_name) in active_mod_folders {
        let by_id = mods_root.join(mod_id).join("galactic.ron");
        let candidate = if by_id.is_file() {
            Some(by_id)
        } else if !folder_name.is_empty() && folder_name != mod_id {
            let by_folder = mods_root.join(folder_name).join("galactic.ron");
            by_folder.is_file().then_some(by_folder)
        } else {
            None
        };
        if let Some(path) = candidate {
            if let Some(layer) = parse_overlay_file(&path) {
                overlays.push(layer);
            }
        }
    }

    let user_overlays_dir = data_dir.join("galactic").join("overlays");
    if let Ok(entries) = std::fs::read_dir(&user_overlays_dir) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("ron"))
            })
            .collect();
        paths.sort();
        for path in paths {
            if let Some(layer) = parse_overlay_file(&path) {
                overlays.push(layer);
            }
        }
    }

    overlays
}

fn resolve_custom_era_sides(
    mounted: &game::mods_runtime::MountedMod,
    map: &extensions::mods::ModMapSummary,
    era_id: &str,
) -> ([String; 2], [String; 2]) {
    for mission in &map.missions {
        if !mission.era.eq_ignore_ascii_case(era_id) || mission.mission_ron.is_empty() {
            continue;
        }
        let path = mounted.cache_dir.join(&mission.mission_ron);
        if let Ok(def) = game::mission::MissionDef::load(&path) {
            let sides = if def.teams.len() >= 2
                && !def.teams[0].faction.is_empty()
                && !def.teams[1].faction.is_empty()
                && !def.teams[0]
                    .faction
                    .eq_ignore_ascii_case(&def.teams[1].faction)
            {
                [
                    def.teams[0].faction.to_ascii_lowercase(),
                    def.teams[1].faction.to_ascii_lowercase(),
                ]
            } else {
                [format!("{era_id}_1"), format!("{era_id}_2")]
            };
            let side_names = match &def.custom_team_names {
                Some([a, b]) if !a.is_empty() && !b.is_empty() => [a.clone(), b.clone()],
                _ => [side_display_name(&sides[0]), side_display_name(&sides[1])],
            };
            return (sides, side_names);
        }
    }
    let sides = [format!("{era_id}_1"), format!("{era_id}_2")];
    let side_names = [side_display_name(&sides[0]), side_display_name(&sides[1])];
    (sides, side_names)
}

fn gather_mod_inputs(
    mounted: &[game::mods_runtime::MountedMod],
) -> (
    Vec<ModMapInput>,
    Vec<ModEraInput>,
    BTreeMap<String, String>,
    BTreeMap<String, String>,
) {
    let mut mod_maps = Vec::new();
    let mut mod_eras = Vec::new();
    let mut era_mod_map = BTreeMap::new();
    let mut era_display_names = BTreeMap::new();

    for m in mounted {
        for map in &m.maps {
            if !map.map_key.is_empty() {
                mod_maps.push(ModMapInput {
                    mod_id: m.mod_id.clone(),
                    map_code: map.map_key.clone(),
                    name: if map.display_name.is_empty() {
                        map.map_key.clone()
                    } else {
                        map.display_name.clone()
                    },
                    stock_row: map.stock_row.clone(),
                    legacy_code: (!map.legacy_code.is_empty()).then(|| map.legacy_code.clone()),
                    sound_planets: map.sound_planets.clone(),
                });
            }
            for (era_code, ov) in &map.era_overrides {
                if let Some(name) = ov.name.as_deref().filter(|s| !s.is_empty()) {
                    era_display_names
                        .entry(era_code.to_ascii_lowercase())
                        .or_insert_with(|| name.to_owned());
                }
            }
            for era_code in map.modes_custom_eras.keys() {
                let era_id = era_code.to_ascii_lowercase();
                if era_id.is_empty()
                    || era_id == "cw"
                    || era_id == "gcw"
                    || era_mod_map.contains_key(&era_id)
                {
                    continue;
                }
                let (sides, side_names) = resolve_custom_era_sides(m, map, &era_id);
                era_mod_map.insert(era_id.clone(), m.mod_id.clone());
                mod_eras.push(ModEraInput {
                    mod_id: m.mod_id.clone(),
                    era_id,
                    sides,
                    side_names,
                });
            }
        }
    }

    (mod_maps, mod_eras, era_mod_map, era_display_names)
}

fn difficulty_from_tier(tier: u8) -> GcDifficulty {
    match tier {
        1 => GcDifficulty::Easy,
        2 => GcDifficulty::Normal,
        3 => GcDifficulty::Hard,
        _ => GcDifficulty::Elite,
    }
}

fn victory_from_custom(custom: &GcCustomSetup) -> VictoryRule {
    match custom.victory_type {
        GcVictoryType::TotalConquest => VictoryRule::TotalConquest,
        GcVictoryType::TurnLimit => VictoryRule::TurnLimit(custom.victory_limit.max(1)),
        GcVictoryType::CreditsLimit => VictoryRule::CreditLimit(custom.victory_limit.max(100)),
        GcVictoryType::BaseConquest => VictoryRule::BaseConquest,
    }
}

fn victory_goal_label(rule: VictoryRule) -> String {
    match rule {
        VictoryRule::TotalConquest => "Total Conquest".into(),
        VictoryRule::TurnLimit(n) => format!("Turn Limit ({n})"),
        VictoryRule::CreditLimit(c) => format!("Credits Limit ({c})"),
        VictoryRule::BaseConquest => "Base Conquest".into(),
    }
}

fn era_display_name(era_id: &str) -> String {
    match era_id {
        "cw" => "Clone Wars".into(),
        "gcw" => "Galactic Civil War".into(),
        other => other.to_owned(),
    }
}

fn side_display_name(code: &str) -> String {
    match code {
        "rep" => "Republic".into(),
        "cis" => "CIS".into(),
        "all" => "Rebels".into(),
        "imp" => "Empire".into(),
        other => other.to_uppercase(),
    }
}

fn unit_display_name(unit_id: &str) -> String {
    match unit_id {
        "soldier" => "Trooper".into(),
        "assault" => "Heavy Trooper".into(),
        "sniper" => "Sniper".into(),
        "engineer" => "Engineer".into(),
        "officer" => "Officer".into(),
        "special" => "Special Unit".into(),
        "pilot" => "Pilot".into(),
        "marine" => "Marine".into(),
        other => other.to_owned(),
    }
}

fn card_display_name(card_id: &str) -> String {
    card_id
        .split('_')
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn map_source_label(map: &MapRef) -> String {
    match map.game.as_str() {
        "bf1" => "(BF1)".into(),
        "bf2" => "(BF2)".into(),
        other => other
            .strip_prefix("mod:")
            .map_or_else(|| format!("({other})"), |m| format!("({m})")),
    }
}

fn site_display_name(body_name: &str, site_id: &str, map: &MapRef) -> String {
    let code = map.code.as_str();
    let suffix = match (map.game.as_str(), code) {
        ("bf1", "tat1") => "Dune Sea",
        ("bf2", "tat2") => "Mos Eisley",
        ("bf2", "tat3") => "Jabba's Palace",
        ("bf1", "nab1") => "Plains",
        ("bf1", "nab2") | ("bf2", "nab2") => "Theed",
        ("bf1", "kas1") => "Islands",
        ("bf1", "kas2") | ("bf2", "kas2") => "Docks",
        ("bf1", "bes1") => "Platforms",
        ("bf1", "bes2") => "Cloud City",
        ("bf1", "rhn1") => "Harbor",
        ("bf1", "rhn2") => "Citadel",
        ("bf1", "yav1") | ("bf2", "yav1") => "Temple",
        ("bf1", "yav2") => "Arena",
        ("bf2", "tan1") => "Tantive IV",
        ("bf2", "dea1") => "Death Star",
        _ => site_id,
    };
    if suffix == site_id {
        format!("{body_name} ({code})")
    } else {
        suffix.to_owned()
    }
}

impl GcSession {
    /// Load `galactic/galaxy.ron`, merge active mod overlays/maps/custom eras, and scan
    /// installed maps from `assets_dir`.
    pub(in super::super) fn load_from_assets(
        assets_dir: &Path,
        splitscreen: bool,
    ) -> Result<Self, String> {
        Self::load_from_assets_with_data_dir(assets_dir, &game::profile::data_dir(), splitscreen)
    }

    /// Load `galactic/galaxy.ron` with an explicit `data_dir` for mod & user overlays.
    pub(in super::super) fn load_from_assets_with_data_dir(
        assets_dir: &Path,
        data_dir: &Path,
        splitscreen: bool,
    ) -> Result<Self, String> {
        let base_def = load_galaxy_def(&assets_dir.join("galactic/galaxy.ron"))?;
        let installed_maps = installed_maps_in(assets_dir);
        let mounted = game::mods_runtime::active_mods();
        Ok(Self::from_def_and_mods(
            base_def,
            data_dir,
            installed_maps,
            &mounted,
            splitscreen,
        ))
    }

    /// Merge overlays, mod maps, and custom eras from `data_dir` and `mounted` into `base_def`.
    pub(in super::super) fn from_def_and_mods(
        base_def: GalaxyDef,
        data_dir: &Path,
        installed_maps: BTreeSet<MapRef>,
        mounted: &[game::mods_runtime::MountedMod],
        splitscreen: bool,
    ) -> Self {
        let mod_folders: Vec<(String, String)> = mounted
            .iter()
            .map(|m| (m.mod_id.clone(), m.folder_name.clone()))
            .collect();
        let overlays = load_overlays_from_data_dir(data_dir, &mod_folders);
        let (mod_maps, mod_eras, era_mod_map, era_display_names) = gather_mod_inputs(mounted);

        let def = if overlays.is_empty() && mod_maps.is_empty() && mod_eras.is_empty() {
            base_def
        } else {
            match apply_mod_content(&base_def, &overlays, &mod_maps, &mod_eras) {
                Ok((merged, warnings)) => {
                    for w in warnings {
                        eprintln!("galactic mod warning: {w}");
                    }
                    merged
                }
                Err(e) => {
                    eprintln!("galactic mod merge failed, falling back to base galaxy: {e}");
                    base_def
                }
            }
        };

        let active_mod_ids: BTreeSet<String> = mounted.iter().map(|m| m.mod_id.clone()).collect();
        let active_mod_stamps: Vec<ModStamp> = mounted
            .iter()
            .map(|m| ModStamp {
                id: m.mod_id.clone(),
                version: m.source_fingerprint.clone(),
            })
            .collect();
        let mut session = Self::new_with_def(def, installed_maps, active_mod_ids, splitscreen);
        session.active_mod_stamps = active_mod_stamps;
        session.era_mod_map = era_mod_map
            .into_iter()
            .filter(|(era_id, _)| session.def.eras.contains_key(era_id))
            .collect();
        session.era_display_names = era_display_names;
        session
    }

    /// Construct a session directly from an in-memory `GalaxyDef` (used by tests and `load_from_assets`).
    pub(in super::super) fn new_with_def(
        def: GalaxyDef,
        installed_maps: BTreeSet<MapRef>,
        active_mod_ids: BTreeSet<String>,
        splitscreen: bool,
    ) -> Self {
        let seed_counter = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| (d.as_nanos() as u64) | 1);
        Self {
            def,
            installed_maps,
            active_mod_ids,
            active_mod_stamps: active_mod_stamps_runtime(),
            era_mod_map: BTreeMap::new(),
            era_display_names: BTreeMap::new(),
            state: None,
            save_id: None,
            last_result: None,
            selected_fleet_body: None,
            splitscreen,
            read_only_reason: None,
            victory_movie_queued: false,
            card_picked: [false, false],
            cached_saves: Vec::new(),
            seed_counter,
        }
    }

    /// Returns the victory cutscene asset name (`gcwin<side>1`) once when the active campaign
    /// has a decided winner, marking it as checked so it is never queued twice.
    pub(in super::super) fn take_victory_movie(&mut self) -> Option<String> {
        if self.victory_movie_queued {
            return None;
        }
        let state = self.state.as_ref()?;
        let winner = state.winner?;
        self.victory_movie_queued = true;
        let side_code = state.galaxy.era.sides.get(winner as usize)?;
        Some(victory_movie_name(side_code))
    }

    fn era_label(&self, era_id: &str) -> String {
        self.era_display_names
            .get(era_id)
            .cloned()
            .unwrap_or_else(|| era_display_name(era_id))
    }

    /// Next launchable battle from `state.pending`, if any.
    pub(in super::super) fn next_battle(&self) -> Option<GcBattle> {
        self.state.as_ref().and_then(next_battle)
    }

    /// Primary human side index (`0` or `1`) for defeat-on-quit attribution.
    pub(in super::super) fn human_side_for_quit(&self, fallback_team0_side: u8) -> u8 {
        let Some(state) = &self.state else {
            return fallback_team0_side;
        };
        let s0_human = matches!(state.sides[0].controller, SideController::Local(_));
        let s1_human = matches!(state.sides[1].controller, SideController::Local(_));
        match (s0_human, s1_human) {
            (true, false) => 0,
            (false, true) => 1,
            _ => fallback_team0_side,
        }
    }

    /// Refresh the cached list of `.gcs` saves from `save_dir`.
    pub(in super::super) fn refresh_saves(&mut self, save_dir: &Path) {
        let paths = list_saves(save_dir).unwrap_or_default();
        let mut summaries = Vec::with_capacity(paths.len());
        for path in paths {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(state) = read_save(&path) else {
                continue;
            };
            let scenario = match &state.setup.kind {
                GcSetupKind::Scenario(id) => id.clone(),
                GcSetupKind::Custom(_) => "Custom".into(),
            };
            let missing = missing_mods(&state, &self.active_mod_ids);
            let read_only = missing_era_mod(&state, &self.active_mod_ids).is_some();
            summaries.push(GcSaveSummary {
                id: stem.to_owned(),
                name: stem.to_owned(),
                scenario,
                era: era_display_name(&state.galaxy.era_id),
                turn: state.turn,
                splitscreen: state.setup.splitscreen,
                missing_mods: missing,
                read_only,
            });
        }
        self.cached_saves = summaries;
    }

    /// Autosave current state to `save_dir` if writable.
    pub(in super::super) fn autosave(&mut self, save_dir: &Path) {
        if self.read_only_reason.is_some() {
            return;
        }
        let Some(state) = &self.state else {
            return;
        };
        let id = self
            .save_id
            .get_or_insert_with(|| "autosave".to_owned())
            .clone();
        let path = save_dir.join(format!("{id}.gcs"));
        if let Err(e) = write_save(&path, state) {
            eprintln!("galactic autosave failed ({}): {e}", path.display());
        }
    }

    /// Apply a completed battle's outcome, autosave, and advance the UI to `BattleResult` or `CampaignEnd`.
    pub(in super::super) fn apply_battle_outcome(
        &mut self,
        winner_side: u8,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> Result<(), String> {
        let Some(state) = self.state.as_mut() else {
            return Err("no active galactic conquest state".into());
        };
        let result = apply_outcome(state, GcOutcome { winner: winner_side })?;
        let campaign_over = result.campaign_winner.is_some();
        self.last_result = Some(result);
        self.card_picked = [false, false];
        self.ensure_selected_fleet();
        self.autosave(save_dir);
        if campaign_over {
            ui.set_screen(GcScreen::CampaignEnd);
        } else {
            ui.set_screen(GcScreen::BattleResult);
        }
        self.sync_ui(ui);
        Ok(())
    }

    /// Populate all display fields of `ui` from the current `GcSession` state.
    pub(in super::super) fn sync_ui(&self, ui: &mut GcUiState) {
        // Scenarios list (keep stock order when available, append any extras).
        let mut scenarios = Vec::new();
        let stock = ui::shell_ps2::galactic::stock_scenarios();
        for s in &stock {
            if self.def.scenarios.contains_key(&s.id) {
                scenarios.push(s.clone());
            }
        }
        for (id, scen) in &self.def.scenarios {
            if !scenarios.iter().any(|s| &s.id == id) {
                scenarios.push(GcScenarioOption {
                    id: id.clone(),
                    label: format!(
                        "{} — {}",
                        side_display_name(&scen.human_side),
                        era_display_name(&scen.era)
                    ),
                    era: era_display_name(&scen.era),
                    human_side: side_display_name(&scen.human_side),
                    description: format!(
                        "Command {} in {}.",
                        side_display_name(&scen.human_side),
                        era_display_name(&scen.era)
                    ),
                });
            }
        }
        if !scenarios.is_empty() {
            ui.scenarios = scenarios;
        }

        // Custom eras list in deterministic BTreeMap key order.
        let era_names: Vec<String> = self
            .def
            .eras
            .keys()
            .map(|id| self.era_label(id))
            .collect();
        if !era_names.is_empty() {
            ui.custom.eras = era_names;
            if ui.custom.era_index >= ui.custom.eras.len() {
                ui.custom.era_index = 0;
            }
        }

        ui.saves = self.cached_saves.clone();

        let Some(state) = &self.state else {
            return;
        };

        let active = state.active_side;
        let enemy = 1 - active;
        let side_label = |code: &str| {
            state
                .galaxy
                .era
                .side_defs
                .get(code)
                .map(|d| d.name_key.as_str())
                .filter(|k| !k.is_empty() && !k.starts_with("common."))
                .map(str::to_owned)
                .unwrap_or_else(|| side_display_name(code))
        };
        let side_names = [
            side_label(&state.galaxy.era.sides[0]),
            side_label(&state.galaxy.era.sides[1]),
        ];

        ui.active_side = active;
        ui.side_names = side_names.clone();
        ui.active_side_name = side_names[active as usize].clone();
        ui.era_name = self.era_label(&state.galaxy.era_id);
        ui.credits = state.sides[active as usize].credits;
        ui.turn = state.turn;
        ui.victory_goal = victory_goal_label(state.setup.victory);
        ui.fleet_count = state.fleet_count(active) as usize;
        ui.selected_fleet_body = self.selected_fleet_body.clone();
        ui.fleet_cost = fleet_cost(state, active);
        ui.held_cards = state.sides[active as usize].cards.clone();

        let legal_moves = move_actions(state);

        let mut bodies = Vec::with_capacity(state.galaxy.bodies.len());
        for (body_id, body) in &state.galaxy.bodies {
            let kind = match body.kind {
                BodyKind::Planet => "Planet",
                BodyKind::Station => "Station",
                BodyKind::Star => "Star",
            }
            .to_owned();

            let held_by = if state.side_holds_body(body_id, 0) {
                Some(0)
            } else if state.side_holds_body(body_id, 1) {
                Some(1)
            } else {
                None
            };

            let owner_label = if body.kind == BodyKind::Star {
                "Deep Space".to_owned()
            } else if let Some(s) = held_by {
                side_names[s as usize].clone()
            } else if state.side_owns_any_site_on(body_id, 0)
                && state.side_owns_any_site_on(body_id, 1)
            {
                "Contested".to_owned()
            } else {
                "Neutral".to_owned()
            };

            let can_move_here = legal_moves
                .iter()
                .any(|m| matches!(m, GcAction::Move { to, land: None, .. } if to == body_id));

            let can_build_here = can_build_fleet(state, active, body_id).is_ok();
            let neighbors = state
                .galaxy
                .neighbours(body_id)
                .into_iter()
                .map(str::to_owned)
                .collect();

            let mut sites = Vec::new();
            for (site_id, site) in &body.sites {
                if site.role == SiteRole::Space {
                    continue;
                }
                let st = state.sites.get(site_id);
                let dormant = st.is_some_and(|s| s.dormant);
                let out_of_play = st.is_some_and(|s| s.owner == SiteOwner::OutOfPlay);
                let owner_side = match st.map(|s| s.owner) {
                    Some(SiteOwner::Side(s)) => Some(s),
                    _ => None,
                };
                let site_owner_label = if dormant {
                    "Dormant".to_owned()
                } else if out_of_play {
                    "Destroyed".to_owned()
                } else if let Some(s) = owner_side {
                    side_names[s as usize].clone()
                } else {
                    "Neutral".to_owned()
                };

                let sv = state.galaxy.site_values(site_id);
                let links = state.galaxy.site_links(body_id, site_id);

                let can_land = legal_moves.iter().any(|m| {
                    matches!(m, GcAction::Land { body: b, site: s } if b == body_id && s == site_id)
                });
                let can_push_from = legal_moves.iter().find_map(|m| match m {
                    GcAction::Push { from_site, to_site } if to_site == site_id => {
                        Some(from_site.clone())
                    }
                    _ => None,
                });
                let can_move_attack = legal_moves.iter().any(|m| {
                    matches!(m, GcAction::Move { to, land: Some(s), .. } if to == body_id && s == site_id)
                });

                sites.push(GcSiteSummary {
                    id: site_id.clone(),
                    map_key: game::gc_battle::catalog_key_for_map(Path::new(""), &site.map),
                    name: site_display_name(&body.name, site_id, &site.map),
                    source_label: map_source_label(&site.map),
                    role: match site.role {
                        SiteRole::Ground => "Ground".into(),
                        SiteRole::Orbital => "Orbital".into(),
                        SiteRole::Space => "Space".into(),
                    },
                    owner_label: site_owner_label,
                    owner_side,
                    dormant,
                    out_of_play,
                    is_base: state.galaxy.is_base_site(site_id),
                    victory_credits: sv.victory,
                    defeat_credits: sv.defeat,
                    turn_income: sv.turn,
                    links,
                    can_attack: can_land || can_move_attack || can_push_from.is_some(),
                    can_land,
                    can_push_from,
                });
            }

            bodies.push(GcBodySummary {
                id: body_id.clone(),
                name: body.name.clone(),
                kind,
                owner_label,
                owner_side: held_by,
                held_by,
                hold_bonus: state.galaxy.body_hold_bonus(body_id),
                has_own_fleet: state.has_fleet(body_id, active),
                has_enemy_fleet: state.has_fleet(body_id, enemy),
                can_move_here,
                can_build_fleet: can_build_here,
                neighbors,
                sites,
            });
        }

        ui.bodies = bodies;
        if ui.selected_body >= ui.bodies.len() {
            ui.selected_body = 0;
        }
        let site_len = ui.current_body().map_or(0, |b| b.sites.len());
        if ui.selected_site >= site_len {
            ui.selected_site = 0;
        }
        ui.can_build_fleet_here = ui.current_body().is_some_and(|b| b.can_build_fleet);

        // Shop units
        ui.shop_units = state
            .galaxy
            .economy
            .units
            .iter()
            .map(|(unit_id, &cost)| {
                let owned = state.sides[active as usize].owned_units.contains(unit_id);
                let affordable = can_buy_unit(state, active, unit_id).is_ok();
                GcShopItem {
                    id: unit_id.clone(),
                    name: unit_display_name(unit_id),
                    description: if owned {
                        "Unlocked for all battles.".into()
                    } else {
                        format!("Unlock {} class for {} credits.", unit_display_name(unit_id), cost)
                    },
                    cost,
                    owned,
                    affordable,
                }
            })
            .collect();

        // Shop cards (sorted by Card::order then id)
        let mut cards: Vec<(&String, &manifest::galactic::Card)> =
            state.galaxy.economy.cards.iter().collect();
        cards.sort_by(|(id_a, a), (id_b, b)| a.order.cmp(&b.order).then_with(|| id_a.cmp(id_b)));
        ui.shop_cards = cards
            .into_iter()
            .map(|(card_id, card)| {
                let affordable = can_buy_card(state, active, card_id).is_ok();
                GcShopItem {
                    id: card_id.clone(),
                    name: card_display_name(card_id),
                    description: format!("Activates {} bonus for one battle.", card_display_name(&card.bonus)),
                    cost: card.cost,
                    owned: false,
                    affordable,
                }
            })
            .collect();

        // Pre-battle card pick choices
        if let Some(pending) = &state.pending {
            let pick_side = self.next_unpicked_human_side(state).unwrap_or(pending.attacker);
            ui.card_pick_side = pick_side;
            let role = if pick_side == pending.attacker {
                "Attacker"
            } else {
                "Defender"
            };
            ui.card_pick_role_label = format!("{} ({})", side_names[pick_side as usize], role);
            ui.card_pick_choices = state.sides[pick_side as usize]
                .cards
                .iter()
                .enumerate()
                .filter_map(|(slot, card_opt)| {
                    let card_id = card_opt.as_ref()?;
                    let bonus = state
                        .galaxy
                        .economy
                        .cards
                        .get(card_id)
                        .map(|c| card_display_name(&c.bonus))
                        .unwrap_or_default();
                    Some(GcCardChoice {
                        id: card_id.clone(),
                        name: card_display_name(card_id),
                        description: format!("Bonus: {bonus}"),
                        slot,
                    })
                })
                .collect();
        } else {
            ui.card_pick_choices.clear();
        }

        // Post-battle result summary
        ui.battle_result = self.last_result.as_ref().map(|res| {
            let human_won = matches!(
                state.sides[res.winner as usize].controller,
                SideController::Local(_)
            );
            let site_name = res
                .site
                .as_deref()
                .and_then(|sid| {
                    let (_, body, site) = state.galaxy.find_site(sid)?;
                    Some(site_display_name(&body.name, sid, &site.map))
                })
                .unwrap_or_else(|| {
                    state
                        .galaxy
                        .bodies
                        .get(&res.body)
                        .map(|b| format!("Space over {}", b.name))
                        .unwrap_or_else(|| res.body.clone())
                });
            let fleet_status = if res.fleet_destroyed {
                format!("{} fleet destroyed!", side_names[res.loser as usize])
            } else {
                "Fleets intact.".into()
            };
            let base_status = res.base_destroyed.then(|| {
                format!("{} base destroyed!", side_names[res.loser as usize])
            });
            GcResultSummary {
                winner_label: side_names[res.winner as usize].clone(),
                winner_side: res.winner,
                human_won,
                site_name,
                is_space_battle: res.kind == BattleKind::Space,
                battle_credits: res.income.battle_credits[res.winner as usize],
                site_income: res.income.site_income[res.winner as usize],
                hold_bonus: res.income.hold_income[res.winner as usize],
                fleet_status,
                base_status,
                campaign_over: res.campaign_winner.is_some(),
            }
        });

        // End-of-campaign summary
        ui.campaign_end = state.winner.map(|winner| {
            let battles_fought = state.log.len() as u32;
            let battles_won = state.log.iter().filter(|e| e.winner == winner).count() as u32;
            let battle_log = state
                .log
                .iter()
                .map(|e| {
                    let kind = match e.kind {
                        BattleKind::Space => "Space",
                        BattleKind::Ground => "Ground",
                    };
                    format!(
                        "Turn {}: {} at {} — {} victory",
                        e.turn,
                        kind,
                        e.body,
                        side_names[e.winner as usize]
                    )
                })
                .collect();
            GcEndSummary {
                winner_label: side_names[winner as usize].clone(),
                winner_side: winner,
                victory_reason: victory_goal_label(state.setup.victory),
                turns_played: state.turn,
                battles_fought,
                battles_won,
                battle_log,
            }
        });

        if let Some(reason) = &self.read_only_reason {
            ui.status_message = Some(reason.clone());
        }
    }

    /// Handle one UI command, mutating `GcState`, running AI turns, autosaving, and syncing `ui`.
    pub(in super::super) fn handle_command(
        &mut self,
        cmd: GcUiCommand,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) -> GcCommandResult {
        ui.status_message = self.read_only_reason.clone();

        // Guard mutating commands when a save is open read-only (missing era mod).
        if self.read_only_reason.is_some()
            && matches!(
                cmd,
                GcUiCommand::MoveFleet { .. }
                    | GcUiCommand::AttackSite { .. }
                    | GcUiCommand::LandSite { .. }
                    | GcUiCommand::PushSite { .. }
                    | GcUiCommand::BuildFleet { .. }
                    | GcUiCommand::BuyUnit { .. }
                    | GcUiCommand::BuyCard { .. }
                    | GcUiCommand::SkipTurn
                    | GcUiCommand::PickCard { .. }
                    | GcUiCommand::SaveGame { .. }
            )
        {
            ui.status_message = self.read_only_reason.clone();
            return GcCommandResult::Stay;
        }

        match cmd {
            GcUiCommand::StartScenario {
                scenario_id,
                difficulty,
            } => {
                let seed = self.next_seed();
                let era_mod = self
                    .def
                    .scenarios
                    .get(&scenario_id)
                    .and_then(|s| self.era_mod_map.get(&s.era).cloned());
                let setup = GcSetup {
                    kind: GcSetupKind::Scenario(scenario_id.clone()),
                    victory: VictoryRule::TotalConquest,
                    difficulty: difficulty_from_tier(difficulty),
                    seed,
                    mods: self.active_mod_stamps.clone(),
                    era_mod,
                    splitscreen: self.splitscreen,
                };
                match new_game(&self.def, &self.installed_maps, setup, env!("CARGO_PKG_VERSION")) {
                    Ok(mut state) => {
                        if self.splitscreen && !ui.seats.is_empty() {
                            let human = state.active_side;
                            let seat_ids: Vec<u8> = ui.seats.iter().map(|s| s.seat).collect();
                            state.sides[human as usize].controller = SideController::Local(seat_ids);
                            state.seats = ui
                                .seats
                                .iter()
                                .map(|s| (s.name.clone(), human))
                                .collect();
                        } else if !owner_profile.is_empty() {
                            let human = state.active_side;
                            state.seats.insert(owner_profile.to_owned(), human);
                        }
                        self.state = Some(state);
                        self.save_id = Some(format!("{scenario_id}_auto"));
                        self.last_result = None;
                        self.read_only_reason = None;
                        self.victory_movie_queued = false;
                        self.card_picked = [false, false];
                        self.ensure_selected_fleet();
                        self.autosave(save_dir);
                        ui.set_screen(GcScreen::GalaxyOverview);
                        self.sync_ui(ui);
                        self.focus_selected_fleet_body(ui);
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Cannot start scenario: {e}"));
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::StartCustom(custom) => {
                self.start_custom_game(&custom, None, ui, save_dir, owner_profile);
                GcCommandResult::Stay
            }
            GcUiCommand::ConfirmSides(pairs) => {
                let custom = ui.custom.clone();
                self.start_custom_game(&custom, Some(&pairs), ui, save_dir, owner_profile);
                GcCommandResult::Stay
            }
            GcUiCommand::SelectBody(body_id) => {
                if let Some(idx) = ui.bodies.iter().position(|b| b.id == body_id) {
                    ui.selected_body = idx;
                }
                if let Some(state) = &self.state {
                    if state.has_fleet(&body_id, state.active_side) {
                        self.selected_fleet_body = Some(body_id);
                    }
                }
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::OpenBody(body_id) => {
                if let Some(idx) = ui.bodies.iter().position(|b| b.id == body_id) {
                    ui.selected_body = idx;
                }
                ui.selected_site = 0;
                ui.secondary_cursor = 0;
                ui.screen = GcScreen::BodyView;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::CloseBody => {
                ui.screen = GcScreen::GalaxyOverview;
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::CycleFleet { delta } => {
                if let Some(state) = &self.state {
                    let active = state.active_side;
                    let fleets: Vec<String> = state
                        .fleets
                        .iter()
                        .filter(|(_, f)| f.has(active))
                        .map(|(b, _)| b.clone())
                        .collect();
                    if !fleets.is_empty() {
                        let cur = self
                            .selected_fleet_body
                            .as_deref()
                            .and_then(|b| fleets.iter().position(|x| x == b))
                            .unwrap_or(0) as isize;
                        let next = (cur + delta as isize).rem_euclid(fleets.len() as isize) as usize;
                        self.selected_fleet_body = Some(fleets[next].clone());
                        self.sync_ui(ui);
                        self.focus_selected_fleet_body(ui);
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::MoveFleet { to_body, land_site } => {
                let Some(from) = self.find_fleet_source_for(&to_body) else {
                    ui.status_message = Some("No adjacent fleet can move there.".into());
                    return GcCommandResult::Stay;
                };
                self.apply_turn_action(
                    GcAction::Move {
                        from,
                        to: to_body,
                        land: land_site,
                    },
                    ui,
                    save_dir,
                )
            }
            GcUiCommand::AttackSite { body_id, site_id } => {
                let action = self.resolve_attack_action(&body_id, &site_id);
                match action {
                    Some(act) => self.apply_turn_action(act, ui, save_dir),
                    None => {
                        ui.status_message = Some("Cannot attack this site right now.".into());
                        GcCommandResult::Stay
                    }
                }
            }
            GcUiCommand::LandSite { body_id, site_id } => self.apply_turn_action(
                GcAction::Land {
                    body: body_id,
                    site: site_id,
                },
                ui,
                save_dir,
            ),
            GcUiCommand::PushSite { from_site, to_site } => self.apply_turn_action(
                GcAction::Push { from_site, to_site },
                ui,
                save_dir,
            ),
            GcUiCommand::BuildFleet { body_id } => {
                let res = self.apply_purchase_action(
                    GcAction::BuildFleet {
                        body: body_id.clone(),
                    },
                    ui,
                    save_dir,
                );
                if res {
                    self.selected_fleet_body = Some(body_id);
                    self.sync_ui(ui);
                }
                GcCommandResult::Stay
            }
            GcUiCommand::OpenPurchase => {
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::BuyUnit { unit_id } => {
                self.apply_purchase_action(GcAction::BuyUnit { unit: unit_id }, ui, save_dir);
                GcCommandResult::Stay
            }
            GcUiCommand::BuyCard { card_id } => {
                self.apply_purchase_action(GcAction::BuyCard { card: card_id }, ui, save_dir);
                GcCommandResult::Stay
            }
            GcUiCommand::SkipTurn => self.apply_turn_action(GcAction::Skip, ui, save_dir),
            GcUiCommand::PickCard { side, card_id } => {
                self.handle_pick_card(side, card_id, ui, save_dir)
            }
            GcUiCommand::ContinueAfterResult => {
                self.last_result = None;
                let (has_winner, has_pending) = self
                    .state
                    .as_ref()
                    .map_or((false, false), |s| (s.winner.is_some(), s.pending.is_some()));
                if has_winner {
                    ui.set_screen(GcScreen::CampaignEnd);
                    self.sync_ui(ui);
                    GcCommandResult::Stay
                } else if has_pending {
                    self.begin_card_pick(ui, save_dir)
                } else {
                    self.advance_ai_turns(ui, save_dir)
                }
            }
            GcUiCommand::ReturnToShell | GcUiCommand::QuitToShell => {
                self.autosave(save_dir);
                GcCommandResult::ReturnToShell
            }
            GcUiCommand::OpenSaves { save_mode } => {
                ui.saves_mode_save = save_mode;
                self.refresh_saves(save_dir);
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            GcUiCommand::SaveGame { save_id } => {
                let Some(state) = &self.state else {
                    ui.status_message = Some("No active campaign to save.".into());
                    return GcCommandResult::Stay;
                };
                let target_id = save_id.unwrap_or_else(|| {
                    self.save_id.clone().unwrap_or_else(|| {
                        let base = if owner_profile.is_empty() {
                            "save"
                        } else {
                            owner_profile
                        };
                        format!("{base}_{}", self.cached_saves.len() + 1)
                    })
                });
                let path = save_dir.join(format!("{target_id}.gcs"));
                match write_save(&path, state) {
                    Ok(_) => {
                        self.save_id = Some(target_id.clone());
                        self.refresh_saves(save_dir);
                        ui.status_message = Some(format!("Saved {target_id}"));
                        if ui.screen == GcScreen::Saves {
                            ui.set_screen(GcScreen::GcPause);
                        }
                        self.sync_ui(ui);
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Save failed: {e}"));
                    }
                }
                GcCommandResult::Stay
            }
            GcUiCommand::LoadGame { save_id } => {
                let path = save_dir.join(format!("{save_id}.gcs"));
                match read_save(&path) {
                    Ok(mut state) => {
                        self.last_result = None;
                        self.card_picked = [false, false];
                        self.save_id = Some(save_id);
                        if let Some(mod_id) = missing_era_mod(&state, &self.active_mod_ids) {
                            let reason = format!("Needs mod {mod_id}");
                            self.read_only_reason = Some(reason.clone());
                            self.state = Some(state);
                            self.ensure_selected_fleet();
                            ui.set_screen(GcScreen::GalaxyOverview);
                            ui.status_message = Some(reason);
                            self.sync_ui(ui);
                            return GcCommandResult::Stay;
                        }
                        self.read_only_reason = None;
                        state.sync_installed_maps(&self.installed_maps);
                        let has_winner = state.winner.is_some();
                        let has_pending = state.pending.is_some();
                        self.victory_movie_queued = has_winner;
                        self.state = Some(state);
                        self.ensure_selected_fleet();
                        if has_winner {
                            ui.set_screen(GcScreen::CampaignEnd);
                            self.sync_ui(ui);
                            GcCommandResult::Stay
                        } else if has_pending {
                            self.begin_card_pick(ui, save_dir)
                        } else {
                            ui.set_screen(GcScreen::GalaxyOverview);
                            self.sync_ui(ui);
                            self.focus_selected_fleet_body(ui);
                            GcCommandResult::Stay
                        }
                    }
                    Err(e) => {
                        ui.status_message = Some(format!("Load failed: {e}"));
                        GcCommandResult::Stay
                    }
                }
            }
            GcUiCommand::DeleteSave { save_id } => {
                let path = save_dir.join(format!("{save_id}.gcs"));
                if let Err(e) = std::fs::remove_file(&path) {
                    ui.status_message = Some(format!("Delete failed: {e}"));
                } else {
                    if self.save_id.as_deref() == Some(save_id.as_str()) {
                        self.save_id = None;
                    }
                    self.refresh_saves(save_dir);
                    self.sync_ui(ui);
                }
                GcCommandResult::Stay
            }
        }
    }

    fn next_seed(&mut self) -> u64 {
        let s = self.seed_counter;
        self.seed_counter = self.seed_counter.wrapping_add(0x9e37_79b9_7f4a_7c15);
        s
    }

    fn start_custom_game(
        &mut self,
        custom: &GcCustomSetup,
        seat_pairs: Option<&[(u8, u8)]>,
        ui: &mut GcUiState,
        save_dir: &Path,
        owner_profile: &str,
    ) {
        let era_ids: Vec<String> = self.def.eras.keys().cloned().collect();
        let era_id = era_ids
            .get(custom.era_index)
            .or_else(|| era_ids.first())
            .cloned()
            .unwrap_or_else(|| "cw".into());
        let seed = self.next_seed();
        let era_mod = self.era_mod_map.get(&era_id).cloned();
        let setup = GcSetup {
            kind: GcSetupKind::Custom(CustomSetup {
                era: era_id.clone(),
                layout: if custom.random_layout {
                    LayoutKind::Random
                } else {
                    LayoutKind::Fixed
                },
                victory: victory_from_custom(custom),
                include_mod_sites: custom.mod_sites,
            }),
            victory: victory_from_custom(custom),
            difficulty: difficulty_from_tier(custom.difficulty),
            seed,
            mods: self.active_mod_stamps.clone(),
            era_mod,
            splitscreen: self.splitscreen || seat_pairs.is_some(),
        };
        match new_game(&self.def, &self.installed_maps, setup, env!("CARGO_PKG_VERSION")) {
            Ok(mut state) => {
                if let Some(pairs) = seat_pairs {
                    let mut side_seats: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
                    for &(seat, side) in pairs {
                        let s = (side % 2) as usize;
                        side_seats[s].push(seat);
                    }
                    for s in 0..2 {
                        state.sides[s].controller = if side_seats[s].is_empty() {
                            SideController::Ai
                        } else {
                            SideController::Local(side_seats[s].clone())
                        };
                    }
                    let mut seat_map = BTreeMap::new();
                    for assignment in &ui.seats {
                        seat_map.insert(assignment.name.clone(), assignment.side % 2);
                    }
                    state.seats = seat_map;
                } else if custom.versus {
                    state.sides[0].controller = SideController::Local(vec![0]);
                    state.sides[1].controller = SideController::Local(vec![1]);
                } else if !owner_profile.is_empty() {
                    state.seats.insert(owner_profile.to_owned(), 0);
                }
                self.state = Some(state);
                self.save_id = Some(format!("custom_{era_id}_auto"));
                self.last_result = None;
                self.read_only_reason = None;
                self.victory_movie_queued = false;
                self.card_picked = [false, false];
                self.ensure_selected_fleet();
                self.autosave(save_dir);
                ui.set_screen(GcScreen::GalaxyOverview);
                self.sync_ui(ui);
                self.focus_selected_fleet_body(ui);
            }
            Err(e) => {
                ui.status_message = Some(format!("Cannot start custom GC: {e}"));
            }
        }
    }

    fn apply_purchase_action(
        &mut self,
        action: GcAction,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> bool {
        let Some(state) = self.state.as_mut() else {
            return false;
        };
        match apply(state, action) {
            Ok(_) => {
                self.autosave(save_dir);
                self.sync_ui(ui);
                true
            }
            Err(e) => {
                ui.status_message = Some(e);
                false
            }
        }
    }

    fn apply_turn_action(
        &mut self,
        action: GcAction,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> GcCommandResult {
        let Some(state) = self.state.as_mut() else {
            return GcCommandResult::Stay;
        };
        match apply(state, action) {
            Ok(ActionEffect::BattleQueued) => self.begin_card_pick(ui, save_dir),
            Ok(ActionEffect::TurnEnded) => {
                self.ensure_selected_fleet();
                self.autosave(save_dir);
                self.advance_ai_turns(ui, save_dir)
            }
            Ok(ActionEffect::CampaignEnded(_)) => {
                self.autosave(save_dir);
                ui.set_screen(GcScreen::CampaignEnd);
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            Ok(ActionEffect::Purchased | ActionEffect::CardSelected) => {
                self.autosave(save_dir);
                self.sync_ui(ui);
                GcCommandResult::Stay
            }
            Err(e) => {
                ui.status_message = Some(e);
                GcCommandResult::Stay
            }
        }
    }

    fn begin_card_pick(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        self.card_picked = [false, false];
        if let Some(state) = self.state.as_mut() {
            if let Some(pending) = &state.pending {
                let attacker = pending.attacker;
                let defender = 1 - attacker;
                for side in [attacker, defender] {
                    if state
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.cards[side as usize].is_some())
                    {
                        self.card_picked[side as usize] = true;
                        continue;
                    }
                    if state.sides[side as usize].controller == SideController::Ai {
                        let slot = choose_battle_card(state, side);
                        let _ = apply(state, GcAction::PlayCard { side, slot });
                        self.card_picked[side as usize] = true;
                    }
                }
            }
        }

        if self.card_picked[0] && self.card_picked[1] {
            self.autosave(save_dir);
            self.sync_ui(ui);
            return GcCommandResult::LaunchBattle;
        }

        ui.set_screen(GcScreen::CardPick);
        self.sync_ui(ui);
        GcCommandResult::Stay
    }

    fn handle_pick_card(
        &mut self,
        side: u8,
        card_id: Option<String>,
        ui: &mut GcUiState,
        save_dir: &Path,
    ) -> GcCommandResult {
        let Some(state) = self.state.as_mut() else {
            return GcCommandResult::Stay;
        };
        if side > 1 {
            return GcCommandResult::Stay;
        }
        let slot = card_id.and_then(|cid| {
            state.sides[side as usize]
                .cards
                .iter()
                .position(|c| c.as_deref() == Some(cid.as_str()))
        });
        if let Err(e) = apply(state, GcAction::PlayCard { side, slot }) {
            ui.status_message = Some(e);
            return GcCommandResult::Stay;
        }
        self.card_picked[side as usize] = true;
        if self.card_picked[0] && self.card_picked[1] {
            self.autosave(save_dir);
            self.sync_ui(ui);
            GcCommandResult::LaunchBattle
        } else {
            ui.cursor = 0;
            self.sync_ui(ui);
            GcCommandResult::Stay
        }
    }

    fn next_unpicked_human_side(&self, state: &GcState) -> Option<u8> {
        let pending = state.pending.as_ref()?;
        let order = [pending.attacker, 1 - pending.attacker];
        order.into_iter().find(|&s| {
            !self.card_picked[s as usize]
                && matches!(state.sides[s as usize].controller, SideController::Local(_))
        })
    }

    fn advance_ai_turns(&mut self, ui: &mut GcUiState, save_dir: &Path) -> GcCommandResult {
        const MAX_CONSECUTIVE_AI_TURNS: usize = 16;
        for _ in 0..MAX_CONSECUTIVE_AI_TURNS {
            let should_run_ai = self.state.as_ref().is_some_and(|s| {
                s.winner.is_none()
                    && s.pending.is_none()
                    && s.sides[s.active_side as usize].controller == SideController::Ai
            });
            if !should_run_ai {
                break;
            }
            if let Some(state) = self.state.as_mut() {
                if let Err(e) = ai_turn(state) {
                    ui.status_message = Some(format!("AI turn error: {e}"));
                    break;
                }
            }
            self.autosave(save_dir);
        }

        let (has_winner, has_pending) = self
            .state
            .as_ref()
            .map_or((false, false), |s| (s.winner.is_some(), s.pending.is_some()));
        if has_winner {
            ui.set_screen(GcScreen::CampaignEnd);
            self.sync_ui(ui);
            GcCommandResult::Stay
        } else if has_pending {
            self.begin_card_pick(ui, save_dir)
        } else {
            self.ensure_selected_fleet();
            ui.set_screen(GcScreen::GalaxyOverview);
            self.sync_ui(ui);
            self.focus_selected_fleet_body(ui);
            GcCommandResult::Stay
        }
    }

    fn find_fleet_source_for(&self, to_body: &str) -> Option<String> {
        let state = self.state.as_ref()?;
        let active = state.active_side;
        if let Some(selected) = &self.selected_fleet_body {
            if state.has_fleet(selected, active) && state.galaxy.are_lane_linked(selected, to_body)
            {
                return Some(selected.clone());
            }
        }
        state
            .fleets
            .iter()
            .find(|(from, f)| f.has(active) && state.galaxy.are_lane_linked(from, to_body))
            .map(|(from, _)| from.clone())
    }

    fn resolve_attack_action(&self, body_id: &str, site_id: &str) -> Option<GcAction> {
        let state = self.state.as_ref()?;
        let active = state.active_side;
        let enemy = 1 - active;
        if state.has_fleet(body_id, active) && !state.has_fleet(body_id, enemy) {
            return Some(GcAction::Land {
                body: body_id.to_owned(),
                site: site_id.to_owned(),
            });
        }
        if let Some(from) = self.find_fleet_source_for(body_id) {
            return Some(GcAction::Move {
                from,
                to: body_id.to_owned(),
                land: Some(site_id.to_owned()),
            });
        }
        let legal = move_actions(state);
        legal.into_iter().find(|act| {
            matches!(act, GcAction::Push { to_site, .. } if to_site == site_id)
        })
    }

    fn ensure_selected_fleet(&mut self) {
        let Some(state) = &self.state else {
            self.selected_fleet_body = None;
            return;
        };
        let active = state.active_side;
        if let Some(cur) = &self.selected_fleet_body {
            if state.has_fleet(cur, active) {
                return;
            }
        }
        self.selected_fleet_body = state
            .fleets
            .iter()
            .find(|(_, f)| f.has(active))
            .map(|(b, _)| b.clone());
    }

    fn focus_selected_fleet_body(&self, ui: &mut GcUiState) {
        if let Some(fleet_body) = &self.selected_fleet_body {
            if let Some(idx) = ui.bodies.iter().position(|b| &b.id == fleet_body) {
                ui.selected_body = idx;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use manifest::galactic::{
        AiTuning, Anchor, Body, BonusDef, Card, CardHint, Economy, EraDef, Lane, LaneEras,
        Scenario, SideDef, Site, SiteMarker, SiteValues, GALAXY_FORMAT,
    };

    fn test_galaxy_def() -> GalaxyDef {
        let mut bodies = BTreeMap::new();
        let make_site = |code: &str| Site {
            map: MapRef {
                game: "bf2".into(),
                code: code.into(),
            },
            role: SiteRole::Ground,
            marker: SiteMarker::Ring,
            values: None,
            tags: Vec::new(),
            links: None,
        };
        let mut nab_sites = BTreeMap::new();
        nab_sites.insert("bf2.nab2".into(), make_site("nab2"));
        nab_sites.insert(
            "bf2.spa1".into(),
            Site {
                map: MapRef {
                    game: "bf2".into(),
                    code: "spa1".into(),
                },
                role: SiteRole::Space,
                marker: SiteMarker::Ring,
                values: None,
                tags: Vec::new(),
                links: None,
            },
        );
        bodies.insert(
            "nab".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Naboo".into(),
                name_key: None,
                anchor: Anchor::Entity("nab".into()),
                model: None,
                sky_world: "nab".into(),
                hold_bonus: None,
                sites: nab_sites,
            },
        );

        let mut tat_sites = BTreeMap::new();
        tat_sites.insert("bf2.tat2".into(), make_site("tat2"));
        bodies.insert(
            "tat".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Tatooine".into(),
                name_key: None,
                anchor: Anchor::Entity("tat".into()),
                model: None,
                sky_world: "tat".into(),
                hold_bonus: None,
                sites: tat_sites,
            },
        );

        let make_side = |code: &str| SideDef {
            name_key: format!("common.sides.{code}.name"),
            fleet_name_key: format!("ifs.freeform.fleet.{code}"),
            base_name_key: format!("ifs.freeform.base.{code}"),
            fleet_class: "gal_prp_assaultship".into(),
            fleet_icon: "icon".into(),
            fleet_stroke: "stroke".into(),
            fleet_explosion: "exp".into(),
        };
        let mut side_defs = BTreeMap::new();
        side_defs.insert("rep".into(), make_side("rep"));
        side_defs.insert("cis".into(), make_side("cis"));
        let mut starts = BTreeMap::new();
        starts.insert("rep".into(), vec!["nab".into()]);
        starts.insert("cis".into(), vec!["tat".into()]);
        let mut bases = BTreeMap::new();
        bases.insert("rep".into(), "bf2.nab2".into());
        bases.insert("cis".into(), "bf2.tat2".into());

        let mut eras = BTreeMap::new();
        eras.insert(
            "cw".into(),
            EraDef {
                sides: ["rep".into(), "cis".into()],
                side_defs,
                bases,
                starts,
            },
        );

        let mut scenarios = BTreeMap::new();
        scenarios.insert(
            "cw_rep".into(),
            Scenario {
                era: "cw".into(),
                name_key: "ifs.freeform.cw_rep".into(),
                human_side: "rep".into(),
                holds: vec!["nab".into()],
            },
        );

        let mut units = BTreeMap::new();
        units.insert("soldier".into(), 0);
        units.insert("pilot".into(), 0);
        units.insert("sniper".into(), 40);

        let mut cards = BTreeMap::new();
        cards.insert(
            "adrenaline".into(),
            Card {
                order: 1,
                bonus: "energy_boost".into(),
                cost: 30,
                mesh: "card".into(),
                hints: vec![CardHint {
                    tag: "any".into(),
                    weight: 4,
                }],
            },
        );

        let mut bonuses = BTreeMap::new();
        bonuses.insert(
            "energy_boost".into(),
            BonusDef {
                params: BTreeMap::from([("stamina_regen_permille".into(), 3000)]),
            },
        );

        GalaxyDef {
            format: GALAXY_FORMAT,
            scene: "bf2_gal1".into(),
            bodies,
            lanes: vec![Lane {
                a: "nab".into(),
                b: "tat".into(),
                eras: LaneEras::All,
            }],
            eras,
            scenarios,
            economy: Economy {
                start_credits: 100,
                fleet_cost_step: 100,
                units,
                cards,
                card_slots: 3,
                site_values: SiteValues {
                    victory: 50,
                    defeat: 20,
                    turn: 20,
                },
                base_values: SiteValues {
                    victory: 100,
                    defeat: 40,
                    turn: 40,
                },
                space_values: SiteValues {
                    victory: 30,
                    defeat: 10,
                    turn: 0,
                },
                hold_bonus: 20,
                base_hold_bonus: 40,
            },
            bonuses,
            ai: AiTuning {
                turn_count: 3,
                fleet_score: 60,
                enemy_value_scale_permille: 1000,
                threat_scale_permille: 1000,
                aggression_permille: 1000,
            },
        }
    }

    fn test_installed_maps() -> BTreeSet<MapRef> {
        BTreeSet::from([
            MapRef {
                game: "bf2".into(),
                code: "nab2".into(),
            },
            MapRef {
                game: "bf2".into(),
                code: "tat2".into(),
            },
            MapRef {
                game: "bf2".into(),
                code: "spa1".into(),
            },
        ])
    }

    #[test]
    fn galactic_session_full_lifecycle_autosave_reload_and_victory() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_session_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "Test Pilot");

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();

        // 1. Start stock scenario -> autosaves and opens GalaxyOverview.
        assert_eq!(
            session.handle_command(
                GcUiCommand::StartScenario {
                    scenario_id: "cw_rep".into(),
                    difficulty: 2,
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.screen, GcScreen::GalaxyOverview);
        assert_eq!(ui.credits, 100);
        assert_eq!(ui.bodies.len(), 2);

        // 2. Purchase a unit and a bonus card.
        assert_eq!(
            session.handle_command(
                GcUiCommand::BuyUnit {
                    unit_id: "sniper".into(),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.credits, 60);
        assert_eq!(
            session.handle_command(
                GcUiCommand::BuyCard {
                    card_id: "adrenaline".into(),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.credits, 30);
        assert_eq!(ui.held_cards[0].as_deref(), Some("adrenaline"));

        // 3. Move fleet from Naboo to Tatooine with landing -> enemy fleet at tat triggers Space battle -> CardPick.
        assert_eq!(
            session.handle_command(
                GcUiCommand::MoveFleet {
                    to_body: "tat".into(),
                    land_site: Some("bf2.tat2".into()),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert_eq!(ui.screen, GcScreen::CardPick);
        assert_eq!(ui.card_pick_side, 0);
        assert_eq!(ui.card_pick_choices.len(), 1);

        // 4. Pick card -> pre-battle autosave written + LaunchBattle returned!
        assert_eq!(
            session.handle_command(
                GcUiCommand::PickCard {
                    side: 0,
                    card_id: Some("adrenaline".into()),
                },
                &mut ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::LaunchBattle
        );
        let space_battle = session.next_battle().expect("space battle ready");
        assert_eq!(space_battle.kind, BattleKind::Space);
        assert_eq!(space_battle.per_side_card[0].as_deref(), Some("adrenaline"));

        // Verify pre-battle autosave persisted `pending`.
        let save_id = session.save_id.clone().expect("save_id set");
        let saved_pre = read_save(&save_dir.join(format!("{save_id}.gcs"))).expect("pre-battle save");
        assert!(saved_pre.pending.is_some());

        // 5. Apply space battle victory -> BattleResult screen + follow-up ground battle queued!
        session
            .apply_battle_outcome(0, &mut ui, &save_dir)
            .expect("apply space outcome");
        assert_eq!(ui.screen, GcScreen::BattleResult);
        let res = ui.battle_result.as_ref().expect("result summary");
        assert!(res.is_space_battle);
        assert!(res.human_won);

        // 6. Reload save into a fresh GcSession to verify persistence across reloads!
        let mut reloaded = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut reloaded_ui = GcUiState::default();
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::OpenSaves { save_mode: false },
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        assert!(reloaded_ui.saves.iter().any(|s| s.id == save_id));
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::LoadGame {
                    save_id: save_id.clone(),
                },
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::Stay
        );
        // Because follow-up ground battle is pending in the autosave, LoadGame enters CardPick!
        assert_eq!(reloaded_ui.screen, GcScreen::CardPick);

        // 7. Pick "No Card" for follow-up ground battle -> LaunchBattle.
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::PickCard {
                    side: 0,
                    card_id: None,
                },
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::LaunchBattle
        );
        let ground_battle = reloaded.next_battle().expect("ground battle ready");
        assert_eq!(ground_battle.kind, BattleKind::Ground);
        assert_eq!(ground_battle.site.as_deref(), Some("bf2.tat2"));

        // 8. Win ground battle on enemy's only site -> CampaignEnd!
        reloaded
            .apply_battle_outcome(0, &mut reloaded_ui, &save_dir)
            .expect("apply ground outcome");
        assert_eq!(reloaded_ui.screen, GcScreen::CampaignEnd);
        let end = reloaded_ui.campaign_end.as_ref().expect("campaign end summary");
        assert_eq!(end.winner_side, 0);
        assert_eq!(end.battles_fought, 2);
        assert_eq!(end.battles_won, 2);

        // 9. ReturnToShell from CampaignEnd.
        assert_eq!(
            reloaded.handle_command(
                GcUiCommand::ReturnToShell,
                &mut reloaded_ui,
                &save_dir,
                "Test Pilot",
            ),
            GcCommandResult::ReturnToShell
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn missing_era_mod_opens_save_read_only() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_readonly_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "ModUser");

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        session.handle_command(
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
            &mut ui,
            &save_dir,
            "ModUser",
        );
        // Tag the saved state with a required era_mod that is not active.
        let state = session.state.as_mut().unwrap();
        state.setup.era_mod = Some("old_republic".into());
        write_save(&save_dir.join("mod_era.gcs"), state).unwrap();

        let mut loader = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut load_ui = GcUiState::default();
        loader.handle_command(
            GcUiCommand::LoadGame {
                save_id: "mod_era".into(),
            },
            &mut load_ui,
            &save_dir,
            "ModUser",
        );
        assert_eq!(
            loader.read_only_reason.as_deref(),
            Some("Needs mod old_republic")
        );
        assert_eq!(
            load_ui.status_message.as_deref(),
            Some("Needs mod old_republic")
        );
        // Mutating action is refused in read-only mode.
        let turn_before = loader.state.as_ref().unwrap().turn;
        loader.handle_command(GcUiCommand::SkipTurn, &mut load_ui, &save_dir, "ModUser");
        assert_eq!(loader.state.as_ref().unwrap().turn, turn_before);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn mod_overlay_and_custom_era_merge_into_session() {
        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_overlay_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let assets_dir = tmp.join("assets");
        let data_dir = tmp.join("openbf_data");
        std::fs::create_dir_all(assets_dir.join("galactic")).unwrap();
        std::fs::create_dir_all(data_dir.join("mods/kotor_mod")).unwrap();
        std::fs::create_dir_all(data_dir.join("galactic/overlays")).unwrap();

        // Build a valid 3-planet triangle so `load_galaxy_def` / `validate` passes (every body >= 2 lanes).
        let mut base_def = test_galaxy_def();
        base_def.bodies.insert(
            "kas".into(),
            Body {
                kind: BodyKind::Planet,
                name: "Kashyyyk".into(),
                name_key: None,
                anchor: Anchor::Entity("kas".into()),
                model: None,
                sky_world: "kas".into(),
                hold_bonus: None,
                sites: BTreeMap::from([(
                    "bf2.kas2".into(),
                    Site {
                        map: MapRef {
                            game: "bf2".into(),
                            code: "kas2".into(),
                        },
                        role: SiteRole::Ground,
                        marker: SiteMarker::Ring,
                        values: None,
                        tags: Vec::new(),
                        links: None,
                    },
                )]),
            },
        );
        base_def.lanes.push(Lane {
            a: "nab".into(),
            b: "kas".into(),
            eras: LaneEras::All,
        });
        base_def.lanes.push(Lane {
            a: "tat".into(),
            b: "kas".into(),
            eras: LaneEras::All,
        });

        // Write base galaxy.ron so load_from_assets_with_data_dir can also be exercised.
        let base_ron = ron::ser::to_string_pretty(&base_def, Default::default()).unwrap();
        std::fs::write(assets_dir.join("galactic/galaxy.ron"), base_ron).unwrap();

        // Mod overlay adds a site to Tatooine.
        let mod_overlay = r#"(
            bodies: {
                "tat": (
                    sites: {
                        "mod.kotor_mod.kor1": (
                            map: (game: "mod:kotor_mod", code: "kor1"),
                            role: Ground,
                        ),
                    },
                ),
            },
        )"#;
        std::fs::write(data_dir.join("mods/kotor_mod/galactic.ron"), mod_overlay).unwrap();

        // User overlay adds a new body "cor" linked to nab & tat.
        let user_overlay = r#"(
            bodies: {
                "cor": (
                    kind: Some(Planet),
                    name: Some("Coruscant"),
                    anchor: Some(Entity("cor")),
                    sites: {
                        "bf2.cor1": (
                            map: (game: "bf2", code: "cor1"),
                            role: Ground,
                        ),
                    },
                ),
            },
            lanes: [
                (a: "cor", b: "nab", eras: All),
                (a: "cor", b: "tat", eras: All),
            ],
        )"#;
        std::fs::write(
            data_dir.join("galactic/overlays/user_extra.ron"),
            user_overlay,
        )
        .unwrap();

        // Malformed user overlay must warn and be skipped without crashing.
        std::fs::write(
            data_dir.join("galactic/overlays/broken.ron"),
            "this is not valid ron (((",
        )
        .unwrap();

        // 1. Test load_from_assets_with_data_dir loads user overlay cleanly.
        let loaded = GcSession::load_from_assets_with_data_dir(&assets_dir, &data_dir, false)
            .expect("load_from_assets_with_data_dir");
        assert!(loaded.def.bodies.contains_key("cor"));

        // 2. Test from_def_and_mods merges mod overlay, user overlay, and custom era.
        let mounted = vec![game::mods_runtime::MountedMod {
            mod_id: "kotor_mod".into(),
            namespace: "kotor_mod".into(),
            folder_name: "kotor_mod".into(),
            display_name: "KOTOR Mod".into(),
            legacy_addon_id: None,
            cache_dir: tmp.join("cache/kotor_mod"),
            source_fingerprint: "fp_kotor_1".into(),
            maps: vec![extensions::mods::ModMapSummary {
                stock_row: None,
                map_key: "kor1".into(),
                legacy_code: "kor1".into(),
                display_name: "Korriban".into(),
                description: String::new(),
                source_lvl: "kor1.lvl".into(),
                variant_title: None,
                modes_cw: Vec::new(),
                modes_gcw: Vec::new(),
                modes_custom_eras: BTreeMap::from([("kotor".into(), vec!["con".into()])]),
                missions: Vec::new(),
                sound_planets: Vec::new(),
                era_overrides: BTreeMap::from([(
                    "kotor".into(),
                    extensions::mods::ModEraMeta {
                        name: Some("Old Republic".into()),
                        icon: None,
                    },
                )]),
            }],
            declared_overrides: Vec::new(),
            replacement_key: String::new(),
            replaces_gameplay: false,
            warnings: Vec::new(),
        }];

        let mut installed = test_installed_maps();
        installed.insert(MapRef {
            game: "bf2".into(),
            code: "kas2".into(),
        });
        installed.insert(MapRef {
            game: "bf2".into(),
            code: "cor1".into(),
        });
        installed.insert(MapRef {
            game: "mod:kotor_mod".into(),
            code: "kor1".into(),
        });

        let mut session = GcSession::from_def_and_mods(
            base_def,
            &data_dir,
            installed,
            &mounted,
            false,
        );
        assert!(session.def.bodies["tat"]
            .sites
            .contains_key("mod.kotor_mod.kor1"));
        assert!(session.def.bodies.contains_key("cor"));
        assert!(session.def.eras.contains_key("kotor"));

        // Start a custom game in the custom era -> GcSetup.mods and GcSetup.era_mod populated!
        let mut ui = GcUiState::default();
        session.sync_ui(&mut ui);
        let kotor_idx = session
            .def
            .eras
            .keys()
            .position(|k| k == "kotor")
            .expect("kotor era index");
        assert_eq!(ui.custom.eras[kotor_idx], "Old Republic");

        let mut custom = ui.custom.clone();
        custom.era_index = kotor_idx;
        let save_dir = saves_dir(&data_dir, "ModTester");
        session.handle_command(
            GcUiCommand::StartCustom(custom),
            &mut ui,
            &save_dir,
            "ModTester",
        );
        let state = session.state.as_ref().expect("custom era game started");
        assert_eq!(state.galaxy.era_id, "kotor");
        assert_eq!(state.setup.era_mod.as_deref(), Some("kotor_mod"));
        assert_eq!(
            state.setup.mods,
            vec![ModStamp {
                id: "kotor_mod".into(),
                version: "fp_kotor_1".into(),
            }]
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn victory_movie_queues_once_for_decided_winner() {
        assert_eq!(victory_movie_name("rep"), "gcwinrep1");
        assert_eq!(victory_movie_name("CIS"), "gcwincis1");
        assert_eq!(victory_movie_name("all"), "gcwinall1");
        assert_eq!(victory_movie_name("imp"), "gcwinimp1");

        let tmp = std::env::temp_dir().join(format!(
            "openbf_gc_movie_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let save_dir = saves_dir(&tmp, "MovieTester");

        let mut session = GcSession::new_with_def(
            test_galaxy_def(),
            test_installed_maps(),
            BTreeSet::new(),
            false,
        );
        let mut ui = GcUiState::default();
        session.handle_command(
            GcUiCommand::StartScenario {
                scenario_id: "cw_rep".into(),
                difficulty: 2,
            },
            &mut ui,
            &save_dir,
            "MovieTester",
        );
        assert_eq!(session.take_victory_movie(), None);

        session.state.as_mut().unwrap().winner = Some(0);
        assert_eq!(session.take_victory_movie().as_deref(), Some("gcwinrep1"));
        assert_eq!(session.take_victory_movie(), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
