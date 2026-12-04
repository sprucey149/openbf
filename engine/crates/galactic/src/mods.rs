//! Mod sites, overlays, frontier placement, custom-era GCs, and missing-mod queries (§4.10).
//!
//! Pure, deterministic Rust with no `HashMap` and no `serde(default)`.

use std::collections::{BTreeMap, BTreeSet};

use manifest::galactic::{
    apply_layer_bodies, union_lanes, validate, validate_era, Anchor, Body, BodyKind, EraDef,
    GalaxyDef, GalaxyLayer, Lane, LaneEras, MapRef, SideDef, Site, SiteMarker, SiteRole,
    BF1_ONLY_BODIES, DEFAULT_SKY_WORLD,
};

use crate::state::GcState;

/// Unused scene slots in `bf2_gal1` reserved for auto-placed mod frontier bodies (§4.10).
pub const FRONTIER_SLOTS: [&str; 5] = ["star08", "star09", "star11", "star14", "star19"];

/// Radius (in galaxy scene units) for generated outer-ring frontier anchors once all
/// [`FRONTIER_SLOTS`] are occupied.
const OUTER_RING_RADIUS: f32 = 24.0;
/// Angular step (radians) between generated outer-ring frontier anchors.
const OUTER_RING_STEP_RAD: f32 = 0.7;

/// Summary of an active mod map fed into [`apply_mod_content`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModMapInput {
    pub mod_id: String,
    pub map_code: String,
    pub name: String,
    pub stock_row: Option<String>,
    pub legacy_code: Option<String>,
    pub sound_planets: Vec<String>,
}

/// Summary of a custom era supplied by an active mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModEraInput {
    pub mod_id: String,
    pub era_id: String,
    pub sides: [String; 2],
    pub side_names: [String; 2],
}

/// Merge mod overlays, auto-placed mod maps, and custom eras into a base [`GalaxyDef`] (§4.10).
///
/// Returns the validated merged definition along with any non-fatal warnings (such as a custom
/// era whose graph failed `validate_era` and was left out).
pub fn apply_mod_content(
    def: &GalaxyDef,
    overlays: &[GalaxyLayer],
    mod_maps: &[ModMapInput],
    mod_eras: &[ModEraInput],
) -> Result<(GalaxyDef, Vec<String>), String> {
    let mut merged = def.clone();
    let mut warnings: Vec<String> = Vec::new();
    let mut extra_lanes: Vec<Lane> = Vec::new();

    // 1. Explicit GC overlays take highest precedence.
    let mut overlay_maps: BTreeSet<(String, String)> = BTreeSet::new();
    for layer in overlays {
        apply_layer_bodies(&mut merged.bodies, layer)?;
        for lb in layer.bodies.values() {
            for ls in lb.sites.values() {
                overlay_maps.insert((ls.map.game.clone(), ls.map.code.clone()));
            }
        }
        extra_lanes.extend(layer.lanes.iter().cloned());
    }

    // 2. Auto-place remaining mod maps in §4.10 precedence order.
    let mut outer_ring_index: usize = 0;
    for input in mod_maps {
        let game = format!("mod:{}", input.mod_id);
        if overlay_maps.contains(&(game.clone(), input.map_code.clone())) {
            continue;
        }
        // Mod modes or eras on a stock map: no new site.
        if input.stock_row.is_some() {
            continue;
        }

        let site_id = format!("mod.{}.{}", input.mod_id, input.map_code);
        if merged.bodies.values().any(|b| b.sites.contains_key(&site_id)) {
            continue;
        }

        let site = Site {
            map: MapRef {
                game,
                code: input.map_code.clone(),
            },
            role: SiteRole::Ground,
            marker: SiteMarker::Ring,
            values: None,
            tags: Vec::new(),
            links: None,
        };

        // Precedence 3: legacy_code 3-char lowercase prefix matches an existing non-star body
        // and is not already a stock site on that body.
        if let Some(body_id) = match_legacy_code(&merged, input.legacy_code.as_deref()) {
            if let Some(body) = merged.bodies.get_mut(&body_id) {
                body.sites.insert(site_id, site);
                continue;
            }
        }

        // Precedence 4: single sound_planets entry matching an existing non-star body id.
        if let Some(body_id) = match_sound_planet(&merged, &input.sound_planets) {
            if let Some(body) = merged.bodies.get_mut(&body_id) {
                body.sites.insert(site_id, site);
                continue;
            }
        }

        // Precedence 5: create a new frontier body with >=2 All-era lanes.
        let link_targets = pick_frontier_link_targets(&merged);
        let anchor = next_frontier_anchor(&merged, &mut outer_ring_index);
        let body_id = unique_frontier_body_id(&merged, &input.mod_id, &input.map_code);
        let body_name = if input.name.is_empty() {
            input.map_code.clone()
        } else {
            input.name.clone()
        };

        let mut sites = BTreeMap::new();
        sites.insert(site_id, site);
        merged.bodies.insert(
            body_id.clone(),
            Body {
                kind: BodyKind::Planet,
                name: body_name,
                name_key: None,
                anchor,
                model: None,
                sky_world: DEFAULT_SKY_WORLD.into(),
                hold_bonus: None,
                sites,
            },
        );
        for target in link_targets {
            extra_lanes.push(Lane {
                a: body_id.clone(),
                b: target,
                eras: LaneEras::All,
            });
        }
    }

    // Union all lanes against stock eras before validating custom eras.
    let stock_eras: Vec<String> = merged.eras.keys().cloned().collect();
    merged.lanes = union_lanes(merged.lanes.into_iter().chain(extra_lanes), &stock_eras)?;

    // 3. Add custom eras with GCW fleet/icon fallbacks, no bases, and random starts.
    let fallback_era = merged
        .eras
        .get("gcw")
        .or_else(|| merged.eras.values().next())
        .cloned();
    for era_input in mod_eras {
        if merged.eras.contains_key(&era_input.era_id) {
            warnings.push(format!(
                "custom era {} (mod {}) skipped: era id already exists",
                era_input.era_id, era_input.mod_id
            ));
            continue;
        }
        if era_input.sides[0].is_empty()
            || era_input.sides[1].is_empty()
            || era_input.sides[0] == era_input.sides[1]
        {
            warnings.push(format!(
                "custom era {} (mod {}) skipped: invalid side pair",
                era_input.era_id, era_input.mod_id
            ));
            continue;
        }

        let era_def = build_mod_era_def(era_input, fallback_era.as_ref());
        merged.eras.insert(era_input.era_id.clone(), era_def);
        if let Err(err) = validate_era(&merged, &era_input.era_id) {
            merged.eras.remove(&era_input.era_id);
            warnings.push(format!(
                "custom era {} (mod {}) excluded: {}",
                era_input.era_id, era_input.mod_id, err
            ));
        }
    }

    validate(&merged)?;
    Ok((merged, warnings))
}

