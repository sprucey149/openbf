//! Inventory world attachments and prove unchanged shape/motion where possible
//! (port of scripts/render_attachment_check.py).

use crate::alignment::attachment_validate::{glob_files, make_row, py_str, set_field};
use crate::alignment::fingerprint::{
    digest, glb_geometry, obj_entries, read_ron, safe_child, GlbDoc,
};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use sha2::{Digest, Sha256};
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

#[derive(Default)]
pub(crate) struct AttachCache {
    file_hashes: HashMap<(String, i64, u64), String>,
    rons: HashMap<(String, i64, u64), PyJson>,
    shapes: HashMap<(String, i64, u64), (String, Vec<String>)>,
}

fn stat_key(path: &Path) -> Result<(String, i64, u64)> {
    let meta = fs::metadata(path)?;
    let resolved = fs::canonicalize(path)?;
    let mtime_ns = crate::alignment::pynum::mtime_ns(&meta);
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
        let bytes = fs::read(path)?;
        let mut h = Sha256::new();
        h.update(&bytes);
        let hex = format!("{:x}", h.finalize());
        self.file_hashes.insert(key, hex.clone());
        Ok(hex)
    }

    fn ron(&mut self, path: &Path) -> Result<PyJson> {
        let key = stat_key(path)?;
        if let Some(hit) = self.rons.get(&key) {
            return Ok(hit.clone());
        }
        let doc = read_ron(path)?;
        self.rons.insert(key, doc.clone());
        Ok(doc)
    }

    fn shape_core(&mut self, path: &Path) -> Result<(String, Vec<String>)> {
        let key = stat_key(path)?;
        if let Some(hit) = self.shapes.get(&key) {
            return Ok(hit.clone());
        }
        let load_sha256 = self.file_hash(path)?;
        let glb = GlbDoc::read(path)?;
        let materials = glb
            .doc
            .get("materials")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[]);
        let mut meshes = Vec::new();
        let mut alpha_materials: BTreeSet<String> = BTreeSet::new();
        for mesh in glb
            .doc
            .get("meshes")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            let mut parts = Vec::new();
            for part in mesh
                .get("primitives")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
            {
                let attrs = part.get("attributes").unwrap_or(&PyJson::Null);
                let mat = part
                    .get("material")
                    .and_then(|v| v.as_i64())
                    .and_then(|i| materials.get(i as usize))
                    .unwrap_or(&PyJson::Null);
                let nonopaque = mat
                    .get("alphaMode")
                    .and_then(|v| v.as_str())
                    .unwrap_or("OPAQUE")
                    != "OPAQUE";
                if nonopaque {
                    if let Some(mn) = mat
                        .get("name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        alpha_materials.insert(mn.to_string());
                    }
                }
                if attrs.get("POSITION").is_none() {
                    bail!("{}: missing attachment positions", path.display());
                }
                let mut values_entries: Vec<(String, PyJson)> = Vec::new();
                if let Some(entries) = obj_entries(attrs) {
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
                                .push((k.to_string(), PyJson::Arr(glb.accessor_json(acc_i)?)));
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
                let indices = if let Some(ii) = part.get("indices").and_then(|v| v.as_i64()) {
                    glb.accessor_json(ii as usize)?
                } else {
                    (0..positions.len() as i64)
                        .map(|i| PyJson::Arr(vec![PyJson::Int(i)]))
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
                for tgt in part.get("targets").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                    let mut te = Vec::new();
                    if let Some(entries) = obj_entries(tgt) {
                        for (k, v) in entries {
                            let acc_i = v
                                .as_i64()
                                .ok_or_else(|| anyhow::anyhow!("invalid target accessor"))?
                                as usize;
                            te.push((k.to_string(), PyJson::Arr(glb.accessor_json(acc_i)?)));
                        }
                    }
                    targets.push(PyJson::ObjOrd(te));
                }
                let alpha_obj = if nonopaque {
                    PyJson::obj_ord([
                        ("name", mat.get("name").cloned().unwrap_or(PyJson::Null)),
                        (
                            "alphaMode",
                            mat.get("alphaMode").cloned().unwrap_or(PyJson::Null),
                        ),
                        (
                            "alphaCutoff",
                            mat.get("alphaCutoff").cloned().unwrap_or(PyJson::Null),
                        ),
                        (
                            "doubleSided",
                            mat.get("doubleSided").cloned().unwrap_or(PyJson::Null),
                        ),
                    ])
                } else {
                    PyJson::obj_ord([("alphaMode", PyJson::Str("OPAQUE".to_string()))])
                };
                parts.push(PyJson::obj_ord([
                    ("attributes", PyJson::ObjOrd(values_entries)),
                    ("indices", PyJson::Arr(indices)),
                    (
                        "mode",
                        PyJson::Int(part.get("mode").and_then(|v| v.as_i64()).unwrap_or(4)),
                    ),
                    ("targets", PyJson::Arr(targets)),
                    (
                        "extras",
                        part.get("extras").cloned().unwrap_or(PyJson::Null),
                    ),
                    (
                        "material_name",
                        mat.get("name").cloned().unwrap_or(PyJson::Null),
                    ),
                    ("alpha", alpha_obj),
                    (
                        "alpha_motion",
                        if nonopaque {
                            mat.get("extras").cloned().unwrap_or(PyJson::Null)
                        } else {
                            PyJson::Null
                        },
                    ),
                ]));
            }
            meshes.push(PyJson::obj_ord([
                ("parts", PyJson::Arr(parts)),
                (
                    "weights",
                    mesh.get("weights").cloned().unwrap_or(PyJson::Null),
                ),
                (
                    "extras",
                    mesh.get("extras").cloned().unwrap_or(PyJson::Null),
                ),
            ]));
        }
        let has_nodes = glb
            .doc
            .get("nodes")
            .and_then(|v| v.as_arr())
            .is_some_and(|a| !a.is_empty());
        let has_anims = glb
            .doc
            .get("animations")
            .and_then(|v| v.as_arr())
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
        for node in glb.doc.get("nodes").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            let mut ne = Vec::new();
            if let Some(entries) = obj_entries(node) {
                for (k, v) in entries {
                    if node_keep.contains(&k) {
                        ne.push((k.to_string(), v.clone()));
                    }
                }
            }
            nodes.push(PyJson::ObjOrd(ne));
        }
        let mut skins = Vec::new();
        for skin in glb.doc.get("skins").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            let mut se = Vec::new();
            if let Some(entries) = obj_entries(skin) {
                for (k, v) in entries {
                    if k == "inverseBindMatrices" {
                        let acc_i = v
                            .as_i64()
                            .ok_or_else(|| anyhow::anyhow!("invalid inverseBindMatrices"))?
                            as usize;
                        se.push((k.to_string(), PyJson::Arr(glb.accessor_json(acc_i)?)));
                    } else {
                        se.push((k.to_string(), v.clone()));
                    }
                }
            }
            skins.push(PyJson::ObjOrd(se));
        }
        let mut animations = Vec::new();
        for anim in glb
            .doc
            .get("animations")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            let mut samplers = Vec::new();
            for sampler in anim.get("samplers").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                let mut sme = Vec::new();
                if let Some(entries) = obj_entries(sampler) {
                    for (k, v) in entries {
                        if k == "input" || k == "output" {
                            let acc_i = v
                                .as_i64()
                                .ok_or_else(|| anyhow::anyhow!("invalid sampler accessor"))?
                                as usize;
                            sme.push((k.to_string(), PyJson::Arr(glb.accessor_json(acc_i)?)));
                        } else {
                            sme.push((k.to_string(), v.clone()));
                        }
                    }
                }
                samplers.push(PyJson::ObjOrd(sme));
            }
            animations.push(PyJson::obj_ord([
                ("name", anim.get("name").cloned().unwrap_or(PyJson::Null)),
                (
                    "extras",
                    anim.get("extras").cloned().unwrap_or(PyJson::Null),
                ),
                (
                    "channels",
                    anim.get("channels")
                        .cloned()
                        .unwrap_or_else(|| PyJson::Arr(Vec::new())),
                ),
                ("samplers", PyJson::Arr(samplers)),
            ]));
        }
        let sha = digest(&PyJson::obj_ord([
            ("load_glb_sha256", PyJson::Str(load_sha256)),
            ("meshes", PyJson::Arr(meshes)),
            ("nodes", PyJson::Arr(nodes)),
            ("skins", PyJson::Arr(skins)),
            ("animations", PyJson::Arr(animations)),
            (
                "scenes",
                glb.doc.get("scenes").cloned().unwrap_or(PyJson::Null),
            ),
            (
                "scene",
                glb.doc.get("scene").cloned().unwrap_or(PyJson::Null),
            ),
        ]))?;
        let alpha_vec: Vec<String> = alpha_materials.into_iter().collect();
        self.shapes.insert(key, (sha.clone(), alpha_vec.clone()));
        Ok((sha, alpha_vec))
    }

    fn texture_inventory(&mut self, folder: &Path) -> Result<PyJson> {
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
                textures.push(PyJson::Arr(vec![
                    PyJson::Int(index as i64),
                    PyJson::Str(name),
                    PyJson::Str(fh),
                ]));
            }
        }
        Ok(PyJson::Arr(textures))
    }

    pub(crate) fn shape(&mut self, path: &Path) -> Result<String> {
        let (geom, alpha_names) = self.shape_core(path)?;
        let inv = if !alpha_names.is_empty() {
            if let Some(folder) = path.parent().and_then(|p| p.parent()) {
                self.texture_inventory(folder)?
            } else {
                PyJson::Arr(Vec::new())
            }
        } else {
            PyJson::Arr(Vec::new())
        };
        digest(&PyJson::Arr(vec![PyJson::Str(geom), inv]))
    }

    fn load_candidates(
        &mut self,
        root: &Path,
        key: &str,
        doc: &PyJson,
    ) -> Result<BTreeMap<&'static str, PyJson>> {
        let game = doc
            .get("source_game")
            .and_then(|v| v.as_str())
            .unwrap_or("bf1");
        let common = root.join(format!("common_{game}"));
        let common_doc = self.ron(&common.join("common.ron"))?;
        let world = PyJson::obj_ord([
            (
                "registries",
                PyJson::Arr(vec![
                    PyJson::Arr(vec![
                        PyJson::Str(key.to_string()),
                        doc.get("textures")
                            .cloned()
                            .unwrap_or_else(|| PyJson::Arr(Vec::new())),
                    ]),
                    PyJson::Arr(vec![
                        PyJson::Str(format!("common_{game}")),
                        common_doc
                            .get("textures")
                            .cloned()
                            .unwrap_or_else(|| PyJson::Arr(Vec::new())),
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
            let rel = crate::alignment::pynum::slash(parent.strip_prefix(root)?);
            let inv = self.texture_inventory(parent)?;
            sides.push(PyJson::Arr(vec![
                PyJson::Str(rel),
                data.get("textures")
                    .cloned()
                    .unwrap_or_else(|| PyJson::Arr(Vec::new())),
                inv,
            ]));
        }
        let vehicle = PyJson::obj_ord([
            ("world", world.clone()),
            ("ordered_sides", PyJson::Arr(sides)),
        ]);
        let soldier = PyJson::obj_ord([
            ("side", PyJson::Str(format!("side_{game}"))),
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
                PyJson::obj_ord([
                    ("consumer", PyJson::Str(consumer.to_string())),
                    ("inputs", inputs),
                ]),
            );
        }
        Ok(out)
    }

    fn geometry_sig(&mut self, doc: &PyJson, folder: &Path, name: &str) -> Result<String> {
        let low = name.to_ascii_lowercase();
        let matches: Vec<&PyJson> = doc
            .get("geometries")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .filter(|r| {
                r.get("name")
                    .and_then(|v| v.as_str())
                    .is_some_and(|n| n.to_ascii_lowercase() == low)
            })
            .collect();
        if matches.len() != 1 {
            bail!(
                "{}: attachment geometry {} resolves {} times",
                folder.display(),
                crate::util::py_repr(name),
                matches.len()
            );
        }
        let row = matches[0];
        let mut models: BTreeSet<String> = BTreeSet::new();
        if let Some(m) = row.get("model").and_then(|v| v.as_str()) {
            models.insert(m.to_string());
        }
        for lod in row.get("lods").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            if let Some(arr) = lod.as_arr() {
                if let Some(m) = arr.get(1).and_then(|v| v.as_str()) {
                    models.insert(m.to_string());
                }
            }
        }
        if let Some(far) = row
            .get("far")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            models.insert(far.to_string());
        }
        let mut pairs = Vec::with_capacity(models.len());
        for m in models {
            let p = safe_child(folder, &format!("models/{m}.glb"))?;
            let sh = self.shape(&p)?;
            pairs.push(PyJson::Arr(vec![PyJson::Str(m), PyJson::Str(sh)]));
        }
        digest(&PyJson::Arr(pairs))
    }

    fn class_signature(
        &mut self,
        item: Option<&(PyJson, PathBuf, PyJson)>,
    ) -> Result<Option<String>> {
        let Some((row, folder, doc)) = item else {
            return Ok(None);
        };
        let geom = row
            .get("geometry")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let model = match geom {
            Some(g) => PyJson::Str(self.geometry_sig(doc, folder, g)?),
            None => PyJson::Null,
        };
        let geom_low = geom.unwrap_or("").to_ascii_lowercase();
        let mut physical = Vec::new();
        for coll in doc.get("collision").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            let cg = coll
                .get("geometry")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if cg == geom_low {
                let sh = match coll
                    .get("glb")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    Some(rel) => PyJson::Str(self.shape(&safe_child(folder, rel)?)?),
                    None => PyJson::Null,
                };
                physical.push(PyJson::Arr(vec![coll.clone(), sh]));
            }
        }
        let sha = digest(&PyJson::obj_ord([
            ("class", row.clone()),
            ("render", model),
            ("collision", PyJson::Arr(physical)),
        ]))?;
        Ok(Some(sha))
    }

    fn fallen_dependencies(&mut self, root: &Path, key: &str, doc: &PyJson) -> Result<String> {
        let game = doc
            .get("source_game")
            .and_then(|v| v.as_str())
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
            let rel = crate::alignment::pynum::slash(path.strip_prefix(root)?);
            let d = digest(&values)?;
            definitions.push(PyJson::Arr(vec![PyJson::Str(rel), PyJson::Str(d)]));
            for value in values.as_arr().unwrap_or(&[]) {
                for prop in value.get("props").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                    if let Some(arr) = prop.as_arr() {
                        if arr.len() >= 2 {
                            let k = arr[0].as_f64().map(|f| f as u32);
                            if k.is_some_and(|kv| key_set.contains(&kv)) {
                                let text = py_str(&arr[1]);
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
            let mut val = PyJson::Null;
            for (folder, data) in [(&map_folder, doc), (&common_folder, &common)] {
                let row = data
                    .get("geometries")
                    .and_then(|v| v.as_arr())
                    .and_then(|arr| {
                        arr.iter().find(|g| {
                            g.get("name")
                                .and_then(|v| v.as_str())
                                .is_some_and(|n| n.to_ascii_lowercase() == low)
                        })
                    });
                let model = row
                    .and_then(|r| r.get("model"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(&name);
                let glb_path = folder.join("models").join(format!("{model}.glb"));
                if glb_path.is_file() {
                    let s = if row.is_some() {
                        self.geometry_sig(data, folder, &name)?
                    } else {
                        self.shape(&glb_path)?
                    };
                    val = PyJson::Str(s);
                    break;
                }
            }
            models.push(PyJson::Arr(vec![PyJson::Str(name), val]));
        }
        digest(&PyJson::obj_ord([
            ("class_inputs", PyJson::Arr(definitions)),
            ("wreck_pad_models", PyJson::Arr(models)),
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
            let source_rel = crate::alignment::pynum::slash(source.strip_prefix(root)?);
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
            let glb = GlbDoc::read(&path)?;
            let mut bindings = Vec::new();
            for mat in glb
                .doc
                .get("materials")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
            {
                let name = mat
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let safe_ok = if name.is_empty() {
                    true
                } else {
                    Path::new(&name).file_name().and_then(|s| s.to_str()) == Some(name.as_str())
                };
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
                    bindings.push(PyJson::Arr(vec![PyJson::Str(name), PyJson::Null]));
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
                    PyJson::Str(self.file_hash(&detail)?)
                } else {
                    PyJson::Null
                };
                bindings.push(PyJson::Arr(vec![
                    PyJson::Str(name),
                    PyJson::Str(base_h),
                    PyJson::Str(tier2_h),
                    detail_val,
                ]));
            }
            let glb_h = self.file_hash(&path)?;
            let sha = digest(&PyJson::Arr(vec![
                PyJson::Str(glb_h),
                PyJson::Arr(bindings),
            ]))?;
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
        doc: &PyJson,
    ) -> Result<(Option<String>, Option<f64>)> {
        let Some(water) = doc.get("water").filter(|v| !matches!(v, PyJson::Null)) else {
            return Ok((None, None));
        };
        let glb_rel = water
            .get("glb")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing water glb"))?;
        let glb_path = safe_child(folder, glb_rel)?;
        let (positions, _) = glb_geometry(&glb_path)?;
        if positions.is_empty() {
            bail!("{}: empty water plane", folder.display());
        }
        let height = water
            .get("height")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| anyhow::anyhow!("missing water height"))?;
        if !height.is_finite() {
            bail!("{}: nonfinite water height", folder.display());
        }
        let worst = positions
            .iter()
            .map(|p| (p[1] - height).abs())
            .fold(0.0_f64, f64::max);
        let config = match water.get("config") {
            None | Some(PyJson::Null) => PyJson::ObjOrd(Vec::new()),
            Some(v) => v.clone(),
        };
        let sh = self.shape(&folder.join(glb_rel))?;
        let d = digest(&PyJson::obj_ord([
            ("shape", PyJson::Str(sh)),
            ("height", PyJson::Float(height)),
            ("wet", water.get("wet").cloned().unwrap_or(PyJson::Null)),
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
    ) -> Result<Vec<PyJson>> {
        let mut names: BTreeSet<String> = BTreeSet::new();
        for root in [reference, source] {
            for pat in patterns {
                for p in glob_files(root, pat)? {
                    if p.is_file() {
                        if let Ok(rel) = p.strip_prefix(root) {
                            names.insert(crate::alignment::pynum::slash(rel));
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
                            vals[idx] = Some(digest(&r)?);
                        }
                        _ => {
                            let bytes = fs::read(&path)?;
                            let mut h = Sha256::new();
                            h.update(&bytes);
                            vals[idx] = Some(format!("{:x}", h.finalize()));
                        }
                    }
                }
            }
            rows.push(make_row(
                category,
                &name,
                vals[0].as_deref(),
                vals[1].as_deref(),
            ));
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

type ClassRowEntry = (PyJson, PathBuf, PyJson);

fn class_rows(
    cache: &mut AttachCache,
    root: &Path,
    key: &str,
) -> Result<(PathBuf, PyJson, BTreeMap<String, ClassRowEntry>)> {
    let folder = root.join(key);
    let doc = cache.ron(&folder.join("manifest.ron"))?;
    let game = doc
        .get("source_game")
        .and_then(|v| v.as_str())
        .unwrap_or("bf1");
    let common_folder = root.join(format!("common_{game}"));
    let common = cache.ron(&common_folder.join("common.ron"))?;
    let mut classes = BTreeMap::new();
    for (origin, data) in [(&folder, &doc), (&common_folder, &common)] {
        for row in data.get("classes").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            if let Some(n) = row.get("name").and_then(|v| v.as_str()) {
                classes
                    .entry(n.to_ascii_lowercase())
                    .or_insert_with(|| (row.clone(), origin.clone(), data.clone()));
            }
        }
    }
    Ok((folder, doc, classes))
}

fn worlds(doc: &PyJson) -> Vec<(String, &[PyJson])> {
    let mut out = Vec::new();
    let base = doc.get("instances").and_then(|v| v.as_arr()).unwrap_or(&[]);
    out.push(("base".to_string(), base));
    for (i, layer) in doc
        .get("layers")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        let lname = layer.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let insts = layer
            .get("instances")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[]);
        out.push((format!("layer:{i}:{lname}"), insts));
    }
    out
}

pub fn attachment_map(reference: &Path, source: &Path, key: &str) -> PyJson {
    let mut cache = AttachCache::default();
    let mut objects: Vec<PyJson> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    let res: Result<()> = (|| {
        let (rf, rd, rc) = class_rows(&mut cache, reference, key)?;
        let (sf, sd, sc) = class_rows(&mut cache, source, key)?;
        let game = rd
            .get("source_game")
            .and_then(|v| v.as_str())
            .unwrap_or("bf1")
            .to_string();
        let src_game = sd
            .get("source_game")
            .and_then(|v| v.as_str())
            .unwrap_or("bf1");
        if src_game != game {
            bail!("source game differs from reference");
        }
        let loads_ref = cache.load_candidates(reference, key, &rd)?;
        let loads_src = cache.load_candidates(source, key, &sd)?;
        for &(category, consumer) in LOAD_CONSUMERS {
            let dr = digest(&loads_ref[category])?;
            let ds = digest(&loads_src[category])?;
            let mut row = make_row(category, "texture_load_candidates", Some(&dr), Some(&ds));
            set_field(&mut row, "consumer", PyJson::Str(consumer.to_string()));
            objects.push(row);
        }
        let all_names: BTreeSet<String> = rc.keys().chain(sc.keys()).cloned().collect();
        for name in &all_names {
            let ri = rc.get(name);
            let si = sc.get(name);
            let has_door_turret = [ri, si].iter().any(|opt| {
                opt.is_some_and(|(r, _, _)| {
                    is_truthy(r.get("door")) || is_truthy(r.get("turret_rig"))
                })
            });
            if has_door_turret {
                let s1 = cache.class_signature(ri)?;
                let s2 = cache.class_signature(si)?;
                objects.push(make_row(
                    "doors_turrets",
                    name,
                    s1.as_deref(),
                    s2.as_deref(),
                ));
            }
            let has_cp_pad = [ri, si].iter().any(|opt| {
                opt.is_some_and(|(r, _, _)| {
                    r.get("base").and_then(|v| v.as_str()).is_some_and(|b| {
                        let l = b.to_ascii_lowercase();
                        l == "commandpost" || l == "vehiclespawn"
                    })
                })
            });
            if has_cp_pad {
                let s1 = cache.class_signature(ri)?;
                let s2 = cache.class_signature(si)?;
                objects.push(make_row(
                    "command_posts_pads",
                    name,
                    s1.as_deref(),
                    s2.as_deref(),
                ));
            }
        }
        let holo_ref = cache.hologram_dependencies(reference, key, &game)?;
        let holo_src = cache.hologram_dependencies(source, key, &game)?;
        for (a, b) in holo_ref.iter().zip(holo_src.iter()) {
            let mut value = make_row(
                "command_posts_pads",
                &format!("hologram_icon:{}", a.name),
                a.sha256.as_deref(),
                b.sha256.as_deref(),
            );
            set_field(&mut value, "reference_missing", PyJson::Bool(a.missing));
            set_field(&mut value, "source_missing", PyJson::Bool(b.missing));
            set_field(
                &mut value,
                "reference_lookup",
                PyJson::Str(a.source.clone()),
            );
            set_field(&mut value, "source_lookup", PyJson::Str(b.source.clone()));
            objects.push(value);
        }
        let fallen_r = cache.fallen_dependencies(reference, key, &rd)?;
        let fallen_s = cache.fallen_dependencies(source, key, &sd)?;
        objects.push(make_row(
            "doors_turrets",
            "all_authored_wrecks_pads_and_class_inputs",
            Some(&fallen_r),
            Some(&fallen_s),
        ));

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
        let shadow_r = digest(&PyJson::Arr(vec![
            rd.get("lighting").cloned().unwrap_or(PyJson::Null),
            cache.texture_inventory(&reference.join(format!("common_{game}")))?,
        ]))?;
        let shadow_s = digest(&PyJson::Arr(vec![
            sd.get("lighting").cloned().unwrap_or(PyJson::Null),
            cache.texture_inventory(&source.join(format!("common_{game}")))?,
        ]))?;
        objects.push(make_row(
            "shadows",
            "lighting_and_common_shadow_art",
            Some(&shadow_r),
            Some(&shadow_s),
        ));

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
                        .and_then(|v| v.as_str())
                        .is_some_and(|b| veh_bases.contains(&b.to_ascii_lowercase().as_str()))
                })
            });
            if is_veh {
                let s1 = cache.class_signature(ri)?;
                let s2 = cache.class_signature(si)?;
                objects.push(make_row(
                    "vehicles_hulls",
                    &format!("map:{name}"),
                    s1.as_deref(),
                    s2.as_deref(),
                ));
            }
        }

        let mut foliage_digests = Vec::new();
        for (folder, doc, classes) in [(&rf, &rd, &rc), (&sf, &sd, &sc)] {
            let val = match doc.get("foliage") {
                None | Some(PyJson::Null) => PyJson::ObjOrd(Vec::new()),
                Some(v) => v.clone(),
            };
            let terrain = doc
                .get("terrain_glb")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let mut meshes = Vec::new();
            for mesh in val.get("meshes").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                if mesh.get("kind").and_then(|v| v.as_str()) == Some("Model") {
                    if let Some(mname) = mesh
                        .get("name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                    {
                        let gs = cache.geometry_sig(doc, folder, mname)?;
                        meshes.push(PyJson::Arr(vec![
                            PyJson::Str(mname.to_string()),
                            PyJson::Str(gs),
                        ]));
                    }
                }
            }
            let mut path_models = Vec::new();
            for inst in val
                .get("path_props")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
            {
                let cls_val = inst.get("class").cloned().unwrap_or(PyJson::Null);
                let cls_key = inst
                    .get("class")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let cs = cache.class_signature(classes.get(&cls_key))?;
                path_models.push(PyJson::Arr(vec![
                    cls_val,
                    cs.map_or(PyJson::Null, PyJson::Str),
                ]));
            }
            let inst_sha = match val
                .get("instances")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            {
                Some(rel) => {
                    let bytes = fs::read(safe_child(folder, rel)?)?;
                    let mut h = Sha256::new();
                    h.update(&bytes);
                    PyJson::Str(format!("{:x}", h.finalize()))
                }
                None => PyJson::Null,
            };
            let mut attachments = Vec::new();
            for (cname, item) in classes {
                if is_truthy(item.0.get("attach")) {
                    attachments.push(PyJson::Arr(vec![
                        PyJson::Str(cname.clone()),
                        item.0
                            .get("attach")
                            .cloned()
                            .unwrap_or_else(|| PyJson::Arr(Vec::new())),
                    ]));
                }
            }
            let has_leaf = is_truthy(doc.get("leaf"));
            let has_fol = is_truthy(Some(&val));
            let alpha_candidates = if has_leaf || has_fol {
                cache.texture_inventory(folder)?
            } else {
                PyJson::Arr(Vec::new())
            };
            let terrain_shape = match terrain {
                Some(rel) => PyJson::Str(cache.shape(&safe_child(folder, rel)?)?),
                None => PyJson::Null,
            };
            foliage_digests.push(digest(&PyJson::obj_ord([
                ("manifest", val),
                ("instances", inst_sha),
                ("models", PyJson::Arr(meshes)),
                ("path_models", PyJson::Arr(path_models)),
                (
                    "leaf_classes",
                    doc.get("leaf")
                        .cloned()
                        .unwrap_or_else(|| PyJson::Arr(Vec::new())),
                ),
                ("wind", doc.get("wind").cloned().unwrap_or(PyJson::Null)),
                ("attachments", PyJson::Arr(attachments)),
                ("alpha_candidates", alpha_candidates),
                ("terrain", terrain_shape),
                (
                    "terrain_query_size",
                    doc.get("terrain_query_size")
                        .cloned()
                        .unwrap_or(PyJson::Null),
                ),
            ]))?);
        }
        objects.push(make_row(
            "foliage",
            "terrain_anchoring_and_models",
            Some(&foliage_digests[0]),
            Some(&foliage_digests[1]),
        ));

        let (wr_sha, wr_res) = cache.water(&rf, &rd)?;
        let (ws_sha, ws_res) = cache.water(&sf, &sd)?;
        let mut water_row = make_row(
            "water",
            "all_plane_vertices_and_motion_flags",
            wr_sha.as_deref(),
            ws_sha.as_deref(),
        );
        set_field(
            &mut water_row,
            "reference_plane_residual_m",
            wr_res.map_or(PyJson::Null, PyJson::Float),
        );
        set_field(
            &mut water_row,
            "source_plane_residual_m",
            ws_res.map_or(PyJson::Null, PyJson::Float),
        );
        if let (Some(r0), Some(r1)) = (wr_res, ws_res) {
            if r1 > r0 + 1e-6 {
                set_field(
                    &mut water_row,
                    "status",
                    PyJson::Str("offender".to_string()),
                );
                set_field(
                    &mut water_row,
                    "evidence",
                    PyJson::Str("water_vertex_above_reference_plane_residual".to_string()),
                );
            }
        }
        objects.push(water_row);

        for (doc, classes, label) in [(&rd, &rc, "reference"), (&sd, &sc, "source")] {
            let mut count_order: Vec<(String, i64)> = Vec::new();
            let mut records = Vec::new();
            let mut total: i64 = 0;
            for (layer, instances) in worlds(doc) {
                for (index, inst) in instances.iter().enumerate() {
                    let cls_key = inst
                        .get("class")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let row = classes.get(&cls_key).map(|x| &x.0);
                    let has_art = row.is_some_and(|r| is_truthy(r.get("geometry")));
                    let has_coll = row.is_some_and(|r| is_truthy(r.get("collision")));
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
                    records.push(PyJson::Arr(vec![
                        PyJson::Str(layer.clone()),
                        PyJson::Int(index as i64),
                        inst.get("name").cloned().unwrap_or(PyJson::Null),
                        inst.get("class").cloned().unwrap_or(PyJson::Null),
                        PyJson::Str(presence),
                    ]));
                }
            }
            let counts_json = PyJson::ObjOrd(
                count_order
                    .into_iter()
                    .map(|(k, v)| (k, PyJson::Int(v)))
                    .collect(),
            );
            let inv_sha = digest(&PyJson::Arr(records))?;
            objects.push(PyJson::obj_ord([
                (
                    "category",
                    PyJson::Str("art_collision_presence".to_string()),
                ),
                ("name", PyJson::Str(label.to_string())),
                ("status", PyJson::Str("pass".to_string())),
                (
                    "evidence",
                    PyJson::Str("enumerated_for_placed_surface_gate".to_string()),
                ),
                ("placements", PyJson::Int(total)),
                ("counts", counts_json),
                ("inventory_sha256", PyJson::Str(inv_sha)),
                (
                    "note",
                    PyJson::Str(
                        "Collision lists alone do not determine physical presence; the surface gate resolves geometry and primitives."
                            .to_string(),
                    ),
                ),
            ]));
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
            if row.get("category").and_then(|v| v.as_str()) == Some(cat) {
                n_items += 1;
                let st = row
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unmeasured");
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
        categories_entries.push((
            cat.to_string(),
            PyJson::obj_ord([
                ("items", PyJson::Int(n_items)),
                (
                    "counts",
                    PyJson::ObjOrd(
                        count_order
                            .into_iter()
                            .map(|(k, v)| (k, PyJson::Int(v)))
                            .collect(),
                    ),
                ),
                ("status", PyJson::Str(cat_status.to_string())),
            ]),
        ));
    }
    let status = if objects
        .iter()
        .any(|r| r.get("status").and_then(|v| v.as_str()) == Some("offender"))
    {
        "offender"
    } else if !errors.is_empty()
        || objects
            .iter()
            .any(|r| r.get("status").and_then(|v| v.as_str()) == Some("unmeasured"))
    {
        "unmeasured"
    } else {
        "pass"
    };
    PyJson::obj_ord([
        ("method", PyJson::Str(METHOD.to_string())),
        ("complete", PyJson::Bool(status != "unmeasured")),
        ("status", PyJson::Str(status.to_string())),
        ("categories", PyJson::ObjOrd(categories_entries)),
        ("objects", PyJson::Arr(objects)),
        (
            "errors",
            PyJson::Arr(errors.into_iter().map(PyJson::Str).collect()),
        ),
        (
            "baseline",
            PyJson::Str(
                "Exact identity proves zero increase over PS2 at every pose. Absolute animated PS2 residuals and original-game captures are not measured here."
                    .to_string(),
            ),
        ),
    ])
}

fn is_truthy(v: Option<&PyJson>) -> bool {
    match v {
        None | Some(PyJson::Null) => false,
        Some(PyJson::Bool(b)) => *b,
        Some(PyJson::Int(i)) => *i != 0,
        Some(PyJson::BigInt(s)) => s != "0",
        Some(PyJson::Float(f)) => *f != 0.0,
        Some(PyJson::Str(s)) => !s.is_empty(),
        Some(PyJson::Arr(a)) => !a.is_empty(),
        Some(PyJson::Obj(m)) => !m.is_empty(),
        Some(PyJson::ObjOrd(m)) => !m.is_empty(),
    }
}

pub use crate::alignment::attachment_validate::{attachment_problems, run};
