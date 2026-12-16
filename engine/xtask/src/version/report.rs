//! Measurement receipt builder and generated doc block updater
//! (ported from scripts/version_report.py).
//!
//!     cargo xtask version report CENSUS.json ... [--heights ...] [--shapes ...] [--terrain ...] --out measurements.json
//!     cargo xtask version report --update-doc analysis/version-diff.md --receipt measurements.json

use super::census::{
    self, CategoryCompare, CensusCompareDoc, CensusDoc, CensusError, EntityKindCounts, FieldAtom,
    FileEntry, SourceInfo, ValueSummary,
};
use super::collision::{CollisionDoc, CollisionGapBands};
use super::geometry::{
    self, index_collision, index_routes, index_terrain, pair_collision_indexes, CollisionChanges,
    CountOrNm, GeomCategoryCompare, GeomKey, GeometrySection, KeyAtom, NumVal, OrdF64,
    WorldKindCounts,
};
use super::heights::{HeightsDoc, HeightsSummary};
use super::sky::SkyVal;
use super::terrain_play::{TerrainPlayDoc, TerrainPlayReport};
use crate::json::{self, Style, Value};
use crate::util::{repo_root, usage};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const PAIRS: &[&str] = &[
    "bf1_ps2_vs_bf1_xbox",
    "bf1_ps2_vs_bf1_pc",
    "bf1_xbox_vs_bf1_pc",
    "bf2_ps2_vs_bf2_xbox",
    "bf2_ps2_vs_bf2_pc",
    "bf2_xbox_vs_bf2_pc",
];

const PROPERTY_NAMES: &[&str] = &[
    "MaxDistance",
    "LockOnRange",
    "OmniRadius",
    "DamageStartPercent",
    "RoundsPerClip",
    "NumParticles",
    "MaxHealth",
    "Velocity",
    "Damage",
];

