//! World model surfaces actually submitted by viewer::scene
//! (port of scripts/render_model_dependencies.py).

use crate::alignment::fingerprint::{
    digest_sorted, digest_val, glb_geometry, read_ron_value, safe_child, GlbFile,
};
use crate::alignment::terrain_deps::{
    alpha_info, inventory_val, lookup, mesh_parts, to_value, val_is_finite_num, AlphaInfo,
    LoadedTextures,
};
use crate::json::Value;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const DANGLING: &[&str] = &[
    "yav_prop_ivy",
    "cor1_bldg_flowers",
    "noicon",
    "tat_propcz1_parts_head",
];
pub const TIERS: &[&str] = &["ps2", "pc"];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelLoadNote {
    pub owner: String,
    pub model: String,
    pub primitive: usize,
    pub nonfinite_uv_rows: usize,
    pub file: String,
    pub world_instance_ids: Vec<Value>,
    pub draw_validity: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelTextureAlpha {
    pub owner: String,
    pub name: String,
    #[serde(flatten)]
    pub alpha: AlphaInfo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelPrimRecord {
    pub tier: String,
    pub primitive: usize,
    pub material: String,
    pub route: String,
    pub coverage: String,
    pub mode: String,
    pub light: String,
    pub min_vertex_alpha: u8,
    pub max_vertex_alpha: u8,
    pub shape_sha256: String,
    pub scroll: [f64; 2],
    pub texture: Option<ModelTextureAlpha>,
}

#[derive(Clone, Debug, Serialize)]
struct PartialSigItem {
    // Fields in sorted key order for Style::compact().sorted() digest.
    alpha: Option<String>,
    coverage: String,
    light: String,
    mode: String,
    primitive: usize,
    scroll: [f64; 2],
    shape: String,
}

#[derive(Serialize)]
struct PartialDigestInput<'a> {
    // Fields in sorted key order for Style::compact().sorted() digest.
    geometry_sha256: &'a str,
    partial: &'a [PartialSigItem],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelDescriptor {
    pub schema: i64,
    pub complete: bool,
    pub status: String,
    pub tiers: Vec<String>,
    pub records: Vec<ModelPrimRecord>,
    pub model_registered: bool,
    pub all_surfaces_covered: bool,
    pub borrow_opaque: bool,
    pub indexed_geometry_sha256: String,
    pub visibility_signatures: Vec<Option<String>>,
    pub opacity_signature: Option<String>,
    pub model_load_notes: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelDepReceipt {
    pub schema: i64,
    pub complete: bool,
    pub status: String,
    pub reference: Vec<ModelDescriptor>,
    pub source: Vec<ModelDescriptor>,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct DrawSceneCache {
    pub draw_inventory: HashMap<String, (LoadedTextures, HashMap<String, PathBuf>)>,
    pub model_load_notes: HashMap<String, Vec<ModelLoadNote>>,
    pub model_dependency: HashMap<(String, i64, u64), ModelDescriptor>,
    pub alpha_cache: HashMap<(String, i64, u64), AlphaInfo>,
}

pub trait DrawSceneContext {
    fn assets(&self) -> &Path;
    fn folder(&self) -> &Path;
    fn reference_art(&self) -> bool;
    fn draw_cache_mut(&mut self) -> &mut DrawSceneCache;

    fn doc_value(&self) -> Value;
    fn world_instance_consumers_val(&self, _expected: &Path) -> Vec<Value> {
        Vec::new()
    }
}

pub fn draw_inventory<S: DrawSceneContext>(
    scene: &mut S,
    tier: &str,
) -> Result<(LoadedTextures, HashMap<String, PathBuf>)> {
    if let Some(hit) = scene.draw_cache_mut().draw_inventory.get(tier) {
        return Ok(hit.clone());
    }
    let assets = scene.assets().to_path_buf();
    let folder = scene.folder().to_path_buf();
    let folder_name = folder
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let doc = scene.doc_value();
    let (mut loaded, common_error) = inventory_val(&assets, &folder_name, &doc, tier)?;
    if let Some(err) = common_error {
        bail!("complete common load/draw validity is uncertified: {err}");
    }
    let game = doc
        .get("source_game")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing source_game"))?;
    let common = assets.join(format!("common_{game}"));
    let mut models: BTreeMap<String, PathBuf> = BTreeMap::new();
    if common.join("common.ron").is_file() {
        let cdoc = read_ron_value(&common.join("common.ron"))?;
        if let Some(arr) = cdoc.get("models").and_then(Value::as_arr) {
            for nv in arr {
                if let Some(name) = nv.as_str() {
                    let p = safe_child(&common, &format!("models/{name}.glb"))?;
                    models.entry(name.to_string()).or_insert(p);
                }
            }
        }
    }
    if let Some(mval) = doc.get("models") {
        let Some(names) = mval.as_arr() else {
            bail!("invalid loaded model registry");
        };
        for nv in names {
            let Some(name) = nv.as_str() else {
                bail!("invalid loaded model registry");
            };
            let path = safe_child(&folder, &format!("models/{name}.glb"))?;
            let parts = mesh_parts(&path, true, true)?;
            for (ordinal, part) in parts.iter().enumerate() {
                if part.nonfinite_uv_rows > 0 {
                    loaded
                        .load_notes
                        .push(crate::alignment::terrain_deps::LoadNote {
                            owner: "map".to_string(),
                            model: name.to_string(),
                            primitive: ordinal,
                            nonfinite_uv_rows: part.nonfinite_uv_rows,
                            file: format!("models/{name}.glb"),
                        });
                }
            }
            models.insert(name.to_string(), path);
        }
    }
    let mut folded: HashMap<String, PathBuf> = HashMap::new();
    for (name, path) in models {
        let low = name.to_ascii_lowercase();
        if let Some(prev) = folded.get(&low) {
            if prev != &path {
                bail!("ambiguous case-insensitive loaded model registry: {name}");
            }
        }
        folded.insert(low, path);
    }
    let mut notes = Vec::new();
    for note in &loaded.load_notes {
        let owner_dir = if note.owner == "map" {
            &folder
        } else {
            &common
        };
        let expected = fs::canonicalize(owner_dir.join(&note.file))
            .unwrap_or_else(|_| owner_dir.join(&note.file));
        let consumers = scene.world_instance_consumers_val(&expected);
        notes.push(ModelLoadNote {
            owner: note.owner.clone(),
            model: note.model.clone(),
            primitive: note.primitive,
            nonfinite_uv_rows: note.nonfinite_uv_rows,
            file: note.file.clone(),
            world_instance_ids: consumers,
            draw_validity:
                "strict selected-model checks and the required attachment receipt remain mandatory"
                    .to_string(),
        });
    }
    let cache = scene.draw_cache_mut();
    cache.model_load_notes.insert(tier.to_string(), notes);
    cache
        .draw_inventory
        .insert(tier.to_string(), (loaded.clone(), folded.clone()));
    Ok((loaded, folded))
}

pub fn route(name: &str, has_binding: bool) -> &'static str {
    if has_binding {
        return "textured";
    }
    if name.is_empty() {
        return "disc_untextured_skip";
    }
    let lower = name.to_ascii_lowercase();
    if DANGLING.contains(&lower.as_str()) {
        "dangling_skip"
    } else {
        "lookup_failed_gray"
    }
}

#[derive(Clone, Debug)]
pub struct ModelPart {
    pub name: String,
    pub mode: String,
    pub light: String,
    pub scroll: [f64; 2],
    pub min_vertex_alpha: u8,
    pub max_vertex_alpha: u8,
    pub shape_sha256: String,
}

pub fn model_parts(path: &Path) -> Result<Vec<ModelPart>> {
    let base_parts = mesh_parts(path, true, false)?;
    let glb = GlbFile::read(path)?;
    let materials = glb
        .doc
        .get("materials")
        .and_then(Value::as_arr)
        .unwrap_or(&[]);
    let mut originals = Vec::new();
    for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
        for prim in mesh
            .get("primitives")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
        {
            originals.push(prim);
        }
    }
    let mut out = Vec::with_capacity(base_parts.len());
    for (part, original) in base_parts.into_iter().zip(originals) {
        let mat = original
            .get("material")
            .and_then(Value::as_i64)
            .and_then(|i| materials.get(i as usize))
            .unwrap_or(&Value::Null);
        let extras = mat.get("extras").filter(|v| !matches!(v, Value::Null));
        let light_raw = extras.and_then(|e| e.get("light")).and_then(Value::as_str);
        let light = match light_raw {
            Some(
                s @ ("prelit" | "prelit_add" | "unlit" | "unlit_add" | "lit" | "glow" | "unscaled"
                | "vertex_lit"),
            ) => s.to_string(),
            _ => "lit".to_string(),
        };
        let scroll = match extras.and_then(|e| e.get("uv_scroll")) {
            None | Some(Value::Null) => [0.0, 0.0],
            Some(v) => {
                let Some(arr) = v.as_arr() else {
                    bail!("invalid material UV scroll");
                };
                if arr.len() != 2 || !arr.iter().all(val_is_finite_num) {
                    bail!("invalid material UV scroll");
                }
                [arr[0].as_f64().unwrap(), arr[1].as_f64().unwrap()]
            }
        };
        if !matches!(part.mode.as_str(), "OPAQUE" | "MASK" | "BLEND") {
            bail!("invalid model alpha mode");
        }
        out.push(ModelPart {
            name: part.name,
            mode: part.mode,
            light,
            scroll,
            min_vertex_alpha: part.min_vertex_alpha,
            max_vertex_alpha: part.max_vertex_alpha,
            shape_sha256: part.shape_sha256,
        });
    }
    Ok(out)
}

pub fn coverage(
    mode: &str,
    light: &str,
    min_vertex_alpha: i64,
    max_vertex_alpha: i64,
    alpha_min_max: Option<(i64, i64)>,
    route_name: &str,
) -> &'static str {
    if route_name.ends_with("_skip") {
        return "absent";
    }
    if route_name == "lookup_failed_gray" || mode == "OPAQUE" {
        return "full";
    }
    let (lo, hi) = alpha_min_max.unwrap_or((0, 0));
    let va = min_vertex_alpha;
    let vb = max_vertex_alpha;
    if light == "glow" {
        if mode == "BLEND" {
            return "full";
        }
        let minimum = ((((lo * 129) / 256) * va) / 128).min(255);
        let maximum = ((((hi * 129) / 256) * vb) / 128).min(255);
        return if minimum >= 96 {
            "full"
        } else if maximum < 96 {
            "absent"
        } else {
            "partial"
        };
    }
    if mode == "MASK" {
        let low_prod = (lo * va) as f64;
        let high_prod = (hi * vb) as f64;
        return if low_prod > 0.75301 * 255.0 * 255.0 {
            "full"
        } else if high_prod < 0.75299 * 255.0 * 255.0 {
            "absent"
        } else {
            "partial"
        };
    }
    if lo == 255 && va == 255 {
        "full"
    } else if hi == 0 || vb == 0 {
        "absent"
    } else {
        "partial"
    }
}

