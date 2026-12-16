//! Inventory world attachments and prove unchanged shape/motion where possible
//! (port of scripts/render_attachment_check.py).

use crate::alignment::attachment_validate::{glob_files, make_row_typed, scalar_str_val};
use crate::alignment::fingerprint::{
    digest_val, glb_geometry, read_ron_value, safe_child, GlbFile,
};
use crate::alignment::terrain_deps::{sha256_bytes, to_value, val_is_truthy};
use crate::json::Value;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const REQUIRED_CATEGORIES: &[&str] = &[
    "doors_turrets",
    "vehicles_hulls",
    "soldier_feet",
    "foliage",
    "command_posts_pads",
    "water",
    "shadows",
    "art_collision_presence",
];

pub const HOLOGRAM_ICONS: &[&str] = &["alliance", "imperial", "republic", "cis", "turret"];
pub const METHOD: &str = "exhaustive_attachment_dependency_identity_v2";

pub const LOAD_CONSUMERS: &[(&str, &str)] = &[
    ("doors_turrets", "world: texture lookup may skip a draw"),
    (
        "vehicles_hulls",
        "vehicle/droideka: named miss uses grey; empty/dangling miss skips",
    ),
    (
        "soldier_feet",
        "soldier: opaque texture miss uses white; nonopaque coverage still depends on pixels",
    ),
    ("foliage", "world foliage: texture lookup may skip a draw"),
    (
        "command_posts_pads",
        "world/direct hologram: texture lookup and pixel coverage affect draws",
    ),
    (
        "water",
        "water: texture/config lookup affects draw eligibility",
    ),
    (
        "shadows",
        "world/vehicle shadow consumers retain all texture load candidates",
    ),
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttachRow {
    pub category: String,
    pub name: String,
    pub status: String,
    pub evidence: String,
    pub reference_sha256: Option<String>,
    pub source_sha256: Option<String>,
    pub residual_excess_bound_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_missing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_missing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_lookup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_lookup: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_plane_residual_m: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_plane_residual_m: Option<Option<f64>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresenceRow {
    pub category: String,
    pub name: String,
    pub status: String,
    pub evidence: String,
    pub placements: i64,
    pub counts: Value,
    pub inventory_sha256: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttachEntry {
    Standard(AttachRow),
    Presence(PresenceRow),
}

impl AttachEntry {
    pub fn category(&self) -> &str {
        match self {
            AttachEntry::Standard(r) => &r.category,
            AttachEntry::Presence(r) => &r.category,
        }
    }

    pub fn status(&self) -> &str {
        match self {
            AttachEntry::Standard(r) => &r.status,
            AttachEntry::Presence(r) => &r.status,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CategorySummary {
    pub items: i64,
    pub counts: Value,
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AttachmentReceipt {
    pub method: String,
    pub complete: bool,
    pub status: String,
    pub categories: Value,
    pub objects: Vec<AttachEntry>,
    pub errors: Vec<String>,
    pub baseline: String,
}

#[derive(Default)]
pub(crate) struct AttachCache {
    file_hashes: HashMap<(String, i64, u64), String>,
    rons: HashMap<(String, i64, u64), Value>,
    shapes: HashMap<(String, i64, u64), (String, Vec<String>)>,
}

fn stat_key(path: &Path) -> Result<(String, i64, u64)> {
    let meta = fs::metadata(path)?;
    let resolved = fs::canonicalize(path)?;
    let mtime_ns = crate::alignment::fmath_exact::mtime_ns(&meta);
    Ok((
        resolved.to_string_lossy().into_owned(),
        mtime_ns,
        meta.len(),
    ))
}

impl AttachCache {
    fn file_hash(&mut self, path: &Path) -> Result<String> {
        let key = stat_key(path)?;
        if let Some(hit) = self.file_hashes.get(&key) {
            return Ok(hit.clone());
        }
        let hex = sha256_bytes(&fs::read(path)?);
        self.file_hashes.insert(key, hex.clone());
        Ok(hex)
    }

    fn ron(&mut self, path: &Path) -> Result<Value> {
        let key = stat_key(path)?;
        if let Some(hit) = self.rons.get(&key) {
            return Ok(hit.clone());
        }
        let doc = read_ron_value(path)?;
        self.rons.insert(key, doc.clone());
        Ok(doc)
    }

    fn shape_core(&mut self, path: &Path) -> Result<(String, Vec<String>)> {
        let key = stat_key(path)?;
        if let Some(hit) = self.shapes.get(&key) {
            return Ok(hit.clone());
        }
        let load_sha256 = self.file_hash(path)?;
        let glb = GlbFile::read(path)?;
        let materials = glb
            .doc
            .get("materials")
            .and_then(Value::as_arr)
            .unwrap_or(&[]);
        let mut meshes = Vec::new();
        let mut alpha_materials: BTreeSet<String> = BTreeSet::new();
        for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
            let mut parts = Vec::new();
            for part in mesh
                .get("primitives")
                .and_then(Value::as_arr)
                .unwrap_or(&[])
            {
                let attrs = part.get("attributes").unwrap_or(&Value::Null);
                let mat = part
                    .get("material")
                    .and_then(Value::as_i64)
                    .and_then(|i| materials.get(i as usize))
                    .unwrap_or(&Value::Null);
                let nonopaque = mat
                    .get("alphaMode")
                    .and_then(Value::as_str)
                    .unwrap_or("OPAQUE")
                    != "OPAQUE";
                if nonopaque {
                    if let Some(mn) = mat
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        alpha_materials.insert(mn.to_string());
                    }
                }
                if attrs.get("POSITION").is_none() {
                    bail!("{}: missing attachment positions", path.display());
                }
                let mut values_entries: Vec<(String, Value)> = Vec::new();
                if let Some(entries) = attrs.as_obj() {
                    for (k, v) in entries {
                        let keep = k == "POSITION"
                            || k.starts_with("JOINTS_")
                            || k.starts_with("WEIGHTS_")
                            || (nonopaque
                                && (k.starts_with("TEXCOORD_") || k.starts_with("COLOR_")));
                        if keep {
                            let acc_i = v.as_i64().ok_or_else(|| {
                                anyhow::anyhow!("invalid attribute accessor index")
                            })? as usize;
                            values_entries
                                .push((k.clone(), Value::Arr(glb.accessor_values(acc_i)?)));
                        }
                    }
                }
                let positions = values_entries
                    .iter()
                    .find(|(k, _)| k == "POSITION")
                    .and_then(|(_, v)| v.as_arr())
                    .ok_or_else(|| anyhow::anyhow!("missing POSITION values"))?;
                let bad_pos = positions.iter().any(|p| {
                    let Some(arr) = p.as_arr() else {
                        return true;
                    };
                    arr.len() != 3 || !arr.iter().all(|v| v.as_f64().is_some_and(f64::is_finite))
                });
                if bad_pos {
                    bail!("{}: invalid attachment positions", path.display());
                }
                let indices = if let Some(ii) = part.get("indices").and_then(Value::as_i64) {
                    glb.accessor_values(ii as usize)?
                } else {
                    (0..positions.len() as i64)
                        .map(|i| Value::Arr(vec![Value::Int(i)]))
                        .collect()
                };
                let npos = positions.len() as i64;
                let bad_idx = indices.iter().any(|row| {
                    let Some(arr) = row.as_arr() else {
                        return true;
                    };
                    arr.len() != 1 || arr[0].as_i64().is_none_or(|idx| idx < 0 || idx >= npos)
                });
                if bad_idx {
                    bail!("{}: invalid attachment indices", path.display());
                }
                let mut targets = Vec::new();
                for tgt in part.get("targets").and_then(Value::as_arr).unwrap_or(&[]) {
                    let mut te = Vec::new();
                    if let Some(entries) = tgt.as_obj() {
                        for (k, v) in entries {
                            let acc_i = v
                                .as_i64()
                                .ok_or_else(|| anyhow::anyhow!("invalid target accessor"))?
                                as usize;
                            te.push((k.clone(), Value::Arr(glb.accessor_values(acc_i)?)));
                        }
                    }
                    targets.push(Value::Obj(te));
                }
                let alpha_obj = if nonopaque {
                    Value::obj([
                        ("name", mat.get("name").cloned().unwrap_or(Value::Null)),
                        (
                            "alphaMode",
                            mat.get("alphaMode").cloned().unwrap_or(Value::Null),
                        ),
                        (
                            "alphaCutoff",
                            mat.get("alphaCutoff").cloned().unwrap_or(Value::Null),
                        ),
                        (
                            "doubleSided",
                            mat.get("doubleSided").cloned().unwrap_or(Value::Null),
                        ),
                    ])
                } else {
                    Value::obj([("alphaMode", Value::Str("OPAQUE".to_string()))])
                };
                parts.push(Value::obj([
                    ("attributes", Value::Obj(values_entries)),
                    ("indices", Value::Arr(indices)),
                    (
                        "mode",
                        Value::Int(part.get("mode").and_then(Value::as_i64).unwrap_or(4)),
                    ),
                    ("targets", Value::Arr(targets)),
                    ("extras", part.get("extras").cloned().unwrap_or(Value::Null)),
                    (
                        "material_name",
                        mat.get("name").cloned().unwrap_or(Value::Null),
                    ),
                    ("alpha", alpha_obj),
                    (
                        "alpha_motion",
                        if nonopaque {
                            mat.get("extras").cloned().unwrap_or(Value::Null)
                        } else {
                            Value::Null
                        },
                    ),
                ]));
            }
            meshes.push(Value::obj([
                ("parts", Value::Arr(parts)),
                (
                    "weights",
                    mesh.get("weights").cloned().unwrap_or(Value::Null),
                ),
                ("extras", mesh.get("extras").cloned().unwrap_or(Value::Null)),
            ]));
        }
        let has_nodes = glb
            .doc
            .get("nodes")
            .and_then(Value::as_arr)
            .is_some_and(|a| !a.is_empty());
        let has_anims = glb
            .doc
            .get("animations")
            .and_then(Value::as_arr)
            .is_some_and(|a| !a.is_empty());
        if meshes.is_empty() && !has_nodes && !has_anims {
            bail!("{}: empty attachment mesh", path.display());
        }
        let node_keep = [
            "name",
            "matrix",
            "rotation",
            "translation",
            "scale",
            "children",
            "mesh",
            "skin",
            "weights",
        ];
        let mut nodes = Vec::new();
        for node in glb.doc.get("nodes").and_then(Value::as_arr).unwrap_or(&[]) {
            let mut ne = Vec::new();
            if let Some(entries) = node.as_obj() {
                for (k, v) in entries {
                    if node_keep.contains(&k.as_str()) {
                        ne.push((k.clone(), v.clone()));
                    }
                }
            }
            nodes.push(Value::Obj(ne));
        }
        let mut skins = Vec::new();
        for skin in glb.doc.get("skins").and_then(Value::as_arr).unwrap_or(&[]) {
            let mut se = Vec::new();
            if let Some(entries) = skin.as_obj() {
                for (k, v) in entries {
                    if k == "inverseBindMatrices" {
                        let acc_i = v
                            .as_i64()
                            .ok_or_else(|| anyhow::anyhow!("invalid inverseBindMatrices"))?
                            as usize;
                        se.push((k.clone(), Value::Arr(glb.accessor_values(acc_i)?)));
                    } else {
                        se.push((k.clone(), v.clone()));
                    }
                }
            }
            skins.push(Value::Obj(se));
        }
        let mut animations = Vec::new();
        for anim in glb
            .doc
            .get("animations")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
        {
            let mut samplers = Vec::new();
            for sampler in anim.get("samplers").and_then(Value::as_arr).unwrap_or(&[]) {
                let mut sme = Vec::new();
                if let Some(entries) = sampler.as_obj() {
                    for (k, v) in entries {
                        if k == "input" || k == "output" {
                            let acc_i = v
                                .as_i64()
                                .ok_or_else(|| anyhow::anyhow!("invalid sampler accessor"))?
                                as usize;
                            sme.push((k.clone(), Value::Arr(glb.accessor_values(acc_i)?)));
                        } else {
                            sme.push((k.clone(), v.clone()));
                        }
                    }
                }
                samplers.push(Value::Obj(sme));
            }
            animations.push(Value::obj([
                ("name", anim.get("name").cloned().unwrap_or(Value::Null)),
                ("extras", anim.get("extras").cloned().unwrap_or(Value::Null)),
                (
                    "channels",
                    anim.get("channels")
                        .cloned()
                        .unwrap_or_else(|| Value::Arr(Vec::new())),
                ),
                ("samplers", Value::Arr(samplers)),
            ]));
        }
        let sha = digest_val(&Value::obj([
            ("load_glb_sha256", Value::Str(load_sha256)),
            ("meshes", Value::Arr(meshes)),
            ("nodes", Value::Arr(nodes)),
            ("skins", Value::Arr(skins)),
            ("animations", Value::Arr(animations)),
            (
                "scenes",
                glb.doc.get("scenes").cloned().unwrap_or(Value::Null),
            ),
            (
                "scene",
                glb.doc.get("scene").cloned().unwrap_or(Value::Null),
            ),
        ]))?;
        let alpha_vec: Vec<String> = alpha_materials.into_iter().collect();
        self.shapes.insert(key, (sha.clone(), alpha_vec.clone()));
        Ok((sha, alpha_vec))
    }

    fn texture_inventory(&mut self, folder: &Path) -> Result<Value> {
        let mut folders = vec![folder.join("textures")];
        if folder.join("manifest.ron").is_file() {
            if let Some(parent) = folder.parent() {
                folders.push(parent.join("common_bf1").join("textures"));
                folders.push(parent.join("common_bf2").join("textures"));
            }
        }
        let mut textures = Vec::new();
        for (index, texture_folder) in folders.iter().enumerate() {
            if !texture_folder.is_dir() {
                continue;
            }
            let mut entries: Vec<PathBuf> = Vec::new();
            for entry in fs::read_dir(texture_folder)? {
                let p = entry?.path();
                if p.extension().and_then(|s| s.to_str()) == Some("ktx2") {
                    entries.push(p);
                }
            }
            entries.sort();
            for candidate in entries {
                let name = candidate
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let fh = self.file_hash(&candidate)?;
                textures.push(Value::Arr(vec![
                    Value::Int(index as i64),
                    Value::Str(name),
                    Value::Str(fh),
                ]));
            }
        }
        Ok(Value::Arr(textures))
    }

    pub(crate) fn shape(&mut self, path: &Path) -> Result<String> {
        let (geom, alpha_names) = self.shape_core(path)?;
        let inv = if !alpha_names.is_empty() {
            if let Some(folder) = path.parent().and_then(|p| p.parent()) {
                self.texture_inventory(folder)?
            } else {
                Value::Arr(Vec::new())
            }
        } else {
            Value::Arr(Vec::new())
        };
        digest_val(&Value::Arr(vec![Value::Str(geom), inv]))
    }

    fn load_candidates(
        &mut self,
        root: &Path,
        key: &str,
        doc: &Value,
    ) -> Result<BTreeMap<&'static str, Value>> {
        let game = doc
            .get("source_game")
            .and_then(Value::as_str)
            .unwrap_or("bf1");
        let common = root.join(format!("common_{game}"));
        let common_doc = self.ron(&common.join("common.ron"))?;
        let world = Value::obj([
            (
                "registries",
                Value::Arr(vec![
                    Value::Arr(vec![
                        Value::Str(key.to_string()),
                        doc.get("textures")
                            .cloned()
                            .unwrap_or_else(|| Value::Arr(Vec::new())),
                    ]),
                    Value::Arr(vec![
                        Value::Str(format!("common_{game}")),
                        common_doc
                            .get("textures")
                            .cloned()
                            .unwrap_or_else(|| Value::Arr(Vec::new())),
                    ]),
                ]),
            ),
            ("candidates", self.texture_inventory(&root.join(key))?),
        ]);
        let mut sides = Vec::new();
        let veh_root = root.join(format!("side_{game}")).join("vehicles");
        let mut manifests: Vec<PathBuf> = Vec::new();
        if veh_root.is_dir() {
            for entry in fs::read_dir(&veh_root)? {
                let p = entry?.path().join("vehicles.ron");
                if p.is_file() {
                    manifests.push(p);
                }
            }
        }
        manifests.sort();
        for manifest in manifests {
            let data = self.ron(&manifest)?;
            let parent = manifest.parent().unwrap();
            let rel = crate::alignment::fmath_exact::slash(parent.strip_prefix(root)?);
            let inv = self.texture_inventory(parent)?;
            sides.push(Value::Arr(vec![
                Value::Str(rel),
                data.get("textures")
                    .cloned()
                    .unwrap_or_else(|| Value::Arr(Vec::new())),
                inv,
            ]));
        }
        let vehicle = Value::obj([
            ("world", world.clone()),
            ("ordered_sides", Value::Arr(sides)),
        ]);
        let soldier = Value::obj([
            ("side", Value::Str(format!("side_{game}"))),
            (
                "candidates",
                self.texture_inventory(&root.join(format!("side_{game}")))?,
            ),
        ]);
        let mut out = BTreeMap::new();
        for &(cat, consumer) in LOAD_CONSUMERS {
            let inputs = if cat == "vehicles_hulls" {
                vehicle.clone()
            } else if cat == "soldier_feet" {
                soldier.clone()
            } else {
                world.clone()
            };
            out.insert(
                cat,
                Value::obj([
                    ("consumer", Value::Str(consumer.to_string())),
                    ("inputs", inputs),
                ]),
            );
        }
        Ok(out)
    }

    fn geometry_sig(&mut self, doc: &Value, folder: &Path, name: &str) -> Result<String> {
        let low = name.to_ascii_lowercase();
        let matches: Vec<&Value> = doc
            .get("geometries")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
            .iter()
            .filter(|r| {
                r.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| n.to_ascii_lowercase() == low)
            })
            .collect();
        if matches.len() != 1 {
            bail!(
                "{}: attachment geometry {} resolves {} times",
                folder.display(),
                crate::util::quote_repr(name),
                matches.len()
            );
        }
        let row = matches[0];
        let mut models: BTreeSet<String> = BTreeSet::new();
        if let Some(m) = row.get("model").and_then(Value::as_str) {
            models.insert(m.to_string());
        }
        for lod in row.get("lods").and_then(Value::as_arr).unwrap_or(&[]) {
            if let Some(arr) = lod.as_arr() {
                if let Some(m) = arr.get(1).and_then(Value::as_str) {
                    models.insert(m.to_string());
                }
            }
        }
        if let Some(far) = row
            .get("far")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            models.insert(far.to_string());
        }
        let mut pairs = Vec::with_capacity(models.len());
        for m in models {
            let p = safe_child(folder, &format!("models/{m}.glb"))?;
            let sh = self.shape(&p)?;
            pairs.push(Value::Arr(vec![Value::Str(m), Value::Str(sh)]));
        }
        digest_val(&Value::Arr(pairs))
    }

    fn class_signature(
        &mut self,
        item: Option<&(Value, PathBuf, Value)>,
    ) -> Result<Option<String>> {
        let Some((row, folder, doc)) = item else {
            return Ok(None);
        };
        let geom = row
            .get("geometry")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let model = match geom {
            Some(g) => Value::Str(self.geometry_sig(doc, folder, g)?),
            None => Value::Null,
        };
        let geom_low = geom.unwrap_or("").to_ascii_lowercase();
        let mut physical = Vec::new();
        for coll in doc.get("collision").and_then(Value::as_arr).unwrap_or(&[]) {
            let cg = coll
                .get("geometry")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if cg == geom_low {
                let sh = match coll
                    .get("glb")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    Some(rel) => Value::Str(self.shape(&safe_child(folder, rel)?)?),
                    None => Value::Null,
                };
                physical.push(Value::Arr(vec![coll.clone(), sh]));
            }
        }
        let sha = digest_val(&Value::obj([
            ("class", row.clone()),
            ("render", model),
            ("collision", Value::Arr(physical)),
        ]))?;
        Ok(Some(sha))
    }

    fn fallen_dependencies(&mut self, root: &Path, key: &str, doc: &Value) -> Result<String> {
        let game = doc
            .get("source_game")
            .and_then(Value::as_str)
            .unwrap_or("bf1");
        let mut paths = Vec::new();
        let classes_dir = root.join("classes");
        let prefix = format!("{game}_");
        if classes_dir.is_dir() {
            for entry in fs::read_dir(&classes_dir)? {
                let p = entry?.path();
                if p.is_file()
                    && p.extension().and_then(|s| s.to_str()) == Some("ron")
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n.starts_with(&prefix))
                {
                    paths.push(p);
                }
            }
        }
        paths.sort();
        let local = root.join(key).join("classes.ron");
        if local.is_file() {
            paths.insert(0, local);
        }
        let common_folder = root.join(format!("common_{game}"));
        let common = self.ron(&common_folder.join("common.ron"))?;
        let mut geometry_names: BTreeSet<String> = BTreeSet::new();
        geometry_names.insert("com_prop_buildzone".to_string());
        let mut definitions = Vec::new();
        let destroyed_hash = fnv1a_lowercase("DestroyedGeometryName");
        let key_set = [destroyed_hash, 0x97C9_31C5_u32];
        for path in paths {
            let values = self.ron(&path)?;
            let rel = crate::alignment::fmath_exact::slash(path.strip_prefix(root)?);
            let d = digest_val(&values)?;
            definitions.push(Value::Arr(vec![Value::Str(rel), Value::Str(d)]));
            for value in values.as_arr().unwrap_or(&[]) {
                for prop in value.get("props").and_then(Value::as_arr).unwrap_or(&[]) {
                    if let Some(arr) = prop.as_arr() {
                        if arr.len() >= 2 {
                            let k = arr[0].as_f64().map(|f| f as u32);
                            if k.is_some_and(|kv| key_set.contains(&kv)) {
                                let text = scalar_str_val(&arr[1]);
                                let trimmed = text.trim();
                                if !trimmed.is_empty() {
                                    geometry_names.insert(trimmed.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
        let map_folder = root.join(key);
        let mut models = Vec::new();
        for name in geometry_names {
            let low = name.to_ascii_lowercase();
            let mut val = Value::Null;
            for (folder, data) in [(&map_folder, doc), (&common_folder, &common)] {
                let row = data
                    .get("geometries")
                    .and_then(Value::as_arr)
                    .and_then(|arr| {
                        arr.iter().find(|g| {
                            g.get("name")
                                .and_then(Value::as_str)
                                .is_some_and(|n| n.to_ascii_lowercase() == low)
                        })
                    });
                let model = row
                    .and_then(|r| r.get("model"))
                    .and_then(Value::as_str)
                    .unwrap_or(&name);
                let glb_path = folder.join("models").join(format!("{model}.glb"));
                if glb_path.is_file() {
                    let s = if row.is_some() {
                        self.geometry_sig(data, folder, &name)?
                    } else {
                        self.shape(&glb_path)?
                    };
                    val = Value::Str(s);
                    break;
                }
            }
            models.push(Value::Arr(vec![Value::Str(name), val]));
        }
        digest_val(&Value::obj([
            ("class_inputs", Value::Arr(definitions)),
            ("wreck_pad_models", Value::Arr(models)),
        ]))
    }

    pub(crate) fn hologram_dependencies(
        &mut self,
        root: &Path,
        key: &str,
        game: &str,
    ) -> Result<Vec<HologramRow>> {
        let common = root.join(format!("common_{game}"));
        let mut rows = Vec::new();
        for &side in HOLOGRAM_ICONS {
            let relative = format!("models/com_icon_{side}.glb");
            let source = if side == "turret" && root.join(key).join(&relative).is_file() {
                root.join(key)
            } else {
                common.clone()
            };
            let path = source.join(&relative);
            let source_rel = crate::alignment::fmath_exact::slash(source.strip_prefix(root)?);
            if !path.is_file() {
                rows.push(HologramRow {
                    name: side.to_string(),
                    sha256: None,
                    missing: true,
                    source: source_rel,
                });
                continue;
            }
            let (positions, indices) = glb_geometry(&path)?;
            if positions.is_empty()
                || indices.is_empty()
                || positions.iter().any(|p| !p.iter().all(|v| v.is_finite()))
            {
                bail!("invalid direct hologram geometry: {}", path.display());
            }
            let glb = GlbFile::read(&path)?;
            let mut bindings = Vec::new();
            for mat in glb
                .doc
                .get("materials")
                .and_then(Value::as_arr)
                .unwrap_or(&[])
            {
                let name = mat
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let safe_ok = name.is_empty()
                    || Path::new(&name).file_name().and_then(|s| s.to_str()) == Some(name.as_str());
                if !safe_ok || name.contains('\\') || name.contains('/') {
                    bail!("unsafe hologram texture name");
                }
                let src_tex = source.join("textures");
                let directory = if src_tex.join(format!("{name}.ktx2")).is_file() {
                    src_tex
                } else {
                    common.join("textures")
                };
                let base = directory.join(format!("{name}.ktx2"));
                if !base.is_file() {
                    bindings.push(Value::Arr(vec![Value::Str(name), Value::Null]));
                    continue;
                }
                let base_h = self.file_hash(&base)?;
                let tier2 = directory.join(format!("{name}.tier2.ktx2"));
                let tier2_h = if tier2.is_file() {
                    self.file_hash(&tier2)?
                } else {
                    base_h.clone()
                };
                let detail = directory.join(format!("{name}.dtl.ktx2"));
                let detail_val = if detail.is_file() {
                    Value::Str(self.file_hash(&detail)?)
                } else {
                    Value::Null
                };
                bindings.push(Value::Arr(vec![
                    Value::Str(name),
                    Value::Str(base_h),
                    Value::Str(tier2_h),
                    detail_val,
                ]));
            }
            let glb_h = self.file_hash(&path)?;
            let sha = digest_val(&Value::Arr(vec![Value::Str(glb_h), Value::Arr(bindings)]))?;
            rows.push(HologramRow {
                name: side.to_string(),
                sha256: Some(sha),
                missing: false,
                source: source_rel,
            });
        }
        Ok(rows)
    }

    pub(crate) fn water(
        &mut self,
        folder: &Path,
        doc: &Value,
    ) -> Result<(Option<String>, Option<f64>)> {
        let Some(water) = doc.get("water").filter(|v| !matches!(v, Value::Null)) else {
            return Ok((None, None));
        };
        let glb_rel = water
            .get("glb")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("missing water glb"))?;
        let glb_path = safe_child(folder, glb_rel)?;
        let (positions, _) = glb_geometry(&glb_path)?;
        if positions.is_empty() {
            bail!("{}: empty water plane", folder.display());
        }
        let height = water
            .get("height")
            .and_then(Value::as_f64)
            .ok_or_else(|| anyhow::anyhow!("missing water height"))?;
        if !height.is_finite() {
            bail!("{}: nonfinite water height", folder.display());
        }
        let worst = positions
            .iter()
            .map(|p| (p[1] - height).abs())
            .fold(0.0_f64, f64::max);
        let config = match water.get("config") {
            None | Some(Value::Null) => Value::Obj(Vec::new()),
            Some(v) => v.clone(),
        };
        let sh = self.shape(&folder.join(glb_rel))?;
        let d = digest_val(&Value::obj([
            ("shape", Value::Str(sh)),
            ("height", Value::Float(height)),
            ("wet", water.get("wet").cloned().unwrap_or(Value::Null)),
            ("motion_and_shading", config),
        ]))?;
        Ok((Some(d), Some(worst)))
    }

    fn files_rows(
        &mut self,
        reference: &Path,
        source: &Path,
        category: &str,
        patterns: &[String],
    ) -> Result<Vec<AttachEntry>> {
        let mut names: BTreeSet<String> = BTreeSet::new();
        for root in [reference, source] {
            for pat in patterns {
                for p in glob_files(root, pat)? {
                    if p.is_file() {
                        if let Ok(rel) = p.strip_prefix(root) {
                            names.insert(crate::alignment::fmath_exact::slash(rel));
                        }
                    }
                }
            }
        }
        let mut rows = Vec::new();
        for name in names {
            let mut vals: [Option<String>; 2] = [None, None];
            for (idx, root) in [reference, source].iter().enumerate() {
                let path = root.join(&name);
                if !path.is_file() {
                    vals[idx] = None;
                } else {
                    match path.extension().and_then(|s| s.to_str()) {
                        Some("glb") => vals[idx] = Some(self.shape(&path)?),
                        Some("ron") => {
                            let r = self.ron(&path)?;
                            vals[idx] = Some(digest_val(&r)?);
                        }
                        _ => vals[idx] = Some(sha256_bytes(&fs::read(&path)?)),
                    }
                }
            }
            rows.push(AttachEntry::Standard(make_row_typed(
                category,
                &name,
                vals[0].as_deref(),
                vals[1].as_deref(),
            )));
        }
        Ok(rows)
    }
}

pub(crate) struct HologramRow {
    pub(crate) name: String,
    pub(crate) sha256: Option<String>,
    pub(crate) missing: bool,
    pub(crate) source: String,
}

type ClassRowEntry = (Value, PathBuf, Value);

fn class_rows(
    cache: &mut AttachCache,
    root: &Path,
    key: &str,
) -> Result<(PathBuf, Value, BTreeMap<String, ClassRowEntry>)> {
    let folder = root.join(key);
    let doc = cache.ron(&folder.join("manifest.ron"))?;
    let game = doc
        .get("source_game")
        .and_then(Value::as_str)
        .unwrap_or("bf1");
    let common_folder = root.join(format!("common_{game}"));
    let common = cache.ron(&common_folder.join("common.ron"))?;
    let mut classes = BTreeMap::new();
    for (origin, data) in [(&folder, &doc), (&common_folder, &common)] {
        for row in data.get("classes").and_then(Value::as_arr).unwrap_or(&[]) {
            if let Some(n) = row.get("name").and_then(Value::as_str) {
                classes
                    .entry(n.to_ascii_lowercase())
                    .or_insert_with(|| (row.clone(), origin.clone(), data.clone()));
            }
        }
    }
    Ok((folder, doc, classes))
}

fn worlds(doc: &Value) -> Vec<(String, &[Value])> {
    let mut out = Vec::new();
    let base = doc.get("instances").and_then(Value::as_arr).unwrap_or(&[]);
    out.push(("base".to_string(), base));
    for (i, layer) in doc
        .get("layers")
        .and_then(Value::as_arr)
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        let lname = layer.get("name").and_then(Value::as_str).unwrap_or("");
        let insts = layer
            .get("instances")
            .and_then(Value::as_arr)
            .unwrap_or(&[]);
        out.push((format!("layer:{i}:{lname}"), insts));
    }
    out
}

fn is_truthy_opt(v: Option<&Value>) -> bool {
    v.is_some_and(val_is_truthy)
}

pub fn attachment_map_typed(reference: &Path, source: &Path, key: &str) -> AttachmentReceipt {
    let mut cache = AttachCache::default();
    let mut objects: Vec<AttachEntry> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    let res: Result<()> = (|| {
        let (rf, rd, rc) = class_rows(&mut cache, reference, key)?;
        let (sf, sd, sc) = class_rows(&mut cache, source, key)?;
        let game = rd
            .get("source_game")
            .and_then(Value::as_str)
            .unwrap_or("bf1")
            .to_string();
        let src_game = sd
            .get("source_game")
            .and_then(Value::as_str)
            .unwrap_or("bf1");
        if src_game != game {
            bail!("source game differs from reference");
        }
        let loads_ref = cache.load_candidates(reference, key, &rd)?;
        let loads_src = cache.load_candidates(source, key, &sd)?;
        for &(category, consumer) in LOAD_CONSUMERS {
            let dr = digest_val(&loads_ref[category])?;
            let ds = digest_val(&loads_src[category])?;
            let mut row = make_row_typed(category, "texture_load_candidates", Some(&dr), Some(&ds));
            row.consumer = Some(consumer.to_string());
            objects.push(AttachEntry::Standard(row));
        }
        let all_names: BTreeSet<String> = rc.keys().chain(sc.keys()).cloned().collect();
        for name in &all_names {
            let ri = rc.get(name);
            let si = sc.get(name);
            let has_door_turret = [ri, si].iter().any(|opt| {
                opt.is_some_and(|(r, _, _)| {
                    is_truthy_opt(r.get("door")) || is_truthy_opt(r.get("turret_rig"))
                })
            });
            if has_door_turret {
                let s1 = cache.class_signature(ri)?;
                let s2 = cache.class_signature(si)?;
                objects.push(AttachEntry::Standard(make_row_typed(
                    "doors_turrets",
                    name,
                    s1.as_deref(),
                    s2.as_deref(),
                )));
            }
            let has_cp_pad = [ri, si].iter().any(|opt| {
                opt.is_some_and(|(r, _, _)| {
                    r.get("base").and_then(Value::as_str).is_some_and(|b| {
                        let l = b.to_ascii_lowercase();
                        l == "commandpost" || l == "vehiclespawn"
                    })
                })
            });
            if has_cp_pad {
                let s1 = cache.class_signature(ri)?;
                let s2 = cache.class_signature(si)?;
                objects.push(AttachEntry::Standard(make_row_typed(
                    "command_posts_pads",
                    name,
                    s1.as_deref(),
                    s2.as_deref(),
                )));
            }
        }
        let holo_ref = cache.hologram_dependencies(reference, key, &game)?;
        let holo_src = cache.hologram_dependencies(source, key, &game)?;
        for (a, b) in holo_ref.iter().zip(holo_src.iter()) {
            let mut row = make_row_typed(
                "command_posts_pads",
                &format!("hologram_icon:{}", a.name),
                a.sha256.as_deref(),
                b.sha256.as_deref(),
            );
            row.reference_missing = Some(a.missing);
            row.source_missing = Some(b.missing);
            row.reference_lookup = Some(a.source.clone());
            row.source_lookup = Some(b.source.clone());
            objects.push(AttachEntry::Standard(row));
        }
        let fallen_r = cache.fallen_dependencies(reference, key, &rd)?;
        let fallen_s = cache.fallen_dependencies(source, key, &sd)?;
        objects.push(AttachEntry::Standard(make_row_typed(
            "doors_turrets",
            "all_authored_wrecks_pads_and_class_inputs",
            Some(&fallen_r),
            Some(&fallen_s),
        )));

        let file_groups: [(&str, Vec<String>); 3] = [
            (
                "vehicles_hulls",
                vec![
                    format!("side_{game}/vehicles/*/vehicles.ron"),
                    format!("side_{game}/vehicles/*/models/*.glb"),
                    format!("side_{game}/vehicles/*/collision/*.glb"),
                    format!("side_{game}/vehicles/*/walkers/*.glb"),
                ],
            ),
            (
                "soldier_feet",
                vec![
                    format!("side_{game}/soldiers/*.glb"),
                    format!("side_{game}/soldiers/*.ron"),
                ],
            ),
            (
                "shadows",
                vec![
                    format!("side_{game}/vehicles/*/shadows/*.ron"),
                    format!("{key}/shadows/*.ron"),
                ],
            ),
        ];
        for (category, patterns) in file_groups {
            let rows = cache.files_rows(reference, source, category, &patterns)?;
            if rows.is_empty() && (category == "vehicles_hulls" || category == "soldier_feet") {
                errors.push(format!("{category}: required side inventory missing"));
            }
            objects.extend(rows);
        }
        let shadow_r = digest_val(&Value::Arr(vec![
            rd.get("lighting").cloned().unwrap_or(Value::Null),
            cache.texture_inventory(&reference.join(format!("common_{game}")))?,
        ]))?;
        let shadow_s = digest_val(&Value::Arr(vec![
            sd.get("lighting").cloned().unwrap_or(Value::Null),
            cache.texture_inventory(&source.join(format!("common_{game}")))?,
        ]))?;
        objects.push(AttachEntry::Standard(make_row_typed(
            "shadows",
            "lighting_and_common_shadow_art",
            Some(&shadow_r),
            Some(&shadow_s),
        )));

        let veh_bases = [
            "hover",
            "treaded",
            "walker",
            "flyer",
            "carrier",
            "commandhover",
            "commandwalker",
            "commandflyer",
        ];
        for name in &all_names {
            let ri = rc.get(name);
            let si = sc.get(name);
            let is_veh = [ri, si].iter().any(|opt| {
                opt.is_some_and(|(r, _, _)| {
                    r.get("base")
                        .and_then(Value::as_str)
                        .is_some_and(|b| veh_bases.contains(&b.to_ascii_lowercase().as_str()))
                })
            });
            if is_veh {
                let s1 = cache.class_signature(ri)?;
                let s2 = cache.class_signature(si)?;
                objects.push(AttachEntry::Standard(make_row_typed(
                    "vehicles_hulls",
                    &format!("map:{name}"),
                    s1.as_deref(),
                    s2.as_deref(),
                )));
            }
        }

        let mut foliage_digests = Vec::new();
        for (folder, doc, classes) in [(&rf, &rd, &rc), (&sf, &sd, &sc)] {
            let val = match doc.get("foliage") {
                None | Some(Value::Null) => Value::Obj(Vec::new()),
                Some(v) => v.clone(),
            };
            let terrain = doc
                .get("terrain_glb")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let mut meshes = Vec::new();
            for mesh in val.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
                if mesh.get("kind").and_then(Value::as_str) == Some("Model") {
                    if let Some(mname) = mesh
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        let gs = cache.geometry_sig(doc, folder, mname)?;
                        meshes.push(Value::Arr(vec![
                            Value::Str(mname.to_string()),
                            Value::Str(gs),
                        ]));
                    }
                }
            }
            let mut path_models = Vec::new();
            for inst in val.get("path_props").and_then(Value::as_arr).unwrap_or(&[]) {
                let cls_val = inst.get("class").cloned().unwrap_or(Value::Null);
                let cls_key = inst
                    .get("class")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let cs = cache.class_signature(classes.get(&cls_key))?;
                path_models.push(Value::Arr(vec![
                    cls_val,
                    cs.map_or(Value::Null, Value::Str),
                ]));
            }
            let inst_sha = match val
                .get("instances")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                Some(rel) => Value::Str(sha256_bytes(&fs::read(safe_child(folder, rel)?)?)),
                None => Value::Null,
            };
            let mut attachments = Vec::new();
            for (cname, item) in classes {
                if is_truthy_opt(item.0.get("attach")) {
                    attachments.push(Value::Arr(vec![
                        Value::Str(cname.clone()),
                        item.0
                            .get("attach")
                            .cloned()
                            .unwrap_or_else(|| Value::Arr(Vec::new())),
                    ]));
                }
            }
            let has_leaf = is_truthy_opt(doc.get("leaf"));
            let has_fol = val_is_truthy(&val);
            let alpha_candidates = if has_leaf || has_fol {
                cache.texture_inventory(folder)?
            } else {
                Value::Arr(Vec::new())
            };
            let terrain_shape = match terrain {
                Some(rel) => Value::Str(cache.shape(&safe_child(folder, rel)?)?),
                None => Value::Null,
            };
            foliage_digests.push(digest_val(&Value::obj([
                ("manifest", val),
                ("instances", inst_sha),
                ("models", Value::Arr(meshes)),
                ("path_models", Value::Arr(path_models)),
                (
                    "leaf_classes",
                    doc.get("leaf")
                        .cloned()
                        .unwrap_or_else(|| Value::Arr(Vec::new())),
                ),
                ("wind", doc.get("wind").cloned().unwrap_or(Value::Null)),
                ("attachments", Value::Arr(attachments)),
                ("alpha_candidates", alpha_candidates),
                ("terrain", terrain_shape),
                (
                    "terrain_query_size",
                    doc.get("terrain_query_size")
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
            ]))?);
        }
        objects.push(AttachEntry::Standard(make_row_typed(
            "foliage",
            "terrain_anchoring_and_models",
            Some(&foliage_digests[0]),
            Some(&foliage_digests[1]),
        )));

        let (wr_sha, wr_res) = cache.water(&rf, &rd)?;
        let (ws_sha, ws_res) = cache.water(&sf, &sd)?;
        let mut water_row = make_row_typed(
            "water",
            "all_plane_vertices_and_motion_flags",
            wr_sha.as_deref(),
            ws_sha.as_deref(),
        );
        water_row.reference_plane_residual_m = Some(wr_res);
        water_row.source_plane_residual_m = Some(ws_res);
        if let (Some(r0), Some(r1)) = (wr_res, ws_res) {
            if r1 > r0 + 1e-6 {
                water_row.status = "offender".to_string();
                water_row.evidence = "water_vertex_above_reference_plane_residual".to_string();
            }
        }
        objects.push(AttachEntry::Standard(water_row));

        for (doc, classes, label) in [(&rd, &rc, "reference"), (&sd, &sc, "source")] {
            let mut count_order: Vec<(String, i64)> = Vec::new();
            let mut records = Vec::new();
            let mut total: i64 = 0;
            for (layer, instances) in worlds(doc) {
                for (index, inst) in instances.iter().enumerate() {
                    let cls_key = inst
                        .get("class")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let row = classes.get(&cls_key).map(|x| &x.0);
                    let has_art = row.is_some_and(|r| is_truthy_opt(r.get("geometry")));
                    let has_coll = row.is_some_and(|r| is_truthy_opt(r.get("collision")));
                    let presence = format!(
                        "art:{}:collision_list:{}",
                        i32::from(has_art),
                        i32::from(has_coll)
                    );
                    if let Some((_, c)) = count_order.iter_mut().find(|(k, _)| k == &presence) {
                        *c += 1;
                    } else {
                        count_order.push((presence.clone(), 1));
                    }
                    total += 1;
                    records.push(Value::Arr(vec![
                        Value::Str(layer.clone()),
                        Value::Int(index as i64),
                        inst.get("name").cloned().unwrap_or(Value::Null),
                        inst.get("class").cloned().unwrap_or(Value::Null),
                        Value::Str(presence),
                    ]));
                }
            }
            let counts = Value::Obj(
                count_order
                    .into_iter()
                    .map(|(k, v)| (k, Value::Int(v)))
                    .collect(),
            );
            let inv_sha = digest_val(&Value::Arr(records))?;
            objects.push(AttachEntry::Presence(PresenceRow {
                category: "art_collision_presence".to_string(),
                name: label.to_string(),
                status: "pass".to_string(),
                evidence: "enumerated_for_placed_surface_gate".to_string(),
                placements: total,
                counts,
                inventory_sha256: inv_sha,
                note: "Collision lists alone do not determine physical presence; the surface gate resolves geometry and primitives.".to_string(),
            }));
        }
        Ok(())
    })();

    if let Err(err) = res {
        errors.push(err.to_string());
    }

    let mut categories_entries = Vec::new();
    for &cat in REQUIRED_CATEGORIES {
        let mut count_order: Vec<(String, i64)> = Vec::new();
        let mut n_items: i64 = 0;
        let mut has_off = false;
        let mut has_unm = false;
        for row in &objects {
            if row.category() == cat {
                n_items += 1;
                let st = row.status();
                if st == "offender" {
                    has_off = true;
                }
                if st == "unmeasured" {
                    has_unm = true;
                }
                if let Some((_, c)) = count_order.iter_mut().find(|(k, _)| k == st) {
                    *c += 1;
                } else {
                    count_order.push((st.to_string(), 1));
                }
            }
        }
        let cat_status = if has_off {
            "offender"
        } else if !errors.is_empty() || has_unm {
            "unmeasured"
        } else {
            "pass"
        };
        let summary = CategorySummary {
            items: n_items,
            counts: Value::Obj(
                count_order
                    .into_iter()
                    .map(|(k, v)| (k, Value::Int(v)))
                    .collect(),
            ),
            status: cat_status.to_string(),
        };
        categories_entries.push((cat.to_string(), to_value(&summary)));
    }
    let status = if objects.iter().any(|r| r.status() == "offender") {
        "offender"
    } else if !errors.is_empty() || objects.iter().any(|r| r.status() == "unmeasured") {
        "unmeasured"
    } else {
        "pass"
    };
    AttachmentReceipt {
        method: METHOD.to_string(),
        complete: status != "unmeasured",
        status: status.to_string(),
        categories: Value::Obj(categories_entries),
        objects,
        errors,
        baseline: "Exact identity proves zero increase over PS2 at every pose. Absolute animated PS2 residuals and original-game captures are not measured here.".to_string(),
    }
}

pub use crate::alignment::attachment_validate::run;
