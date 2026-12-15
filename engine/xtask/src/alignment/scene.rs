//! Placed scene model, camera visibility, and two-level scene render-surface
//! BVH (ported from scripts/render_collision_check.py Scene and
//! scripts/render_scene_surface.py).

use crate::alignment::class_inputs::ClassInputs;
use crate::alignment::fingerprint::{digest, glb_geometry, read_ron, safe_child, GlbDoc};
use crate::alignment::model_deps::{model_descriptor, DrawSceneCache, DrawSceneContext};
use crate::alignment::query_frame::Transform3;
use crate::alignment::surface::{
    bounds, primitive_distance, primitive_patches, primitive_samples, surface_samples,
    triangle_patch, Patch, Surface, Tri3, Vec3,
};
use crate::version::py_json::PyJson;
use crate::version::terrain_play::in_polygon;
use anyhow::{bail, Result};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) type SurfaceKey = (String, i64, u64);

pub(crate) fn file_key(path: &Path) -> Result<SurfaceKey> {
    let meta = fs::metadata(path)?;
    let mtime_ns = crate::alignment::pynum::mtime_ns(&meta);
    Ok((path.to_string_lossy().into_owned(), mtime_ns, meta.len()))
}

fn surface_cache() -> &'static Mutex<HashMap<SurfaceKey, Arc<Surface>>> {
    static CACHE: OnceLock<Mutex<HashMap<SurfaceKey, Arc<Surface>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Test hook like Python surface.cache_clear(): fixtures rewrite files within one mtime tick.
#[cfg(test)]
pub fn clear_surface_cache() {
    surface_cache().lock().unwrap().clear();
}

pub fn load_surface(path: &Path) -> Result<Arc<Surface>> {
    let key = file_key(path)?;
    if let Some(hit) = surface_cache().lock().unwrap().get(&key).cloned() {
        return Ok(hit);
    }
    let (verts, idx) = glb_geometry(path)?;
    let surf = Arc::new(Surface::new(&verts, &idx)?);
    let mut guard = surface_cache().lock().unwrap();
    if guard.len() > 512 {
        guard.clear();
    }
    guard.insert(key, Arc::clone(&surf));
    Ok(surf)
}

pub fn load_surface_union(paths: &[PathBuf]) -> Result<Arc<Surface>> {
    if paths.len() == 1 {
        return load_surface(&paths[0]);
    }
    let mut verts = Vec::new();
    for p in paths {
        let s = load_surface(p)?;
        for tri in &s.triangles {
            verts.push(tri[0]);
            verts.push(tri[1]);
            verts.push(tri[2]);
        }
    }
    let idx: Vec<u32> = (0..verts.len() as u32).collect();
    Ok(Arc::new(Surface::new(&verts, &idx)?))
}

pub fn surface_from_triangles(triangles: &[Tri3]) -> Result<Option<Arc<Surface>>> {
    if triangles.is_empty() {
        return Ok(None);
    }
    let mut verts = Vec::with_capacity(triangles.len() * 3);
    for tri in triangles {
        verts.push(tri[0]);
        verts.push(tri[1]);
        verts.push(tri[2]);
    }
    let idx: Vec<u32> = (0..verts.len() as u32).collect();
    Ok(Some(Arc::new(Surface::new(&verts, &idx)?)))
}

pub fn parse_transform(val: &PyJson) -> Result<Transform3> {
    let rot_arr = val
        .get("rotation")
        .and_then(|v| v.as_arr())
        .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
    let tr_arr = val
        .get("translation")
        .and_then(|v| v.as_arr())
        .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
    if rot_arr.len() != 3 || tr_arr.len() != 3 {
        bail!("invalid collision/placement transform");
    }
    let mut rotation = [[0.0_f64; 3]; 3];
    for c in 0..3 {
        let col = rot_arr[c]
            .as_arr()
            .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
        if col.len() != 3 {
            bail!("invalid collision/placement transform");
        }
        for r in 0..3 {
            let v = col[r]
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
            if !v.is_finite() {
                bail!("nonfinite collision/placement transform");
            }
            rotation[c][r] = v;
        }
    }
    let mut translation = [0.0_f64; 3];
    for i in 0..3 {
        let v = tr_arr[i]
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("invalid collision/placement transform"))?;
        if !v.is_finite() {
            bail!("nonfinite collision/placement transform");
        }
        translation[i] = v;
    }
    Ok(Transform3 {
        rotation,
        translation,
    })
}