fn file_mtime_ns(meta: &fs::Metadata) -> i64 {
    crate::alignment::fmath_exact::mtime_ns(meta)
}

fn glb_geometry_digest(path: &Path) -> Result<String> {
    let (positions, indices) = glb_geometry(path)?;
    digest_sorted(&(positions, indices))
}

fn unique_sorted_sigs(signatures: Vec<Option<String>>) -> Vec<Option<String>> {
    let mut unique: Vec<Option<String>> = Vec::new();
    for s in signatures {
        if !unique.contains(&s) {
            unique.push(s);
        }
    }
    unique.sort_by(|a, b| a.as_deref().unwrap_or("").cmp(b.as_deref().unwrap_or("")));
    unique
}

pub fn model_descriptor_typed<S: DrawSceneContext>(
    path: &Path,
    scene: &mut S,
) -> Result<ModelDescriptor> {
    let meta = fs::metadata(path)?;
    let key = (
        path.to_string_lossy().into_owned(),
        file_mtime_ns(&meta),
        meta.len(),
    );
    if let Some(hit) = scene.draw_cache_mut().model_dependency.get(&key) {
        return Ok(hit.clone());
    }
    let parts = model_parts(path)?;
    if parts.is_empty() {
        bail!("model has no draw primitives");
    }
    let tiers: &[&str] = if scene.reference_art() {
        &["ps2"]
    } else {
        TIERS
    };
    let mut records = Vec::new();
    let mut signatures: Vec<Option<String>> = Vec::new();
    let mut covered = true;
    let mut opaque = true;
    let geom_sha = glb_geometry_digest(path)?;
    let stem_lower = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let resolved_path = fs::canonicalize(path)?;

    for &tier in tiers {
        let (textures, models) = draw_inventory(scene, tier)?;
        let registered = models.get(&stem_lower);
        let matches_reg = registered
            .and_then(|p| fs::canonicalize(p).ok())
            .is_some_and(|p| p == resolved_path);
        if !matches_reg {
            let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            bail!("model file is not the model loaded by its manifest registry: {fname}");
        }
        let mut partial: Vec<PartialSigItem> = Vec::new();
        for (ordinal, part) in parts.iter().enumerate() {
            let binding = lookup(&textures, &part.name);
            let selected = route(&part.name, binding.is_some());
            let alpha = if let Some(b) = binding {
                let info = fs::metadata(&b.path)?;
                let akey = (
                    b.path.to_string_lossy().into_owned(),
                    file_mtime_ns(&info),
                    info.len(),
                );
                if let Some(hit) = scene.draw_cache_mut().alpha_cache.get(&akey).cloned() {
                    Some(hit)
                } else {
                    let computed = alpha_info(&b.path)?;
                    scene
                        .draw_cache_mut()
                        .alpha_cache
                        .insert(akey, computed.clone());
                    Some(computed)
                }
            } else {
                None
            };
            let cov = coverage(
                &part.mode,
                &part.light,
                i64::from(part.min_vertex_alpha),
                i64::from(part.max_vertex_alpha),
                alpha
                    .as_ref()
                    .map(|a| (i64::from(a.min_alpha), i64::from(a.max_alpha))),
                selected,
            );
            covered &= cov == "full";
            let effective_opaque =
                cov == "full" && (selected == "lookup_failed_gray" || part.mode == "OPAQUE");
            opaque &= effective_opaque && !part.light.ends_with("_add");

            let texture = match (binding, &alpha) {
                (Some(b), Some(a)) => Some(ModelTextureAlpha {
                    owner: b.owner.clone(),
                    name: b.name.clone(),
                    alpha: a.clone(),
                }),
                _ => None,
            };
            records.push(ModelPrimRecord {
                tier: tier.to_string(),
                primitive: ordinal,
                material: part.name.clone(),
                route: selected.to_string(),
                coverage: cov.to_string(),
                mode: part.mode.clone(),
                light: part.light.clone(),
                min_vertex_alpha: part.min_vertex_alpha,
                max_vertex_alpha: part.max_vertex_alpha,
                shape_sha256: part.shape_sha256.clone(),
                scroll: part.scroll,
                texture,
            });
            if cov != "full" {
                partial.push(PartialSigItem {
                    alpha: alpha.as_ref().map(|a| a.alpha_sha256.clone()),
                    coverage: cov.to_string(),
                    light: part.light.clone(),
                    mode: part.mode.clone(),
                    primitive: ordinal,
                    scroll: part.scroll,
                    shape: part.shape_sha256.clone(),
                });
            }
        }
        let sig = if partial.is_empty() {
            None
        } else {
            Some(digest_sorted(&PartialDigestInput {
                geometry_sha256: &geom_sha,
                partial: &partial,
            })?)
        };
        signatures.push(sig);
    }

    let unique = unique_sorted_sigs(signatures);
    let opacity_signature = if unique == vec![None] {
        None
    } else {
        Some(digest_sorted(&unique)?)
    };
    let mut notes_entries = Vec::new();
    for &tier in tiers {
        let arr = scene
            .draw_cache_mut()
            .model_load_notes
            .get(tier)
            .cloned()
            .unwrap_or_default();
        notes_entries.push((tier.to_string(), to_value(&arr)));
    }
    let result = ModelDescriptor {
        schema: 1,
        complete: true,
        status: "pass".to_string(),
        tiers: tiers.iter().map(|t| (*t).to_string()).collect(),
        records,
        model_registered: true,
        all_surfaces_covered: covered,
        borrow_opaque: opaque,
        indexed_geometry_sha256: geom_sha,
        visibility_signatures: unique,
        opacity_signature,
        model_load_notes: Value::Obj(notes_entries),
    };
    scene
        .draw_cache_mut()
        .model_dependency
        .insert(key, result.clone());
    Ok(result)
}