const LEGACY_SCRIPTS: &[&str] = &[
    "version_census.py",
    "version_geometry.py",
    "gen_missions.py",
    "extract_lua.py",
    "version_report.py",
    "version_heights.py",
    "version_collision.py",
    "version_terrain_play.py",
    "version_sky.py",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceReceipt {
    pub animation_names_resolved: i64,
    pub animation_registry_sha256: Option<String>,
    pub census_sha256: String,
    pub content: i64,
    pub entities: i64,
    pub entity_kinds: BTreeMap<String, i64>,
    pub errors: Vec<CensusError>,
    pub geometry: BTreeMap<String, i64>,
    pub lvl_files: i64,
    pub lvl_files_sha256: String,
    pub missions: i64,
    pub source: SourceInfo,
    pub unmeasured: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CategoryStats {
    pub changed: i64,
    pub compared: i64,
    pub left_only_count: i64,
    pub right_only_count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ValueStats {
    pub changed: i64,
    pub compared: i64,
    pub left_only: i64,
    pub right_only: i64,
    pub unmeasured: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NameSetStats {
    pub compared: i64,
    pub left_only_count: i64,
    pub right_only_count: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContentOnlyByKind {
    pub left_only: BTreeMap<String, i64>,
    pub right_only: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeomStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_kind: Option<BTreeMap<String, WorldKindCounts>>,
    pub changed: i64,
    pub compared: i64,
    pub field_changes: BTreeMap<String, i64>,
    pub left_only_count: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_nodes_count: Option<i64>,
    pub right_only_count: i64,
    #[serde(
        default,
        rename = "root_motion_NM",
        skip_serializing_if = "Option::is_none"
    )]
    pub root_motion_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_motion_changed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_motion_compared: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_changes: Option<CollisionChanges>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeometryGate {
    pub maps: i64,
    pub other_ground: Vec<String>,
    pub other_shared_meshes_missing: BTreeMap<String, i64>,
    pub other_shared_meshes_with_other_surfaces: BTreeMap<String, i64>,
    pub same_shapes: Vec<String>,
    pub same_shapes_other_routes: Vec<String>,
    pub side_meshes_missing: BTreeMap<String, i64>,
    pub side_meshes_with_other_surfaces: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComparisonSummary {
    pub content: CategoryStats,
    pub content_name_sets: NameSetStats,
    pub content_only_by_kind: ContentOnlyByKind,
    pub entities: CategoryStats,
    pub entity_kinds: BTreeMap<String, EntityKindCounts>,
    pub geometry: BTreeMap<String, GeomStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry_gate: Option<GeometryGate>,
    pub mission_static_values: ValueStats,
    pub mission_values: ValueStats,
    pub missions: CategoryStats,
    pub properties: ValueStats,
    pub property_order_changed: i64,
    pub schema: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skies: Option<CategoryStats>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompactShapes {
    pub different_surfaces: i64,
    pub largest: Vec<(String, String, f64)>,
    pub left_only: i64,
    pub matched_meshes: i64,
    pub moved_over_1cm_by_file: BTreeMap<String, i64>,
    pub nearest_vertex_gap_bands: CollisionGapBands,
    pub renamed_nodes_count: i64,
    pub right_only: i64,
    pub schema: i64,
    pub whole_mesh_translations: Vec<(String, String, [f64; 3])>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportHeightRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_10cm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_1cm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_1m: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above_1mm: Option<i64>,
    pub changed: CountOrNm,
    pub compared: CountOrNm,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_grid_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_only: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_abs_metres: Option<NumVal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_abs_metres: Option<NumVal>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_grid_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_only: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rms_metres: Option<NumVal>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightPairSummary {
    pub summary: HeightsSummary,
    pub terrains: Vec<ReportHeightRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NumericGroupRow {
    pub absolute_delta: NumVal,
    pub category: String,
    pub field: Vec<FieldAtom>,
    pub left: Value,
    pub name: String,
    pub occurrences: i64,
    pub pairs: Vec<String>,
    pub right: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyPoolEntry {
    pub low_res_terrain: BTreeMap<String, SkyVal>,
    pub sky_info: BTreeMap<String, SkyVal>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyMapEntry {
    pub file: String,
    pub sources: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyGameRanges {
    pub maps: Vec<SkyMapEntry>,
    pub pool: Vec<SkyPoolEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReportDoc {
    pub collision_shapes: BTreeMap<String, CompactShapes>,
    pub comparisons: BTreeMap<String, ComparisonSummary>,
    pub height_samples: BTreeMap<String, HeightPairSummary>,
    pub largest_numeric_differences: BTreeMap<String, Vec<NumericGroupRow>>,
    pub schema: i64,
    pub sky_ranges: BTreeMap<String, SkyGameRanges>,
    pub sources: BTreeMap<String, SourceReceipt>,
    pub terrain_play: BTreeMap<String, Vec<TerrainPlayReport>>,
    pub tool_sha256: BTreeMap<String, String>,
}

fn cat_stats<R, D>(c: &CategoryCompare<R, D>) -> CategoryStats {
    CategoryStats {
        changed: c.changed,
        compared: c.compared,
        left_only_count: c.left_only.len() as i64,
        right_only_count: c.right_only.len() as i64,
    }
}

fn val_stats(v: &ValueSummary) -> ValueStats {
    ValueStats {
        changed: v.changed,
        compared: v.compared,
        left_only: v.left_only,
        right_only: v.right_only,
        unmeasured: v.unmeasured,
    }
}

fn geom_stats(g: &GeomCategoryCompare) -> GeomStats {
    GeomStats {
        by_kind: g.by_kind.clone(),
        changed: g.changed,
        compared: g.compared,
        field_changes: g.field_changes.clone(),
        left_only_count: g.left_only.len() as i64,
        renamed_nodes_count: g.renamed_nodes.as_ref().map(|v| v.len() as i64),
        right_only_count: g.right_only.len() as i64,
        root_motion_nm: g.root_motion_nm,
        root_motion_changed: g.root_motion_changed,
        root_motion_compared: g.root_motion_compared,
        surface_changes: g.surface_changes.clone(),
    }
}

fn file_digest(files: &[FileEntry]) -> String {
    let mut rows: Vec<(&str, &str)> = files
        .iter()
        .map(|row| (row.name.as_str(), row.sha256.as_str()))
        .collect();
    rows.sort();
    let mut buf = String::new();
    for (name, sha) in rows {
        buf.push_str(sha);
        buf.push_str("  ");
        buf.push_str(name);
        buf.push('\n');
    }
    geometry::fingerprint(buf.as_bytes())
}

fn field_text(field: &[FieldAtom]) -> String {
    let inner: Vec<String> = field
        .iter()
        .map(|a| match a {
            FieldAtom::Int(n) => n.to_string(),
            FieldAtom::Str(s) => format!("'{s}'"),
        })
        .collect();
    format!("[{}]", inner.join(", "))
}

fn numeric_groups(
    comparisons: &BTreeMap<String, CensusCompareDoc>,
    game: &str,
) -> Result<Vec<NumericGroupRow>> {
    struct Group {
        category: String,
        name: String,
        field: Vec<FieldAtom>,
        left: Value,
        right: Value,
        absolute_delta: f64,
        pairs: BTreeSet<String>,
        occurrences: i64,
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for (pair, comparison) in comparisons {
        if comparison.left.game != game {
            continue;
        }
        for (category, diffs) in [
            ("properties", &comparison.properties.differences),
            ("mission_values", &comparison.mission_values.differences),
        ] {
            for row in diffs {
                let Some(abs_nv) = row.absolute_delta else {
                    continue;
                };
                let abs_delta = abs_nv.as_f64();
                let identity = row
                    .identity
                    .as_arr()
                    .ok_or_else(|| anyhow::anyhow!("missing identity"))?;
                let slice: Vec<&Value> = identity.iter().skip(2).take(2).collect();
                let key = json::to_string(
                    &(category, &slice, &row.field, &row.left, &row.right),
                    Style::line().sorted(),
                )?;
                let name = identity
                    .get(3)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let entry = groups.entry(key).or_insert_with(|| Group {
                    category: category.to_owned(),
                    name,
                    field: row.field.clone(),
                    left: row.left.clone(),
                    right: row.right.clone(),
                    absolute_delta: abs_delta,
                    pairs: BTreeSet::new(),
                    occurrences: 0,
                });
                entry.pairs.insert(pair.clone());
                entry.occurrences += 1;
            }
        }
    }
    let mut top: Vec<Group> = groups.into_values().collect();
    top.sort_by(|a, b| {
        OrdF64(-a.absolute_delta)
            .cmp(&OrdF64(-b.absolute_delta))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| field_text(&a.field).cmp(&field_text(&b.field)))
    });
    top.truncate(10);
    Ok(top
        .into_iter()
        .map(|g| {
            let absolute_delta = if g.absolute_delta.fract() == 0.0
                && matches!(g.left, Value::Int(_))
                && matches!(g.right, Value::Int(_))
            {
                NumVal::Int(g.absolute_delta as i64)
            } else {
                NumVal::Float(g.absolute_delta)
            };
            NumericGroupRow {
                absolute_delta,
                category: g.category,
                field: g.field,
                left: g.left,
                name: g.name,
                occurrences: g.occurrences,
                pairs: g.pairs.into_iter().collect(),
                right: g.right,
            }
        })
        .collect())
}

fn height_rows(heights: &[HeightsDoc]) -> BTreeMap<String, HeightPairSummary> {
    let mut out = BTreeMap::new();
    for doc in heights {
        let pair = format!(
            "{}_{}_vs_{}_{}",
            doc.left.game, doc.left.platform, doc.right.game, doc.right.platform
        );
        let mut rows: Vec<ReportHeightRow> = Vec::new();
        for row in &doc.terrains {
            let changed = matches!(row.changed, CountOrNm::Count(n) if n != 0);
            let lo = row.left_only.unwrap_or(0) != 0;
            let ro = row.right_only.unwrap_or(0) != 0;
            let nm = matches!(row.compared, CountOrNm::Nm(ref s) if s == "NM");
            if changed || lo || ro || nm {
                let id = row.identity.as_arr();
                let file = id
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let name = id
                    .and_then(|a| a.get(2))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                rows.push(ReportHeightRow {
                    above_10cm: row.above_10cm,
                    above_1cm: row.above_1cm,
                    above_1m: row.above_1m,
                    above_1mm: row.above_1mm,
                    changed: row.changed.clone(),
                    compared: row.compared.clone(),
                    file,
                    left_grid_size: row.left_grid_size,
                    left_only: row.left_only,
                    max_abs_metres: row.max_abs_metres,
                    mean_abs_metres: row.mean_abs_metres,
                    name,
                    reason: row.reason.clone(),
                    right_grid_size: row.right_grid_size,
                    right_only: row.right_only,
                    rms_metres: row.rms_metres,
                });
            }
        }
        rows.sort_by(|a, b| a.file.cmp(&b.file));
        out.insert(
            pair,
            HeightPairSummary {
                summary: doc.summary.clone(),
                terrains: rows,
            },
        );
    }
    out
}

fn geom_key_file(k: &GeomKey) -> String {
    match k.first() {
        Some(KeyAtom::Str(v)) => v.clone(),
        _ => String::new(),
    }
}

fn geometry_gate(a: &GeometrySection, b: &GeometrySection) -> GeometryGate {
    let a_coll_raw = index_collision(&a.collision);
    let b_coll_raw = index_collision(&b.collision);
    let (coll_a, coll_b, _) = pair_collision_indexes(&a_coll_raw, &b_coll_raw);
    let tern_a = index_terrain(&a.terrain);
    let tern_b = index_terrain(&b.terrain);
    let route_a = index_routes(&a.routes);
    let route_b = index_routes(&b.routes);

    let mut different: BTreeMap<String, i64> = BTreeMap::new();
    let mut missing: BTreeMap<String, i64> = BTreeMap::new();
    for (k, va) in &coll_a {
        if let Some(vb) = coll_b.get(k) {
            if va.surface_sha256 != vb.surface_sha256 {
                *different.entry(geom_key_file(k)).or_insert(0) += 1;
            }
        } else {
            *missing.entry(geom_key_file(k)).or_insert(0) += 1;
        }
    }

    let mut ground: BTreeSet<String> = BTreeSet::new();
    for (k, va) in &tern_a {
        if let Some(vb) = tern_b.get(k) {
            if va.heights_sha256 != vb.heights_sha256 || va.cutters_sha256 != vb.cutters_sha256 {
                ground.insert(geom_key_file(k));
            }
        } else {
            ground.insert(geom_key_file(k));
        }
    }

    let mut other_routes: BTreeSet<String> = BTreeSet::new();
    for (k, va) in &route_a {
        match route_b.get(k) {
            Some(vb) if va.sha256 != vb.sha256 => {
                other_routes.insert(geom_key_file(k));
            }
            None => {
                other_routes.insert(geom_key_file(k));
            }
            _ => {}
        }
    }
    for k in route_b.keys() {
        if !route_a.contains_key(k) {
            other_routes.insert(geom_key_file(k));
        }
    }

    let mut maps: Vec<String> = a
        .terrain
        .iter()
        .map(|row| row.file.clone().unwrap_or_default())
        .collect();
    maps.sort();
    let map_set: BTreeSet<&str> = maps.iter().map(String::as_str).collect();

    let same: Vec<String> = maps
        .iter()
        .filter(|m| {
            !ground.contains(m.as_str())
                && *different.get(m.as_str()).unwrap_or(&0) == 0
                && *missing.get(m.as_str()).unwrap_or(&0) == 0
        })
        .cloned()
        .collect();
    let same_other_routes: Vec<String> = same
        .iter()
        .filter(|m| other_routes.contains(m.as_str()))
        .cloned()
        .collect();

    let shared = |counts: &BTreeMap<String, i64>, sides: bool| -> BTreeMap<String, i64> {
        counts
            .iter()
            .filter(|(k, _)| !map_set.contains(k.as_str()) && k.starts_with("side/") == sides)
            .map(|(k, &v)| (k.clone(), v))
            .collect()
    };

    GeometryGate {
        maps: maps.len() as i64,
        other_ground: ground.into_iter().collect(),
        other_shared_meshes_missing: shared(&missing, false),
        other_shared_meshes_with_other_surfaces: shared(&different, false),
        same_shapes: same,
        same_shapes_other_routes: same_other_routes,
        side_meshes_missing: shared(&missing, true),
        side_meshes_with_other_surfaces: shared(&different, true),
    }
}

fn compact_shapes(doc: CollisionDoc) -> CompactShapes {
    CompactShapes {
        different_surfaces: doc.different_surfaces,
        largest: doc.largest,
        left_only: doc.left_only,
        matched_meshes: doc.matched_meshes,
        moved_over_1cm_by_file: doc.moved_over_1cm_by_file,
        nearest_vertex_gap_bands: doc.nearest_vertex_gap_bands,
        renamed_nodes_count: doc.renamed_nodes.len() as i64,
        right_only: doc.right_only,
        schema: doc.schema,
        whole_mesh_translations: doc.whole_mesh_translations,
    }
}

fn sky_ranges(sources: &BTreeMap<String, CensusDoc>) -> BTreeMap<String, SkyGameRanges> {
    let mut result = BTreeMap::new();
    for game in ["bf1", "bf2"] {
        let mut pool: Vec<SkyPoolEntry> = Vec::new();
        let mut maps: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
        for platform in ["ps2", "xbox", "pc"] {
            let key = format!("{game}_{platform}");
            let Some(skies) = sources.get(&key).and_then(|s| s.skies.as_ref()) else {
                continue;
            };
            for row in skies {
                if row.file == "spa/spa_sky.lvl" {
                    continue;
                }
                let mut info = BTreeMap::new();
                for k in [
                    "fog_color",
                    "fog_range",
                    "near_scene_range",
                    "far_scene_range",
                ] {
                    if let Some(v) = row.sky_info.get(k) {
                        info.insert(k.to_owned(), v.clone());
                    }
                }
                let entry = SkyPoolEntry {
                    low_res_terrain: row.low_res_terrain.clone(),
                    sky_info: info,
                };
                let idx = match pool.iter().position(|p| p == &entry) {
                    Some(i) => i,
                    None => {
                        pool.push(entry);
                        pool.len() - 1
                    }
                };
                maps.entry(row.file.clone())
                    .or_default()
                    .insert(platform.to_owned(), idx as i64);
            }
        }
        let map_rows = maps
            .into_iter()
            .map(|(file, sources)| SkyMapEntry { file, sources })
            .collect();
        result.insert(
            game.to_owned(),
            SkyGameRanges {
                maps: map_rows,
                pool,
            },
        );
    }
    result
}

fn tool_hashes() -> Result<BTreeMap<String, String>> {
    let root = repo_root();
    let scripts_dir = root.join("scripts");
    let mut map = BTreeMap::new();
    let all_legacy = LEGACY_SCRIPTS
        .iter()
        .all(|name| scripts_dir.join(name).is_file());
    if all_legacy {
        for name in LEGACY_SCRIPTS {
            let bytes = std::fs::read(scripts_dir.join(name))?;
            map.insert((*name).to_owned(), geometry::fingerprint(&bytes));
        }
    } else {
        let ver_dir = root.join("engine/xtask/src/version");
        if ver_dir.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&ver_dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rs"))
                .collect();
            files.sort();
            for p in files {
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let bytes = std::fs::read(&p)?;
                map.insert(name, geometry::fingerprint(&bytes));
            }
        }
    }
    Ok(map)
}

pub fn generate(
    paths: &[PathBuf],
    heights: &[PathBuf],
    shapes: &[PathBuf],
    terrain: &[PathBuf],
) -> Result<ReportDoc> {
    let mut sources: BTreeMap<String, CensusDoc> = BTreeMap::new();
    let mut receipts: BTreeMap<String, SourceReceipt> = BTreeMap::new();
    for path in paths {
        let raw = std::fs::read(path)?;
        let source: CensusDoc = json::from_str(std::str::from_utf8(&raw)?)?;
        let platform = source
            .source
            .platform
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing source.platform"))?;
        let key = format!("{}_{}", source.source.game, platform);
        if sources.contains_key(&key) {
            bail!("duplicate game/platform census");
        }
        let mut kind_counts: BTreeMap<String, i64> = BTreeMap::new();
        for row in &source.entities {
            *kind_counts.entry(row.kind.clone()).or_insert(0) += 1;
        }
        let mut geom_counts = BTreeMap::new();
        let mut anim_resolved = 0i64;
        if let Some(geom) = &source.geometry {
            geom_counts.insert("animations".into(), geom.animations.len() as i64);
            geom_counts.insert("collision".into(), geom.collision.len() as i64);
            geom_counts.insert("primitives".into(), geom.primitives.len() as i64);
            geom_counts.insert("routes".into(), geom.routes.len() as i64);
            geom_counts.insert("terrain".into(), geom.terrain.len() as i64);
            geom_counts.insert("world".into(), geom.world.len() as i64);
            anim_resolved = geom.animations.iter().filter(|r| r.name != "NM").count() as i64;
        }
        receipts.insert(
            key.clone(),
            SourceReceipt {
                animation_names_resolved: anim_resolved,
                animation_registry_sha256: source.animation_registry_sha256.clone(),
                census_sha256: geometry::fingerprint(&raw),
                content: source.content.len() as i64,
                entities: source.entities.len() as i64,
                entity_kinds: kind_counts,
                errors: source.errors.clone(),
                geometry: geom_counts,
                lvl_files: source.files.len() as i64,
                lvl_files_sha256: file_digest(&source.files),
                missions: source.missions.len() as i64,
                source: source.source.clone(),
                unmeasured: source.unmeasured.clone(),
            },
        );
        sources.insert(key, source);
    }

    let plat_order = |p: &str| match p {
        "ps2" => 0,
        "xbox" => 1,
        "pc" => 2,
        _ => 3,
    };
    let mut keys: Vec<String> = sources.keys().cloned().collect();
    keys.sort_by(|a, b| {
        let sa = &sources[a].source;
        let sb = &sources[b].source;
        sa.game.cmp(&sb.game).then_with(|| {
            plat_order(sa.platform.as_deref().unwrap_or(""))
                .cmp(&plat_order(sb.platform.as_deref().unwrap_or("")))
        })
    });

    let mut comparisons: BTreeMap<String, CensusCompareDoc> = BTreeMap::new();
    let mut summaries: BTreeMap<String, ComparisonSummary> = BTreeMap::new();
    for i in 0..keys.len() {
        for j in (i + 1)..keys.len() {
            let left_k = &keys[i];
            let right_k = &keys[j];
            if sources[left_k].source.game != sources[right_k].source.game {
                continue;
            }
            let pair = format!("{left_k}_vs_{right_k}");
            let comparison = census::compare_docs(&sources[left_k], &sources[right_k])?;
            let count_kinds = |rows: &[census::ContentRow]| -> BTreeMap<String, i64> {
                let mut counts = BTreeMap::new();
                for r in rows {
                    *counts.entry(r.kind.clone()).or_insert(0) += 1;
                }
                counts
            };
            let content_only_by_kind = ContentOnlyByKind {
                left_only: count_kinds(&comparison.content.left_only),
                right_only: count_kinds(&comparison.content.right_only),
            };
            let name_set = |k: &str| -> BTreeSet<(String, String)> {
                sources[k]
                    .content
                    .iter()
                    .filter(|r| r.name != "NM")
                    .map(|r| (r.kind.clone(), r.name.clone()))
                    .collect()
            };
            let a_names = name_set(left_k);
            let b_names = name_set(right_k);
            let content_name_sets = NameSetStats {
                compared: a_names.intersection(&b_names).count() as i64,
                left_only_count: a_names.difference(&b_names).count() as i64,
                right_only_count: b_names.difference(&a_names).count() as i64,
            };
            let mut geom_summary = BTreeMap::new();
            if let Some(g) = &comparison.geometry {
                geom_summary.insert("animations".into(), geom_stats(&g.animations));
                geom_summary.insert("collision".into(), geom_stats(&g.collision));
                geom_summary.insert("primitives".into(), geom_stats(&g.primitives));
                geom_summary.insert("routes".into(), geom_stats(&g.routes));
                geom_summary.insert("terrain".into(), geom_stats(&g.terrain));
                geom_summary.insert("world".into(), geom_stats(&g.world));
            }
            let geometry_gate = match (&sources[left_k].geometry, &sources[right_k].geometry) {
                (Some(ga), Some(gb)) => Some(geometry_gate(ga, gb)),
                _ => None,
            };
            let skies = comparison.skies.as_ref().map(|s| CategoryStats {
                changed: s.changed,
                compared: s.compared,
                left_only_count: s.left_only_count,
                right_only_count: s.right_only_count,
            });
            summaries.insert(
                pair.clone(),
                ComparisonSummary {
                    content: cat_stats(&comparison.content),
                    content_name_sets,
                    content_only_by_kind,
                    entities: cat_stats(&comparison.entities),
                    entity_kinds: comparison.entity_kinds.clone(),
                    geometry: geom_summary,
                    geometry_gate,
                    mission_static_values: val_stats(&comparison.mission_static_values),
                    mission_values: val_stats(&comparison.mission_values),
                    missions: cat_stats(&comparison.missions),
                    properties: val_stats(&comparison.properties),
                    property_order_changed: comparison.property_order_changed,
                    schema: comparison.schema,
                    skies,
                },
            );
            comparisons.insert(pair, comparison);
        }
    }

    let mut height_docs = Vec::new();
    for p in heights {
        height_docs.push(json::from_str::<HeightsDoc>(&std::fs::read_to_string(p)?)?);
    }
    let mut shape_map = BTreeMap::new();
    for p in shapes {
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        let doc: CollisionDoc = json::from_str(&std::fs::read_to_string(p)?)?;
        shape_map.insert(stem, compact_shapes(doc));
    }
    let mut terrain_map = BTreeMap::new();
    for p in terrain {
        let doc: TerrainPlayDoc = json::from_str(&std::fs::read_to_string(p)?)?;
        let key = doc
            .comparison
            .or(doc.game)
            .ok_or_else(|| anyhow::anyhow!("missing terrain game/comparison key"))?;
        terrain_map.insert(key, doc.terrains);
    }

    let mut largest = BTreeMap::new();
    for game in ["bf1", "bf2"] {
        largest.insert(game.to_owned(), numeric_groups(&comparisons, game)?);
    }

    Ok(ReportDoc {
        collision_shapes: shape_map,
        comparisons: summaries,
        height_samples: height_rows(&height_docs),
        largest_numeric_differences: largest,
        schema: 2,
        sky_ranges: sky_ranges(&sources),
        sources: receipts,
        terrain_play: terrain_map,
        tool_sha256: tool_hashes()?,
    })
}

#[path = "report_doc.rs"]
mod doc;
pub use doc::render_doc;

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut censuses: Vec<PathBuf> = Vec::new();
    let mut heights: Vec<PathBuf> = Vec::new();
    let mut shapes: Vec<PathBuf> = Vec::new();
    let mut terrain: Vec<PathBuf> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut update_doc: Option<PathBuf> = None;
    let mut receipt: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--heights" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    heights.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--shapes" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    shapes.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--terrain" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    terrain.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--out" => {
                i += 1;
                if i >= args.len() {
                    return usage("--out needs a value");
                }
                out = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "--update-doc" => {
                i += 1;
                if i >= args.len() {
                    return usage("--update-doc needs a value");
                }
                update_doc = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "--receipt" => {
                i += 1;
                if i >= args.len() {
                    return usage("--receipt needs a value");
                }
                receipt = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask version report CENSUS.json ... [--heights ...] [--shapes ...] [--terrain ...] --out OUT\n\
                     or:    cargo xtask version report --update-doc DOC --receipt RECEIPT"
                );
                return Ok(0);
            }
            s if s.starts_with('-') => return usage(format!("unknown flag {s}")),
            other => {
                censuses.push(PathBuf::from(other));
                i += 1;
            }
        }
    }

    if let Some(doc_path) = update_doc {
        let Some(receipt_path) = receipt else {
            return usage("--update-doc requires --receipt");
        };
        let m: ReportDoc = json::from_str(&std::fs::read_to_string(&receipt_path)?)?;
        let text = std::fs::read_to_string(&doc_path)?;
        let updated = render_doc(&text, &m)?;
        std::fs::write(&doc_path, updated)?;
        return Ok(0);
    }

    let (false, Some(out)) = (censuses.is_empty(), out) else {
        return usage("give censuses and --out, or --update-doc and --receipt");
    };
    let result = generate(&censuses, &heights, &shapes, &terrain)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut text = json::to_string(&result, Style::indent(1).sorted())?;
    text.push('\n');
    std::fs::write(&out, text)?;
    Ok(0)
}
