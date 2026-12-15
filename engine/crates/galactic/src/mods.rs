//! Mod sites, overlays, frontier placement, custom-era GCs, and missing-mod queries (§4.10).
//!
//! Pure, deterministic Rust with no `HashMap` and no `serde(default)`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use manifest::galactic::{
    apply_layer_bodies, mod_site_id, union_lanes, validate, validate_era, Anchor, Body, BodyKind,
    EraDef, GalaxyDef, GalaxyLayer, Lane, LaneEras, MapRef, Retired, SideDef, Site, SiteMarker,
    SiteRole, BF1_ONLY_BODIES, DEFAULT_SKY_WORLD,
};

use serde::Deserialize;

use crate::state::GcState;

/// Unused scene slots in `bf2_gal1` reserved for auto-placed mod frontier bodies (§4.10).
pub const FRONTIER_SLOTS: [&str; 5] = ["star08", "star09", "star11", "star14", "star19"];

/// Once all [`FRONTIER_SLOTS`] are taken, frontier bodies go on an outer ring: an ellipse
/// around the galaxy's bodies, this far (galaxy scene units) outside their bounds.
/// OURS: a layout choice; it keeps the ring on the stock overview screen.
/// measure: the ring on screen in the 3D overview at 4:3 and 16:9.
const OUTER_RING_MARGIN: f32 = 24.0;
/// The ring's centre and half extents when no body has a known position (no scene data):
/// the stock galaxy's bounds.
const OUTER_RING_FALLBACK: ([f32; 2], [f32; 2]) = ([21.0, 21.5], [196.0, 142.5]);
/// Angular step (radians) between outer-ring frontier anchors: the golden angle, so no two
/// bodies ever share a place however many there are.
const OUTER_RING_STEP_RAD: f32 = 2.399_963;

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
/// `scene_positions` maps lowercase galaxy-scene entity names (`tat`, `star08`) to their
/// positions, as [`scene_positions`] reads them; frontier bodies link to their nearest
/// neighbours by it. An overlay's era starts fill a custom era that has none, and its
/// scenarios (an imported PC mod GC) join under their own ids. Returns the validated merged
/// definition along with any non-fatal warnings (such as a custom era whose graph failed
/// `validate_era`, or a scenario that names a missing body, and was left out).
pub fn apply_mod_content(
    def: &GalaxyDef,
    overlays: &[GalaxyLayer],
    mod_maps: &[ModMapInput],
    mod_eras: &[ModEraInput],
    scene_positions: &BTreeMap<String, [f32; 3]>,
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

        let map = MapRef {
            game,
            code: input.map_code.clone(),
        };
        // The same map listed twice is already placed; nothing is lost by skipping it.
        if merged
            .bodies
            .values()
            .any(|b| b.sites.values().any(|s| s.map == map))
        {
            continue;
        }
        // Two different maps never share an id, so no map is ever dropped (§4.10).
        let site_id = unique_site_id(&merged, &mod_site_id(&input.mod_id, &input.map_code));

        let site = Site {
            map,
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

        // Precedence 5: create a new frontier body linked to its two nearest bodies or star
        // nodes by galaxy position.
        let anchor = next_frontier_anchor(&merged, &mut outer_ring_index, scene_positions);
        let own_pos = anchor_position(&anchor, scene_positions);
        let link_targets =
            pick_frontier_link_targets(&merged, &extra_lanes, own_pos, scene_positions);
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
                retired_hold_bonus: Retired::ABSENT,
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

    // 4. Overlay era starts, then overlay scenarios (an imported PC mod GC's fixed start).
    for layer in overlays {
        for (era_id, le) in &layer.eras {
            let Some(era) = merged.eras.get_mut(era_id) else {
                continue;
            };
            if !era.starts.is_empty() || le.starts.is_empty() {
                continue;
            }
            for (side, bodies) in &le.starts {
                let known: Vec<String> = bodies
                    .iter()
                    .filter(|b| merged.bodies.contains_key(*b))
                    .cloned()
                    .collect();
                if era.sides.contains(side) && !known.is_empty() {
                    era.starts.insert(side.clone(), known);
                }
            }
        }
    }
    for layer in overlays {
        for (id, scenario) in &layer.scenarios {
            let skip = if merged.scenarios.contains_key(id) {
                Some("scenario id already exists".to_owned())
            } else if let Some(era) = merged.eras.get(&scenario.era) {
                if !era.sides.contains(&scenario.human_side) {
                    Some(format!("side {} is not in its era", scenario.human_side))
                } else {
                    scenario
                        .holds
                        .iter()
                        .find(|b| !merged.bodies.contains_key(*b))
                        .map(|b| format!("holds {b}, not a body"))
                }
            } else {
                Some(format!("era {} is not available", scenario.era))
            };
            match skip {
                Some(why) => warnings.push(format!("scenario {id} skipped: {why}")),
                None => {
                    merged.scenarios.insert(id.clone(), scenario.clone());
                }
            }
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
        (s.map.game == "bf1" || s.map.game == "bf2") && s.map.code.eq_ignore_ascii_case(&legacy_lc)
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

fn next_frontier_anchor(
    def: &GalaxyDef,
    outer_ring_index: &mut usize,
    scene: &BTreeMap<String, [f32; 3]>,
) -> Anchor {
    for &slot in &FRONTIER_SLOTS {
        if !is_slot_used(def, slot) {
            return Anchor::Slot(slot.to_owned());
        }
    }
    let (centre, half) = outer_ring(def, scene);
    let angle = (*outer_ring_index as f32) * OUTER_RING_STEP_RAD;
    *outer_ring_index += 1;
    let x = centre[0] + (half[0] + OUTER_RING_MARGIN) * angle.cos();
    let z = centre[1] + (half[1] + OUTER_RING_MARGIN) * angle.sin();
    Anchor::Pos([x, 0.0, z])
}

/// The outer ring's centre and half extents (x, z): the bounds of every body at a scene
/// entity or slot. Bodies at a free position (the ring's own) are left out, so the ring
/// keeps its size as it fills.
fn outer_ring(def: &GalaxyDef, scene: &BTreeMap<String, [f32; 3]>) -> ([f32; 2], [f32; 2]) {
    let placed: Vec<[f32; 3]> = def
        .bodies
        .values()
        .filter(|b| !matches!(b.anchor, Anchor::Pos(_)))
        .filter_map(|b| anchor_position(&b.anchor, scene))
        .collect();
    if placed.is_empty() {
        return OUTER_RING_FALLBACK;
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in placed {
        for (i, v) in [p[0], p[2]].into_iter().enumerate() {
            lo[i] = lo[i].min(v);
            hi[i] = hi[i].max(v);
        }
    }
    (
        [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0],
        [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0],
    )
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

/// Galaxy-scene positions by lowercase entity name, read from a baked scene directory
/// (`bf2_gal1`). Only the instance names and translations are read.
pub fn scene_positions(scene_dir: &Path) -> Result<BTreeMap<String, [f32; 3]>, String> {
    #[derive(Deserialize)]
    struct SceneInstance {
        name: String,
        translation: [f32; 3],
    }
    #[derive(Deserialize)]
    struct SceneInstances {
        instances: Vec<SceneInstance>,
    }
    let path = scene_dir.join("manifest.ron");
    let text =
        pak::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let scene: SceneInstances =
        ron::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    Ok(scene
        .instances
        .into_iter()
        .map(|i| (i.name.to_ascii_lowercase(), i.translation))
        .collect())
}

fn anchor_position(anchor: &Anchor, scene: &BTreeMap<String, [f32; 3]>) -> Option<[f32; 3]> {
    match anchor {
        Anchor::Pos(p) => Some(*p),
        Anchor::Entity(name) | Anchor::Slot(name) => scene.get(&name.to_ascii_lowercase()).copied(),
    }
}

fn distance_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum()
}

/// The two bodies or star nodes a new frontier body links to (§4.10): the nearest by galaxy
/// position, ties broken by id. Candidates are left out where a lane to them could break the
/// two-lane rule of `validate_era`:
/// - BF1-only bodies (Bespin, Rhen Var), which drop out of some graphs;
/// - star nodes without a lane for every era (an `All` lane to a body that is not BF1-only),
///   which would otherwise become a node with one lane in some era.
///
/// Bodies with no known position (no scene data) come after every positioned one, by id.
fn pick_frontier_link_targets(
    def: &GalaxyDef,
    pending_lanes: &[Lane],
    own_pos: Option<[f32; 3]>,
    scene: &BTreeMap<String, [f32; 3]>,
) -> Vec<String> {
    let bf1_only = |id: &str| BF1_ONLY_BODIES.contains(&id);
    let in_every_era = |id: &str| {
        def.lanes.iter().chain(pending_lanes).any(|l| {
            l.eras == LaneEras::All
                && ((l.a == id && !bf1_only(&l.b)) || (l.b == id && !bf1_only(&l.a)))
        })
    };
    let mut ranked: Vec<(Option<f32>, &String)> = def
        .bodies
        .iter()
        .filter(|(id, b)| !bf1_only(id) && (b.kind != BodyKind::Star || in_every_era(id)))
        .map(|(id, b)| {
            let dist = own_pos
                .zip(anchor_position(&b.anchor, scene))
                .map(|(own, pos)| distance_sq(own, pos));
            (dist, id)
        })
        .collect();
    // Positioned first, nearest first; then the rest; ids break every tie.
    ranked.sort_by(|(da, ia), (db, ib)| match (da, db) {
        (Some(a), Some(b)) => a.total_cmp(b).then_with(|| ia.cmp(ib)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => ia.cmp(ib),
    });
    let mut targets: Vec<String> = ranked
        .into_iter()
        .take(2)
        .map(|(_, id)| id.clone())
        .collect();

    // A galaxy too small for two such candidates falls back to any body, by id.
    for id in def.bodies.keys() {
        if targets.len() >= 2 {
            break;
        }
        if !targets.contains(id) {
            targets.push(id.clone());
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

/// `base`, or `base_2`, `base_3`, ... if a site already uses it.
fn unique_site_id(def: &GalaxyDef, base: &str) -> String {
    let taken = |id: &str| def.bodies.values().any(|b| b.sites.contains_key(id));
    if !taken(base) {
        return base.to_owned();
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}_{suffix}");
        if !taken(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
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
        site_values: BTreeMap::new(),
    }
}