pub fn model_dependencies_typed<S: DrawSceneContext>(
    reference: &mut S,
    source: &mut S,
    paths_a: &[PathBuf],
    paths_b: &[PathBuf],
) -> Result<ModelDepReceipt> {
    let mut a = Vec::with_capacity(paths_a.len());
    for p in paths_a {
        a.push(model_descriptor_typed(p, reference)?);
    }
    let mut b = Vec::with_capacity(paths_b.len());
    for p in paths_b {
        b.push(model_descriptor_typed(p, source)?);
    }
    let sig_a: Vec<&str> = a
        .iter()
        .filter_map(|r| r.opacity_signature.as_deref())
        .collect();
    let sig_b: Vec<&str> = b
        .iter()
        .filter_map(|r| r.opacity_signature.as_deref())
        .collect();
    let equal = sig_a == sig_b;
    Ok(ModelDepReceipt {
        schema: 1,
        complete: equal,
        status: if equal { "pass" } else { "unmeasured" }.to_string(),
        reference: a,
        source: b,
        reason: if equal {
            "same effective drawn coverage"
        } else {
            "different effective alpha/skip coverage needs visible-surface measurement"
        }
        .to_string(),
    })
}

pub fn dependency_problems_val(receipt: &Value) -> Vec<String> {
    let status = receipt.get("status").and_then(Value::as_str);
    if receipt.as_obj().is_none()
        || receipt.get("schema").and_then(Value::as_i64) != Some(1)
        || !matches!(status, Some("pass" | "unmeasured"))
    {
        return vec!["missing/invalid world draw dependency receipt".to_string()];
    }
    let mut problems = Vec::new();
    match receipt.get("complete").and_then(Value::as_bool) {
        Some(c) if (status == Some("pass")) == c => {}
        _ => problems.push("inconsistent world draw dependency completion".to_string()),
    }
    let mut sides: Vec<Vec<String>> = Vec::new();
    for (name, tiers) in [("reference", &["ps2"][..]), ("source", TIERS)] {
        let Some(rows) = receipt.get(name).and_then(Value::as_arr) else {
            problems.push("missing world draw dependency model side".to_string());
            continue;
        };
        if rows.is_empty() {
            problems.push("missing world draw dependency model side".to_string());
            continue;
        }
        let mut signatures = Vec::new();
        for row in rows {
            let row_tiers_ok = row.get("tiers").and_then(Value::as_arr).is_some_and(|arr| {
                arr.len() == tiers.len()
                    && arr
                        .iter()
                        .zip(tiers.iter())
                        .all(|(v, &t)| v.as_str() == Some(t))
            });
            if row.as_obj().is_none()
                || row.get("schema").and_then(Value::as_i64) != Some(1)
                || row.get("model_registered").and_then(Value::as_bool) != Some(true)
                || row.get("status").and_then(Value::as_str) != Some("pass")
                || row.get("complete").and_then(Value::as_bool) != Some(true)
                || !row_tiers_ok
                || !matches!(row.get("all_surfaces_covered"), Some(Value::Bool(_)))
                || !matches!(row.get("borrow_opaque"), Some(Value::Bool(_)))
            {
                problems.push("invalid world draw model receipt".to_string());
                continue;
            }
            let Some(records) = row.get("records").and_then(Value::as_arr) else {
                problems.push("missing world draw primitives".to_string());
                continue;
            };
            if records.is_empty() {
                problems.push("missing world draw primitives".to_string());
                continue;
            }
            let mut by_tier: HashMap<&str, Vec<i64>> =
                tiers.iter().map(|&t| (t, Vec::new())).collect();
            for rec in records {
                let tier_s = rec.get("tier").and_then(Value::as_str);
                let prim_i = rec.get("primitive").and_then(Value::as_i64);
                if rec.as_obj().is_none()
                    || tier_s.is_none_or(|t| !by_tier.contains_key(t))
                    || prim_i.is_none()
                {
                    problems.push("invalid world draw primitive".to_string());
                    continue;
                }
                by_tier
                    .get_mut(tier_s.unwrap())
                    .unwrap()
                    .push(prim_i.unwrap());
                let r_name = rec.get("route").and_then(Value::as_str);
                let c_name = rec.get("coverage").and_then(Value::as_str);
                if !matches!(
                    r_name,
                    Some(
                        "textured"
                            | "disc_untextured_skip"
                            | "dangling_skip"
                            | "lookup_failed_gray"
                    )
                ) || !matches!(c_name, Some("full" | "partial" | "absent"))
                {
                    problems.push("invalid world draw route/coverage".to_string());
                }
                if r_name == Some("textured")
                    && !rec.get("texture").is_some_and(|v| v.as_obj().is_some())
                {
                    problems.push("missing bound texture alpha evidence".to_string());
                }
            }
            let first_len = by_tier[tiers[0]].len();
            let expected_seq: Vec<i64> = (0..first_len as i64).collect();
            if first_len == 0 || by_tier.values().any(|vals| vals != &expected_seq) {
                problems.push("incomplete world draw primitive/tier coverage".to_string());
            }
            let all_full = records
                .iter()
                .all(|r| r.get("coverage").and_then(Value::as_str) == Some("full"));
            if row.get("all_surfaces_covered").unwrap().as_bool().unwrap() != all_full {
                problems.push("forged full world draw coverage".to_string());
            }
            let mut per_tier: Vec<Option<String>> = Vec::new();
            for &tier in tiers {
                let mut partial = Vec::new();
                for r in records
                    .iter()
                    .filter(|r| r.get("tier").and_then(Value::as_str) == Some(tier))
                {
                    let alpha = r.get("texture").filter(|v| v.as_obj().is_some());
                    let valid_alpha = alpha.is_some_and(|a| {
                        let w = a.get("width").and_then(Value::as_i64);
                        let h = a.get("height").and_then(Value::as_i64);
                        let m = a.get("mips").and_then(Value::as_i64);
                        let mn = a.get("min_alpha").and_then(Value::as_i64);
                        let mx = a.get("max_alpha").and_then(Value::as_i64);
                        let sha = a.get("alpha_sha256").and_then(Value::as_str);
                        matches!((w, h, m, mn, mx, sha), (Some(w), Some(h), Some(m), Some(mn), Some(mx), Some(sha))
                            if w > 0 && h > 0 && m > 0 && 0 <= mn && mn <= mx && mx <= 255 && sha.len() == 64)
                    });
                    let route_s = r.get("route").and_then(Value::as_str).unwrap_or("");
                    if route_s == "textured" && !valid_alpha {
                        problems.push("invalid all-mip world texture alpha proof".to_string());
                        continue;
                    }
                    let mode_s = r.get("mode").and_then(Value::as_str);
                    let light_s = r.get("light").and_then(Value::as_str);
                    let min_va = r.get("min_vertex_alpha").and_then(Value::as_i64);
                    let max_va = r.get("max_vertex_alpha").and_then(Value::as_i64);
                    let valid_shader = matches!(mode_s, Some("OPAQUE" | "MASK" | "BLEND"))
                        && light_s.is_some()
                        && matches!((min_va, max_va), (Some(a), Some(b)) if 0 <= a && a <= b && b <= 255);
                    if !valid_shader {
                        problems.push("invalid effective world shader inputs".to_string());
                        continue;
                    }
                    let alpha_mm = alpha.and_then(|a| {
                        Some((a.get("min_alpha")?.as_i64()?, a.get("max_alpha")?.as_i64()?))
                    });
                    let expected_cov = coverage(
                        mode_s.unwrap(),
                        light_s.unwrap(),
                        min_va.unwrap(),
                        max_va.unwrap(),
                        alpha_mm,
                        route_s,
                    );
                    if r.get("coverage").and_then(Value::as_str) != Some(expected_cov) {
                        problems.push("forged world shader coverage".to_string());
                    }
                    if r.get("coverage").and_then(Value::as_str) != Some("full") {
                        partial.push(Value::obj([
                            (
                                "primitive",
                                r.get("primitive").cloned().unwrap_or(Value::Null),
                            ),
                            (
                                "coverage",
                                r.get("coverage").cloned().unwrap_or(Value::Null),
                            ),
                            (
                                "shape",
                                r.get("shape_sha256").cloned().unwrap_or(Value::Null),
                            ),
                            ("mode", r.get("mode").cloned().unwrap_or(Value::Null)),
                            ("light", r.get("light").cloned().unwrap_or(Value::Null)),
                            ("scroll", r.get("scroll").cloned().unwrap_or(Value::Null)),
                            (
                                "alpha",
                                alpha
                                    .and_then(|a| a.get("alpha_sha256"))
                                    .cloned()
                                    .unwrap_or(Value::Null),
                            ),
                        ]));
                    }
                }
                let sig = if partial.is_empty() {
                    None
                } else {
                    let obj = Value::obj([
                        ("partial", Value::Arr(partial)),
                        (
                            "geometry_sha256",
                            row.get("indexed_geometry_sha256")
                                .cloned()
                                .unwrap_or(Value::Null),
                        ),
                    ]);
                    digest_val(&obj).ok()
                };
                per_tier.push(sig);
            }
            let unique = unique_sorted_sigs(per_tier);
            let unique_val = Value::Arr(
                unique
                    .iter()
                    .map(|s| s.as_ref().map_or(Value::Null, |v| Value::Str(v.clone())))
                    .collect(),
            );
            let expected = if unique == vec![None] {
                Value::Null
            } else {
                digest_val(&unique_val).map_or(Value::Null, Value::Str)
            };
            if row.get("visibility_signatures") != Some(&unique_val)
                || row.get("opacity_signature") != Some(&expected)
            {
                problems.push("world draw signature does not match its evidence".to_string());
            }
            if let Value::Str(s) = expected {
                signatures.push(s);
            }
        }
        sides.push(signatures);
    }
    if sides.len() == 2 && (sides[0] == sides[1]) != (status == Some("pass")) {
        problems.push("world draw dependency status disagrees with signatures".to_string());
    }
    problems
}