pub fn merge_named(
    primary: &[PyJson],
    secondary: &[PyJson],
    key: &str,
) -> BTreeMap<String, PyJson> {
    let mut result = BTreeMap::new();
    for row in primary.iter().chain(secondary.iter()) {
        if let Some(k) = row.get(key).and_then(|v| v.as_str()) {
            result
                .entry(k.to_ascii_lowercase())
                .or_insert_with(|| row.clone());
        }
    }
    result
}

pub type InstanceId = (usize, usize);

/// An instance with no class key. Python raised KeyError for this case,
/// which the contact group skips; every other resolve error fails.
#[derive(Debug)]
pub struct MissingClass;

impl std::fmt::Display for MissingClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("missing instance class")
    }
}

impl std::error::Error for MissingClass {}

#[derive(Clone)]
pub struct Scene {
    pub assets: PathBuf,
    pub reference_art: bool,
    pub folder: PathBuf,
    pub doc: PyJson,
    pub classes: BTreeMap<String, PyJson>,
    pub geometries: BTreeMap<String, PyJson>,
    pub models: HashMap<String, PathBuf>,
    pub exact_models: HashMap<String, PathBuf>,
    pub collisions: HashMap<String, (PathBuf, PyJson)>,
    pub instances: Vec<(InstanceId, PyJson)>,
    pub instance_index: HashMap<InstanceId, usize>,
    pub layer_names: Vec<String>,
    pub boundary: Vec<Vec<(f64, f64)>>,
    pub raw_class_inputs: Option<ClassInputs>,
    pub draw_cache: DrawSceneCache,
    pub collision_identity_cache: HashMap<String, Option<String>>,
    pub world_gpu_bounds_cache: HashMap<(String, Vec<String>, Vec<String>), PyJson>,
    pub contact_group_cache: HashMap<String, PyJson>,
}

