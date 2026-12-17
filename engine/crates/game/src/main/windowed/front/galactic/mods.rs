//! Save paths, mod/overlay loading, and display labels for Galactic Conquest.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use galactic::{
    GcDifficulty, GcSetupKind, GcState, ModEraInput, ModMapInput, ModStamp, SideController,
    VictoryRule,
};
use manifest::galactic::{GalaxyDef, GalaxyLayer, MapRef, SiteRole};
use ui::shell_ps2::galactic::{GcCustomSetup, GcVictoryType};

/// Per-profile Galactic Conquest save directory: `<data_dir>/galactic/<owner_profile>/`.
pub fn saves_dir(data_dir: &Path, owner_profile: &str) -> PathBuf {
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

/// Whether the planet screen lists `site`: every site but a space battle,
/// which only happens when fleets meet. The globe framing counts the same.
pub fn site_is_listed(site: &manifest::galactic::Site) -> bool {
    site.role != SiteRole::Space
}

/// The campaign's own autosave slot: `<scenario>_auto`, or
/// `custom_<era>_auto` for a custom galaxy, with `lan_` before it for a LAN
/// campaign (so the host's LAN campaign never overwrites its single-player
/// one). Manual saves never get these names (Save As New numbers them per
/// profile), so autosave never overwrites one, whichever save the campaign
/// was loaded from.
pub fn autosave_id(state: &GcState) -> String {
    let lan = if is_lan_state(state) { "lan_" } else { "" };
    match &state.setup.kind {
        GcSetupKind::Scenario(id) => format!("{lan}{id}_auto"),
        GcSetupKind::Custom(c) => format!("{lan}custom_{}_auto", c.era),
    }
}

/// A LAN campaign: some side is commanded over LAN (its save is listed "LAN").
pub fn is_lan_state(state: &GcState) -> bool {
    state
        .sides
        .iter()
        .any(|s| matches!(s.controller, SideController::LanCommander(_)))
}

/// Scan `assets_dir` (and mounted content mods) for installed maps as `MapRef`s.
pub fn installed_maps_in(assets_dir: &Path) -> BTreeSet<MapRef> {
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

pub(super) fn active_mod_stamps_runtime() -> Vec<ModStamp> {
    game::mods_runtime::active_mods()
        .into_iter()
        .map(|m| ModStamp {
            id: m.mod_id,
            version: m.source_fingerprint,
        })
        .collect()
}

/// Victory movie name for a GC winning side (`gcwinrep1`, `gcwincis1`, `gcwinall1`, `gcwinimp1`).
pub fn victory_movie_name(side_code: &str) -> String {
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

/// Scan `<data_dir>/mods/<mod_id>/galactic.ron` for each active mod (else the overlay
/// `bake mod-convert` imported from the mod's PC Galactic Conquest, in its cache) and
/// `<data_dir>/galactic/overlays/*.ron` for user overlays, parsing each existing file as a
/// [`GalaxyLayer`]. Each layer comes with the mod it belongs to (`None` for a user overlay).
/// Read/parse errors are logged and skipped. An imported overlay is trimmed to `base` first
/// ([`trim_imported_overlay`]), so a stale import never sinks the whole mod merge.
pub(in crate::windowed) fn load_overlays_from_data_dir(
    data_dir: &Path,
    mounted: &[game::mods_runtime::MountedMod],
    base: &GalaxyDef,
) -> Vec<(Option<String>, GalaxyLayer)> {
    let mut overlays = Vec::new();
    let mut imported = Vec::new();
    let mods_root = data_dir.join("mods");
    for m in mounted {
        let by_id = mods_root.join(&m.mod_id).join("galactic.ron");
        let candidate = if by_id.is_file() {
            Some(by_id)
        } else if !m.folder_name.is_empty() && m.folder_name != m.mod_id {
            let by_folder = mods_root.join(&m.folder_name).join("galactic.ron");
            by_folder.is_file().then_some(by_folder)
        } else {
            None
        };
        if let Some(path) = candidate {
            if let Some(layer) = parse_overlay_file(&path) {
                overlays.push((Some(m.mod_id.clone()), layer));
            }
            continue;
        }
        let path = m.cache_dir.join(extensions::mods::MOD_CACHE_GC_OVERLAY);
        if path.is_file() {
            if let Some(layer) = parse_overlay_file(&path) {
                imported.push((m.mod_id.clone(), layer));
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
                overlays.push((None, layer));
            }
        }
    }

    // Imported overlays come last: a hand-written placement of the same map wins.
    for (mod_id, layer) in imported {
        let placed: BTreeSet<MapRef> = overlays
            .iter()
            .flat_map(|(_, l)| l.bodies.values())
            .flat_map(|b| b.sites.values().map(|s| s.map.clone()))
            .collect();
        let (layer, notes) = trim_imported_overlay(layer, base, &placed);
        for n in notes {
            eprintln!("galactic: imported GC of mod {mod_id}: {n}");
        }
        overlays.push((Some(mod_id), layer));
    }
    overlays
}

/// An imported overlay as the merge can take it: sites only on bodies `base` has, none whose
/// map an earlier overlay already placed, and lanes only between bodies `base` has. The
/// importer checks the same against the galaxy it was baked with; this guards a mod cache
/// that outlived that galaxy. Returns what was left out.
pub(in crate::windowed) fn trim_imported_overlay(
    mut layer: GalaxyLayer,
    base: &GalaxyDef,
    placed: &BTreeSet<MapRef>,
) -> (GalaxyLayer, Vec<String>) {
    let mut notes = Vec::new();
    layer.bodies.retain(|id, body| {
        if !base.bodies.contains_key(id) {
            notes.push(format!(
                "body {id} is not in the galaxy; its sites are left out"
            ));
            return false;
        }
        body.sites.retain(|site_id, site| {
            let keep = !placed.contains(&site.map);
            if !keep {
                notes.push(format!(
                    "site {site_id} is already placed by another overlay"
                ));
            }
            keep
        });
        !body.sites.is_empty()
    });
    layer.lanes.retain(|l| {
        let keep = base.bodies.contains_key(&l.a) && base.bodies.contains_key(&l.b);
        if !keep {
            notes.push(format!(
                "lane {}-{} names a body not in the galaxy",
                l.a, l.b
            ));
        }
        keep
    });
    (layer, notes)
}

/// The custom eras mod overlays declare, as merge inputs (an overlay's sides come before the
/// ones read from the mod's mission files, plan 4.10). A user overlay's eras belong to no mod
/// and are left out.
pub(super) fn overlay_era_inputs(overlays: &[(Option<String>, GalaxyLayer)]) -> Vec<ModEraInput> {
    let mut out: Vec<ModEraInput> = Vec::new();
    for (mod_id, layer) in overlays {
        for (era_id, era) in &layer.eras {
            let Some(mod_id) = mod_id else {
                eprintln!("galactic: user overlay era {era_id} left out: it names no mod");
                continue;
            };
            if out.iter().any(|e| &e.era_id == era_id) {
                continue;
            }
            let name = |i: usize| {
                if era.side_names[i].is_empty() {
                    side_display_name(&era.sides[i])
                } else {
                    era.side_names[i].clone()
                }
            };
            out.push(ModEraInput {
                mod_id: mod_id.clone(),
                era_id: era_id.clone(),
                sides: era.sides.clone(),
                side_names: [name(0), name(1)],
            });
        }
    }
    out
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

/// What the mounted mods add to the galaxy definition.
pub(super) struct ModInputs {
    pub(super) maps: Vec<ModMapInput>,
    pub(super) eras: Vec<ModEraInput>,
    /// Custom era id -> supplying mod id.
    pub(super) era_mod_map: BTreeMap<String, String>,
    /// Custom era id -> display name from the mod's `era_overrides`.
    pub(super) era_display_names: BTreeMap<String, String>,
}

pub(super) fn gather_mod_inputs(
    mounted: &[game::mods_runtime::MountedMod],
    overlay_eras: Vec<ModEraInput>,
) -> ModInputs {
    let mut mod_maps = Vec::new();
    let mut era_mod_map: BTreeMap<String, String> = overlay_eras
        .iter()
        .map(|e| (e.era_id.clone(), e.mod_id.clone()))
        .collect();
    let mut mod_eras = overlay_eras;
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

    ModInputs {
        maps: mod_maps,
        eras: mod_eras,
        era_mod_map,
        era_display_names,
    }
}

/// The GC difficulty tier (1 Easy .. 4 Elite) for a profile's Options
/// difficulty. Scenario Select, a LAN host's campaign and a custom campaign
/// all start from it, since the GC screens have no difficulty row of their own.
pub fn gc_tier_from_profile(d: core::skill::Difficulty) -> u8 {
    game::shell_ia::ia_level(d) as u8
}

pub(super) fn difficulty_from_tier(tier: u8) -> GcDifficulty {
    match tier {
        1 => GcDifficulty::Easy,
        2 => GcDifficulty::Normal,
        3 => GcDifficulty::Hard,
        _ => GcDifficulty::Elite,
    }
}

pub(super) fn victory_from_custom(custom: &GcCustomSetup) -> VictoryRule {
    match custom.victory_type {
        GcVictoryType::TotalConquest => VictoryRule::TotalConquest,
        GcVictoryType::TurnLimit => VictoryRule::TurnLimit(custom.turn_limit),
        GcVictoryType::CreditsLimit => VictoryRule::CreditLimit(custom.credit_limit),
        GcVictoryType::BaseConquest => VictoryRule::BaseConquest,
    }
}

pub(super) fn victory_goal_label(rule: VictoryRule) -> String {
    match rule {
        VictoryRule::TotalConquest => "Total Conquest".into(),
        VictoryRule::TurnLimit(n) => format!("Turn Limit ({n})"),
        VictoryRule::CreditLimit(c) => {
            format!("Credits Limit ({})", ui::shell_ps2::galactic::gc_credits(c))
        }
        VictoryRule::BaseConquest => "Base Conquest".into(),
    }
}

pub(super) fn era_display_name(era_id: &str) -> String {
    match era_id {
        "cw" => "Clone Wars".into(),
        "gcw" => "Galactic Civil War".into(),
        other => other.to_owned(),
    }
}

pub(super) fn side_display_name(code: &str) -> String {
    match code {
        "rep" => "Republic".into(),
        "cis" => "CIS".into(),
        "all" => "Rebels".into(),
        "imp" => "Empire".into(),
        other => other.to_uppercase(), // typography: an unknown code shown as is
    }
}

pub(super) fn unit_display_name(unit_id: &str) -> String {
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

pub(super) fn card_display_name(card_id: &str) -> String {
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

pub(super) fn map_source_label(map: &MapRef) -> String {
    match map.game.as_str() {
        "bf1" => "(BF1)".into(),
        "bf2" => "(BF2)".into(),
        other => other
            .strip_prefix("mod:")
            .map_or_else(|| format!("({other})"), |m| format!("({m})")),
    }
}

pub(super) fn site_display_name(body_name: &str, site_id: &str, map: &MapRef) -> String {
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