/// Returns the missing era mod id if the saved campaign's custom era mod is not currently active.
///
/// Used by the load screen to open the save read-only as "needs mod `<name>`" without modifying
/// the save file (§4.10).
pub fn missing_era_mod<'a>(
    state: &'a GcState,
    active_mod_ids: &BTreeSet<String>,
) -> Option<&'a str> {
    let era_mod = state.setup.era_mod.as_deref()?;
    if active_mod_ids.contains(era_mod) {
        None
    } else {
        Some(era_mod)
    }
}

/// Returns the sorted, deduplicated list of mod ids referenced by a saved campaign that are not
/// currently active (§4.10).
pub fn missing_mods(state: &GcState, active_mod_ids: &BTreeSet<String>) -> Vec<String> {
    let mut missing: BTreeSet<String> = BTreeSet::new();
    for stamp in &state.setup.mods {
        if !active_mod_ids.contains(&stamp.id) {
            missing.insert(stamp.id.clone());
        }
    }
    if let Some(era_mod) = &state.setup.era_mod {
        if !active_mod_ids.contains(era_mod) {
            missing.insert(era_mod.clone());
        }
    }
    for body in state.galaxy.bodies.values() {
        for site in body.sites.values() {
            if let Some(mod_id) = site.map.game.strip_prefix("mod:") {
                if !mod_id.is_empty() && !active_mod_ids.contains(mod_id) {
                    missing.insert(mod_id.to_owned());
                }
            }
        }
    }
    missing.into_iter().collect()
}

fn match_legacy_code(def: &GalaxyDef, legacy_code: Option<&str>) -> Option<String> {
    let legacy_lc = legacy_code?.to_ascii_lowercase();
    let prefix: String = legacy_lc.chars().take(3).collect();
    if prefix.len() != 3 {
        return None;
    }
    let body = def.bodies.get(&prefix)?;
    if body.kind == BodyKind::Star {
        return None;
    }
    let is_stock_site = body.sites.values().any(|s| {
        (s.map.game == "bf1" || s.map.game == "bf2")
            && s.map.code.eq_ignore_ascii_case(&legacy_lc)
    });
    if is_stock_site {
        return None;
    }
    Some(prefix)
}