impl Scene {
    pub fn load(assets: &Path, key: &str, reference_art: bool) -> Result<Self> {
        let folder = assets.join(key);
        let doc = read_ron(&folder.join("manifest.ron"))?;
        let game = doc
            .get("source_game")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing source_game"))?;
        let common_folder = assets.join(format!("common_{game}"));
        let common = read_ron(&common_folder.join("common.ron"))?;

        let classes = merge_named(
            doc.get("classes").and_then(|v| v.as_arr()).unwrap_or(&[]),
            common
                .get("classes")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[]),
            "name",
        );
        let geometries = merge_named(
            doc.get("geometries")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[]),
            common
                .get("geometries")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[]),
            "name",
        );

        let mut models = HashMap::new();
        for dir in [common_folder.join("models"), folder.join("models")] {
            if dir.is_dir() {
                let mut entries: Vec<PathBuf> = fs::read_dir(&dir)?
                    .filter_map(|e| e.ok().map(|x| x.path()))
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("glb"))
                    .collect();
                entries.sort();
                for p in entries {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        models.insert(stem.to_ascii_lowercase(), p);
                    }
                }
            }
        }
        let mut exact_models = HashMap::new();
        for (dir, source_doc) in [(&common_folder, &common), (&folder, &doc)] {
            for nv in source_doc
                .get("models")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
            {
                if let Some(name) = nv.as_str() {
                    exact_models.insert(
                        name.to_string(),
                        dir.join("models").join(format!("{name}.glb")),
                    );
                }
            }
        }

        let mut collisions = HashMap::new();
        for (f, d) in [(&folder, &doc), (&common_folder, &common)] {
            for row in d.get("collision").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                if let Some(g) = row.get("geometry").and_then(|v| v.as_str()) {
                    collisions
                        .entry(g.to_ascii_lowercase())
                        .or_insert_with(|| (f.clone(), row.clone()));
                }
            }
        }

        let mut instances = Vec::new();
        let mut instance_index = HashMap::new();
        let mut layer_names = Vec::new();
        layer_names.push("base".to_string());
        for (idx, inst) in doc
            .get("instances")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .enumerate()
        {
            let id = (0usize, idx);
            instance_index.insert(id, instances.len());
            instances.push((id, inst.clone()));
        }
        for (li, layer) in doc
            .get("layers")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .enumerate()
        {
            let ordinal = li + 1;
            let lname = layer
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            layer_names.push(lname);
            for (idx, inst) in layer
                .get("instances")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let id = (ordinal, idx);
                instance_index.insert(id, instances.len());
                instances.push((id, inst.clone()));
            }
        }

        let mut boundary = Vec::new();
        for path in doc.get("paths").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            let pname = path.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if !pname.to_ascii_lowercase().starts_with("boundary") {
                continue;
            }
            let nodes = path.get("nodes").and_then(|v| v.as_arr()).unwrap_or(&[]);
            if nodes.len() < 3 {
                continue;
            }
            let mut poly = Vec::with_capacity(nodes.len());
            for node in nodes {
                if let Some(pair) = node.as_arr() {
                    if let Some(p) = pair.first().and_then(|v| v.as_arr()) {
                        if p.len() >= 3 {
                            if let (Some(x), Some(z)) = (p[0].as_f64(), p[2].as_f64()) {
                                poly.push((x, z));
                            }
                        }
                    }
                }
            }
            if poly.len() >= 3 {
                boundary.push(poly);
            }
        }

        Ok(Self {
            assets: assets.to_path_buf(),
            reference_art,
            folder,
            doc,
            classes,
            geometries,
            models,
            exact_models,
            collisions,
            instances,
            instance_index,
            layer_names,
            boundary,
            raw_class_inputs: None,
            draw_cache: DrawSceneCache::default(),
            collision_identity_cache: HashMap::new(),
            world_gpu_bounds_cache: HashMap::new(),
            contact_group_cache: HashMap::new(),
        })
    }

    pub fn get_instance(&self, id: InstanceId) -> Option<&PyJson> {
        self.instance_index.get(&id).map(|&i| &self.instances[i].1)
    }

    pub fn set_instance(&mut self, id: InstanceId, inst: PyJson) {
        if let Some(&idx) = self.instance_index.get(&id) {
            self.instances[idx].1 = inst;
        } else {
            self.instance_index.insert(id, self.instances.len());
            self.instances.push((id, inst));
        }
    }

    pub fn resolve_class(&self, inst: &PyJson) -> Result<&PyJson> {
        let cname = inst
            .get("class")
            .ok_or_else(|| anyhow::Error::new(MissingClass))?
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("instance class is not a string"))?;
        let mut cls = self.classes.get(&cname.to_ascii_lowercase());
        if let Some(c) = cls {
            let bz = c
                .get("build_zone")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let game = self
                .doc
                .get("source_game")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let base = c
                .get("base")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(bzn) = bz {
                if game == "bf2" && base != "armedbuilding" && base != "armedbuildingdynamic" {
                    cls = self.classes.get(&bzn.to_ascii_lowercase());
                }
            }
        }
        cls.ok_or_else(|| anyhow::anyhow!("unresolved placed class {cname}"))
    }

    pub fn collision_policy(&self, inst: &PyJson) -> Result<PyJson> {
        let cls = self.resolve_class(inst)?;
        let base = cls
            .get("base")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let door = match cls.get("door").filter(|v| !matches!(v, PyJson::Null)) {
            None => PyJson::Null,
            Some(d) => {
                let triggers: Vec<PyJson> = d
                    .get("triggers")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[])
                    .iter()
                    .map(|val| {
                        PyJson::obj_ord([
                            (
                                "position",
                                val.get("position").cloned().unwrap_or(PyJson::Null),
                            ),
                            ("radius", val.get("radius").cloned().unwrap_or(PyJson::Null)),
                        ])
                    })
                    .collect();
                let prims: Vec<PyJson> = d
                    .get("prims")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[])
                    .iter()
                    .map(|val| {
                        let pn = val
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        PyJson::obj_ord([
                            ("name", PyJson::Str(pn)),
                            ("motion", val.get("motion").cloned().unwrap_or(PyJson::Null)),
                        ])
                    })
                    .collect();
                PyJson::obj_ord([
                    ("frames", d.get("frames").cloned().unwrap_or(PyJson::Null)),
                    ("triggers", PyJson::Arr(triggers)),
                    ("prims", PyJson::Arr(prims)),
                ])
            }
        };
        let rig = cls.get("turret_rig").filter(|v| !matches!(v, PyJson::Null));
        let armed_nodes = match rig {
            Some(r) if base == "armedbuilding" => {
                let nodes: Vec<PyJson> = r
                    .get("nodes")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[])
                    .iter()
                    .map(|node| {
                        let nn = node
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        PyJson::obj_ord([
                            ("name", PyJson::Str(nn)),
                            (
                                "parent",
                                node.get("parent").cloned().unwrap_or(PyJson::Null),
                            ),
                            ("bind", node.get("bind").cloned().unwrap_or(PyJson::Null)),
                        ])
                    })
                    .collect();
                PyJson::Arr(nodes)
            }
            _ => PyJson::Null,
        };
        let coll: Vec<PyJson> = cls
            .get("collision")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .filter_map(|pair| {
                let arr = pair.as_arr()?;
                if arr.len() < 2 {
                    return None;
                }
                let l = arr[0].as_str().unwrap_or("").to_string();
                let b = arr[1].as_str().unwrap_or("").to_string();
                Some(PyJson::Arr(vec![PyJson::Str(l), PyJson::Str(b)]))
            })
            .collect();
        Ok(PyJson::obj_ord([
            ("base", PyJson::Str(base)),
            ("collision", PyJson::Arr(coll)),
            ("door", door),
            ("armed_nodes", armed_nodes),
        ]))
    }

    pub fn resolve(&self, inst: &PyJson) -> Result<(Option<String>, Option<PathBuf>)> {
        let cls = self.resolve_class(inst)?;
        let Some(geom) = cls
            .get("geometry")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            return Ok((None, None));
        };
        let geometry = geom.to_ascii_lowercase();
        let model = self
            .geometries
            .get(&geometry)
            .and_then(|g| g.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or(&geometry)
            .to_ascii_lowercase();
        Ok((Some(geometry), self.models.get(&model).cloned()))
    }

    pub fn class_inputs(&mut self) -> Result<&ClassInputs> {
        if self.raw_class_inputs.is_none() {
            let game = self
                .doc
                .get("source_game")
                .and_then(|v| v.as_str())
                .unwrap_or("bf1");
            self.raw_class_inputs = Some(ClassInputs::load(&self.assets, &self.folder, game)?);
        }
        Ok(self.raw_class_inputs.as_ref().unwrap())
    }

    pub fn borrow_lifetime(&mut self, inst: &PyJson) -> PyJson {
        let res: Result<PyJson> = (|| {
            let cls = self.resolve_class(inst)?.clone();
            if cls.get("door").is_some_and(json_truthy)
                || cls.get("turret_rig").is_some_and(json_truthy)
            {
                return Ok(PyJson::obj_ord([
                    ("eligible", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str("placed model has a moving door or rig".to_string()),
                    ),
                ]));
            }
            let c1 = inst
                .get("class")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let c2 = cls
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            self.class_inputs()?.static_lifetime(&[&c1, &c2])
        })();
        match res {
            Ok(v) => v,
            Err(e) => PyJson::obj_ord([
                ("eligible", PyJson::Bool(false)),
                ("reason", PyJson::Str(e.to_string())),
            ]),
        }
    }

    pub fn in_play(&self, point: Vec3) -> bool {
        self.boundary.is_empty()
            || self
                .boundary
                .iter()
                .any(|poly| in_polygon(poly, point[0], point[2]))
    }

    pub fn render_states(
        &self,
        geometry: &str,
        instance: Option<&PyJson>,
    ) -> BTreeMap<String, Vec<Option<PathBuf>>> {
        let g = self.geometries.get(geometry);
        let model = g
            .and_then(|x| x.get("model"))
            .and_then(|v| v.as_str())
            .unwrap_or(geometry)
            .to_ascii_lowercase();
        let lowd = g
            .and_then(|x| x.get("lods"))
            .and_then(|v| v.as_arr())
            .and_then(|arr| {
                arr.iter().find_map(|item| {
                    let pair = item.as_arr()?;
                    let tier = pair.first()?.as_str()?;
                    let name = pair.get(1)?.as_str()?;
                    if tier.eq_ignore_ascii_case("lowd") {
                        Some(name.to_ascii_lowercase())
                    } else {
                        None
                    }
                })
            })
            .unwrap_or_else(|| model.clone());
        let mut states = BTreeMap::new();
        states.insert("model".to_string(), vec![self.models.get(&model).cloned()]);
        states.insert("lowd".to_string(), vec![self.models.get(&lowd).cloned()]);

        let far_g = if let Some(inst) = instance {
            let raw_cls = inst
                .get("class")
                .and_then(|v| v.as_str())
                .and_then(|c| self.classes.get(&c.to_ascii_lowercase()));
            let raw_geom = raw_cls
                .and_then(|c| c.get("geometry"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            self.geometries.get(&raw_geom)
        } else {
            g
        };
        let far_name = far_g.and_then(|x| x.get("far")).and_then(|v| v.as_str());
        let far = far_name.and_then(|n| self.exact_models.get(n).cloned());
        let near_range = self
            .doc
            .get("lighting")
            .and_then(|l| l.get("near_scene_range"))
            .is_some_and(|v| !matches!(v, PyJson::Null));
        if let Some(far_path) = far {
            if near_range {
                states.insert(
                    "model_with_far".to_string(),
                    vec![self.models.get(&model).cloned(), Some(far_path)],
                );
            }
        }
        states
    }

    pub fn lod_switch(&self, inst: &PyJson, geometry: &str) -> Result<Option<String>> {
        let states = self.render_states(geometry, Some(inst));
        let primary = &states["model"];
        if states.values().all(|paths| paths == primary) {
            return Ok(None);
        }
        let Some(path) = primary.first().and_then(|p| p.as_ref()) else {
            bail!("LOD switch model missing");
        };
        let glb = GlbDoc::read(path)?;
        let mut sphere = None;
        for mesh in glb
            .doc
            .get("meshes")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            if let Some(s) = mesh
                .get("extras")
                .and_then(|e| e.get("sphere"))
                .filter(|v| !matches!(v, PyJson::Null))
            {
                sphere = Some(s.clone());
                break;
            }
        }
        let sphere_val = match sphere {
            Some(s) => s,
            None => {
                let (verts, _) = glb_geometry(path)?;
                let b = bounds(&verts);
                PyJson::Arr(vec![
                    PyJson::Arr(b.into_iter().map(PyJson::Float).collect()),
                    PyJson::Str("runtime bounds fallback".to_string()),
                ])
            }
        };
        let cls = inst
            .get("class")
            .and_then(|v| v.as_str())
            .and_then(|c| self.classes.get(&c.to_ascii_lowercase()));
        let lighting = self
            .doc
            .get("lighting")
            .filter(|v| !matches!(v, PyJson::Null));
        let sig = digest(&PyJson::obj_ord([
            ("sphere", sphere_val),
            (
                "near",
                lighting
                    .and_then(|l| l.get("near_scene_range"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            (
                "far",
                lighting
                    .and_then(|l| l.get("far_scene_range"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            (
                "attach",
                cls.and_then(|c| c.get("attach"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            (
                "hardpoints",
                cls.and_then(|c| c.get("hardpoints"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
        ]))?;
        Ok(Some(sig))
    }

    pub fn collision_identity(&mut self, geometry: &str) -> Result<Option<String>> {
        if let Some(hit) = self.collision_identity_cache.get(geometry) {
            return Ok(hit.clone());
        }
        let Some((folder, collision)) = self.collisions.get(geometry).cloned() else {
            self.collision_identity_cache
                .insert(geometry.to_string(), None);
            return Ok(None);
        };
        let mesh = match collision
            .get("glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(rel) => {
                let (verts, idx) = glb_geometry(&safe_child(&folder, rel)?)?;
                PyJson::Arr(vec![
                    PyJson::Arr(
                        verts
                            .into_iter()
                            .map(|p| {
                                PyJson::Arr(vec![
                                    PyJson::Float(p[0]),
                                    PyJson::Float(p[1]),
                                    PyJson::Float(p[2]),
                                ])
                            })
                            .collect(),
                    ),
                    PyJson::Arr(idx.into_iter().map(|i| PyJson::Int(i64::from(i))).collect()),
                ])
            }
            None => PyJson::Null,
        };
        let shape = PyJson::obj_ord([
            (
                "prims",
                collision
                    .get("prims")
                    .cloned()
                    .unwrap_or_else(|| PyJson::Arr(Vec::new())),
            ),
            ("mesh", mesh),
        ]);
        let sha = digest(&shape)?;
        self.collision_identity_cache
            .insert(geometry.to_string(), Some(sha.clone()));
        Ok(Some(sha))
    }

    pub fn collision_distance(&self, geometry: &str, point: Vec3) -> Result<f64> {
        let (folder, collision) = self
            .collisions
            .get(geometry)
            .ok_or_else(|| anyhow::anyhow!("missing collision geometry {geometry}"))?;
        let mut best = f64::INFINITY;
        let mut any = false;
        for prim in collision
            .get("prims")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            let d = primitive_distance(point, prim)?;
            if d < best {
                best = d;
            }
            any = true;
        }
        if let Some(rel) = collision
            .get("glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            let s = load_surface(&safe_child(folder, rel)?)?;
            let d = s.distance(point);
            if d < best {
                best = d;
            }
            any = true;
        }
        if !any {
            bail!("empty collision surface");
        }
        Ok(best)
    }

    pub fn collision_samples(&self, geometry: &str, count: usize) -> Result<(Vec<Vec3>, usize)> {
        let Some((folder, collision)) = self.collisions.get(geometry) else {
            return Ok((Vec::new(), 0));
        };
        let mut points = Vec::new();
        let mut triangles = 0usize;
        if let Some(rel) = collision
            .get("glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            let s = load_surface(&safe_child(folder, rel)?)?;
            points.extend(surface_samples(&s, count)?);
            triangles = s.triangles.len();
        }
        for prim in collision
            .get("prims")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            points.extend(primitive_samples(prim)?);
        }
        Ok((points, triangles))
    }

    pub fn collision_patches(&self, geometry: &str) -> Result<Vec<Patch>> {
        let (folder, collision) = self
            .collisions
            .get(geometry)
            .ok_or_else(|| anyhow::anyhow!("missing collision geometry {geometry}"))?;
        let mut patches = Vec::new();
        if let Some(rel) = collision
            .get("glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            let s = load_surface(&safe_child(folder, rel)?)?;
            for (i, &tri) in s.triangles.iter().enumerate() {
                patches.push(triangle_patch(
                    tri,
                    vec![
                        PyJson::Str("collision_triangle".to_string()),
                        PyJson::Int(i as i64),
                    ],
                ));
            }
        }
        for (i, prim) in collision
            .get("prims")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .enumerate()
        {
            patches.extend(primitive_patches(prim, i)?);
        }
        Ok(patches)
    }
}

impl DrawSceneContext for Scene {
    fn assets(&self) -> &Path {
        &self.assets
    }
    fn folder(&self) -> &Path {
        &self.folder
    }
    fn doc(&self) -> &PyJson {
        &self.doc
    }
    fn reference_art(&self) -> bool {
        self.reference_art
    }
    fn draw_cache_mut(&mut self) -> &mut DrawSceneCache {
        &mut self.draw_cache
    }
    fn world_instance_consumers(&self, expected: &Path) -> Vec<PyJson> {
        let mut consumers = Vec::new();
        for &(id, ref inst) in &self.instances {
            let Ok((Some(geom), _)) = self.resolve(inst) else {
                continue;
            };
            let states = self.render_states(&geom, Some(inst));
            let matched = states.values().flatten().flatten().any(|p| {
                fs::canonicalize(p)
                    .map(|cp| cp == expected)
                    .unwrap_or(false)
            });
            if matched {
                consumers.push(PyJson::Arr(vec![
                    PyJson::Int(id.0 as i64),
                    PyJson::Int(id.1 as i64),
                ]));
            }
        }
        consumers
    }
}

pub fn opacity_signature(path: &Path, scene: &mut Scene) -> Result<Option<String>> {
    let desc = model_descriptor(path, scene)?;
    Ok(desc
        .get("opacity_signature")
        .and_then(|v| v.as_str())
        .map(str::to_string))
}

pub(crate) fn json_truthy(v: &PyJson) -> bool {
    match v {
        PyJson::Null => false,
        PyJson::Bool(b) => *b,
        PyJson::Int(i) => *i != 0,
        PyJson::BigInt(s) => s != "0",
        PyJson::Float(f) => *f != 0.0,
        PyJson::Str(s) => !s.is_empty(),
        PyJson::Arr(a) => !a.is_empty(),
        PyJson::Obj(m) => !m.is_empty(),
        PyJson::ObjOrd(m) => !m.is_empty(),
    }
}

pub use crate::alignment::scene_surface::{
    camera_descriptor, camera_problems, camera_visibility_certificate, camera_visibility_identical,
    scene_certificates, SceneSurface,
};