fn match_sound_planet(def: &GalaxyDef, sound_planets: &[String]) -> Option<String> {
    if sound_planets.len() != 1 {
        return None;
    }
    let id = sound_planets[0].to_ascii_lowercase();
    let body = def.bodies.get(&id)?;
    if body.kind == BodyKind::Star {
        return None;
    }
    Some(id)
}

fn next_frontier_anchor(def: &GalaxyDef, outer_ring_index: &mut usize) -> Anchor {
    for &slot in &FRONTIER_SLOTS {
        if !is_slot_used(def, slot) {
            return Anchor::Slot(slot.to_owned());
        }
    }
    let angle = (*outer_ring_index as f32) * OUTER_RING_STEP_RAD;
    *outer_ring_index += 1;
    let x = OUTER_RING_RADIUS * angle.cos();
    let z = OUTER_RING_RADIUS * angle.sin();
    Anchor::Pos([x, 0.0, z])
}

fn is_slot_used(def: &GalaxyDef, slot: &str) -> bool {
    if def.bodies.contains_key(slot) {
        return true;
    }
    def.bodies.values().any(|b| match &b.anchor {
        Anchor::Slot(s) | Anchor::Entity(s) => s == slot,
        Anchor::Pos(_) => false,
    })
}

fn pick_frontier_link_targets(def: &GalaxyDef) -> Vec<String> {
    // Prefer non-star bodies that are not BF1-only, so the frontier body keeps >= 2 lanes
    // even when BF1-only bodies (Bespin, Rhen Var) are omitted during `validate_era`.
    let mut targets: Vec<String> = def
        .bodies
        .iter()
        .filter(|(id, b)| b.kind != BodyKind::Star && !BF1_ONLY_BODIES.contains(&id.as_str()))
        .map(|(id, _)| id.clone())
        .take(2)
        .collect();

    if targets.len() < 2 {
        for (id, b) in &def.bodies {
            if targets.len() >= 2 {
                break;
            }
            if b.kind != BodyKind::Star && !targets.contains(id) {
                targets.push(id.clone());
            }
        }
    }
    if targets.len() < 2 {
        for id in def.bodies.keys() {
            if targets.len() >= 2 {
                break;
            }
            if !targets.contains(id) {
                targets.push(id.clone());
            }
        }
    }
    targets
}

fn sanitize_id(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            let lc = c.to_ascii_lowercase();
            if lc.is_ascii_lowercase() || lc.is_ascii_digit() || lc == '_' {
                lc
            } else {
                '_'
            }
        })
        .collect()
}

fn unique_frontier_body_id(def: &GalaxyDef, mod_id: &str, map_code: &str) -> String {
    let base = sanitize_id(&format!("mod_{mod_id}_{map_code}"));
    if !def.bodies.contains_key(&base) {
        return base;
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}_{suffix}");
        if !def.bodies.contains_key(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn build_mod_era_def(input: &ModEraInput, fallback_era: Option<&EraDef>) -> EraDef {
    let mut side_defs = BTreeMap::new();
    for idx in 0..2 {
        let code = &input.sides[idx];
        let display_name = &input.side_names[idx];
        let fb = fallback_era.and_then(|e| {
            e.side_defs
                .get(&e.sides[idx])
                .or_else(|| e.side_defs.values().next())
        });
        let name_key = if !display_name.is_empty() {
            display_name.clone()
        } else {
            code.clone()
        };
        let fleet_name_key = fb
            .map(|d| d.fleet_name_key.clone())
            .unwrap_or_else(|| format!("ifs.freeform.fleet.{code}"));
        let base_name_key = fb
            .map(|d| d.base_name_key.clone())
            .unwrap_or_else(|| format!("ifs.freeform.base.{code}"));
        let fleet_class = fb
            .map(|d| d.fleet_class.clone())
            .unwrap_or_else(|| "gal_prp_all".into());
        let fleet_icon = fb
            .map(|d| d.fleet_icon.clone())
            .unwrap_or_else(|| "all_fleet_normal_icon".into());
        let fleet_stroke = fb
            .map(|d| d.fleet_stroke.clone())
            .unwrap_or_else(|| "all_fleet_normal_stroke".into());
        let fleet_explosion = fb
            .map(|d| d.fleet_explosion.clone())
            .unwrap_or_else(|| "gal_sfx_explosion".into());

        side_defs.insert(
            code.clone(),
            SideDef {
                name_key,
                fleet_name_key,
                base_name_key,
                fleet_class,
                fleet_icon,
                fleet_stroke,
                fleet_explosion,
            },
        );
    }

    EraDef {
        sides: input.sides.clone(),
        side_defs,
        bases: BTreeMap::new(),
        starts: BTreeMap::new(),
    }
}
