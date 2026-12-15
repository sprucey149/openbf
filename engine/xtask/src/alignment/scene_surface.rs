//! Camera visibility descriptors and two-level scene render-surface BVH
//! (split from scene.rs; port of scripts/render_scene_surface.py).

use crate::alignment::fingerprint::{digest, glb_geometry, GlbDoc};
use crate::alignment::gpu_identity::{placed_certificate, scene_bounds};
use crate::alignment::model_deps::model_descriptor;
use crate::alignment::scene::{
    file_key, json_truthy, load_surface_union, parse_transform, InstanceId, Scene, SurfaceKey,
};
use crate::alignment::surface::{
    art_certificate, bounds, box_distance2, placed, union_bound_over, v_dot, Aabb, ConvexTarget,
    Surface, Tri3, Vec3,
};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

// ---- Camera visibility (render_scene_surface.py) ----

type CameraMeshEntry = (Aabb, String, bool);

fn camera_mesh_cache() -> &'static Mutex<HashMap<SurfaceKey, CameraMeshEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<SurfaceKey, CameraMeshEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn camera_mesh(path: &Path) -> Result<(Aabb, String, bool)> {
    let key = file_key(path)?;
    if let Some(hit) = camera_mesh_cache().lock().unwrap().get(&key).cloned() {
        return Ok(hit);
    }
    let (positions, indices) = glb_geometry(path)?;
    let glb = GlbDoc::read(path)?;
    let accessors = glb
        .doc
        .get("accessors")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[]);
    let mut ranges = Vec::new();
    let mut flags = Vec::new();
    for mesh in glb
        .doc
        .get("meshes")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        let extras = mesh.get("extras").filter(|v| !matches!(v, PyJson::Null));
        let flag = match extras.and_then(|e| e.get("contact_surface")) {
            None => false,
            Some(PyJson::Bool(b)) => *b,
            _ => bail!("contact_surface draw policy is not a bool"),
        };
        flags.push(flag);
        for part in mesh
            .get("primitives")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            let pos_i =
                part.get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| anyhow::anyhow!("missing POSITION"))? as usize;
            let pc = accessors[pos_i]
                .get("count")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let ic = part.get("indices").and_then(|v| v.as_i64()).map(|i| {
                accessors[i as usize]
                    .get("count")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
            });
            ranges.push(PyJson::Arr(vec![
                PyJson::Int(pc),
                ic.map_or(PyJson::Null, PyJson::Int),
            ]));
        }
    }
    let pos_json = PyJson::Arr(
        positions
            .iter()
            .map(|p| {
                PyJson::Arr(vec![
                    PyJson::Float(p[0]),
                    PyJson::Float(p[1]),
                    PyJson::Float(p[2]),
                ])
            })
            .collect(),
    );
    let idx_json = PyJson::Arr(indices.iter().map(|&i| PyJson::Int(i64::from(i))).collect());
    let flags_json = PyJson::Arr(flags.iter().map(|&b| PyJson::Bool(b)).collect());
    let sig = digest(&PyJson::Arr(vec![
        pos_json,
        idx_json,
        PyJson::Arr(ranges),
        flags_json,
    ]))?;
    let val = (bounds(&positions), sig, flags.iter().any(|&f| f));
    camera_mesh_cache().lock().unwrap().insert(key, val.clone());
    Ok(val)
}

pub fn camera_descriptor(scene: &Scene, instance: &PyJson) -> Result<PyJson> {
    let (_, path) = scene.resolve(instance)?;
    let Some(path) = path else {
        bail!("camera blocker primary model missing");
    };
    let (box_, sig, contact) = camera_mesh(&path)?;
    let tr = parse_transform(instance)?;
    let r = tr.rotation;
    let footprint = ((box_[3] - box_[0]) * v_dot(r[0], r[0]).sqrt())
        .max((box_[5] - box_[2]) * v_dot(r[2], r[2]).sqrt());
    let can_fade = !contact && footprint <= 4.0 + 1e-6 * 1.0_f64.max(footprint);
    Ok(PyJson::obj_ord([
        ("can_fade", PyJson::Bool(can_fade)),
        ("footprint_m", PyJson::Float(footprint)),
        ("geometry_sha256", PyJson::Str(sig)),
        ("contact_surface", PyJson::Bool(contact)),
    ]))
}

pub fn camera_visibility_certificate(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
) -> Result<PyJson> {
    let a = camera_descriptor(
        reference,
        reference
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?,
    )?;
    let b = camera_descriptor(
        source,
        source
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing source instance"))?,
    )?;
    let a_fade = a.get("can_fade").and_then(|v| v.as_bool()).unwrap_or(true);
    let b_fade = b.get("can_fade").and_then(|v| v.as_bool()).unwrap_or(true);
    let superset = !b_fade;
    let identical = a_fade == b_fade && a.get("geometry_sha256") == b.get("geometry_sha256");
    let passed = superset || identical;
    let method = if superset {
        "source_visibility_superset"
    } else if identical {
        "identical_camera_fade"
    } else {
        "unproved_camera_fade"
    };
    Ok(PyJson::obj_ord([
        (
            "status",
            PyJson::Str(if passed { "pass" } else { "unmeasured" }.to_string()),
        ),
        ("complete", PyJson::Bool(passed)),
        ("reference", a),
        ("source", b),
        ("method", PyJson::Str(method.to_string())),
    ]))
}

pub fn camera_visibility_identical(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
) -> Result<bool> {
    Ok(camera_visibility_certificate(reference, source, identity)?
        .get("status")
        .and_then(|v| v.as_str())
        == Some("pass"))
}

pub fn camera_problems(receipt: &PyJson) -> Vec<String> {
    if !matches!(receipt, PyJson::Obj(_) | PyJson::ObjOrd(_))
        || receipt.get("status").and_then(|v| v.as_str()) != Some("pass")
        || receipt.get("complete").and_then(|v| v.as_bool()) != Some(true)
    {
        return vec!["missing camera visibility certificate".to_string()];
    }
    for key in ["reference", "source"] {
        let Some(row) = receipt
            .get(key)
            .filter(|v| matches!(v, PyJson::Obj(_) | PyJson::ObjOrd(_)))
        else {
            return vec!["invalid camera visibility descriptor".to_string()];
        };
        let cf = row.get("can_fade").and_then(|v| v.as_bool());
        let cs = row.get("contact_surface").and_then(|v| v.as_bool());
        let fp = row.get("footprint_m").and_then(|v| v.as_f64());
        let sha = row.get("geometry_sha256").and_then(|v| v.as_str());
        let (Some(cf), Some(cs), Some(fp), Some(sha)) = (cf, cs, fp, sha) else {
            return vec!["invalid camera visibility descriptor".to_string()];
        };
        if !fp.is_finite() || fp < 0.0 || sha.len() != 64 {
            return vec!["invalid camera visibility descriptor".to_string()];
        }
        let expected = !cs && fp <= 4.0 + 1e-6 * 1.0_f64.max(fp);
        if cf != expected {
            return vec!["camera fade policy does not match descriptor".to_string()];
        }
    }
    let a = receipt.get("reference").unwrap();
    let b = receipt.get("source").unwrap();
    let method = receipt.get("method").and_then(|v| v.as_str());
    let a_fade = a.get("can_fade").unwrap().as_bool().unwrap();
    let b_fade = b.get("can_fade").unwrap().as_bool().unwrap();
    if method == Some("source_visibility_superset") && !b_fade {
        return Vec::new();
    }
    if method == Some("identical_camera_fade")
        && a_fade
        && b_fade
        && a.get("geometry_sha256") == b.get("geometry_sha256")
    {
        return Vec::new();
    }
    vec!["unproved one-sided camera visibility".to_string()]
}

// ---- Placed surfaces & SceneSurface two-level BVH ----

pub fn object_surface(paths: &[PathBuf], instance: &PyJson) -> Result<Arc<Surface>> {
    let local = load_surface_union(paths)?;
    let tr = parse_transform(instance)?;
    let mut verts = Vec::with_capacity(local.triangles.len() * 3);
    for tri in &local.triangles {
        verts.push(placed(tri[0], &tr));
        verts.push(placed(tri[1], &tr));
        verts.push(placed(tri[2], &tr));
    }
    let idx: Vec<u32> = (0..verts.len() as u32).collect();
    Ok(Arc::new(Surface::new(&verts, &idx)?))
}

#[derive(Clone)]
pub struct SceneEntry {
    pub paths: Vec<PathBuf>,
    pub instance: PyJson,
    pub world_box: Aabb,
}

enum SceneNode {
    Leaf(Aabb, Vec<usize>),
    Branch(Aabb, usize, usize),
}

impl SceneNode {
    fn aabb(&self) -> &Aabb {
        match self {
            SceneNode::Leaf(b, _) | SceneNode::Branch(b, _, _) => b,
        }
    }
}

pub struct SceneSurface {
    pub entries: Vec<SceneEntry>,
    nodes: Vec<SceneNode>,
    pub bounds: Aabb,
}

impl SceneSurface {
    pub fn build(
        scene: &mut Scene,
        layer: usize,
        state: &str,
        own_identity: InstanceId,
        domain_box: Option<Aabb>,
    ) -> Result<Self> {
        let mut entries = Vec::new();
        let all_ids: Vec<(InstanceId, PyJson)> = scene.instances.clone();
        for (identity, instance) in all_ids {
            let allowed = if layer == 0 {
                identity.0 == 0
            } else {
                identity.0 == 0 || identity.0 == layer
            };
            if !allowed {
                continue;
            }
            let entry_res: Result<Option<SceneEntry>> = (|| {
                let (geom_opt, model_opt) = scene.resolve(&instance)?;
                let (Some(geometry), Some(_)) = (geom_opt, model_opt) else {
                    return Ok(None);
                };
                let states = scene.render_states(&geometry, Some(&instance));
                let own = identity == own_identity;
                let raw_paths = if own {
                    states.get(state).unwrap_or(&states["model"]).clone()
                } else {
                    let cls = scene.resolve_class(&instance)?.clone();
                    let base = cls
                        .get("base")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if (base != "prop" && base != "building")
                        || cls.get("door").is_some_and(json_truthy)
                        || cls.get("turret_rig").is_some_and(json_truthy)
                    {
                        return Ok(None);
                    }
                    if scene
                        .borrow_lifetime(&instance)
                        .get("eligible")
                        .and_then(|v| v.as_bool())
                        != Some(true)
                    {
                        return Ok(None);
                    }
                    if camera_descriptor(scene, &instance)?
                        .get("can_fade")
                        .and_then(|v| v.as_bool())
                        == Some(true)
                    {
                        return Ok(None);
                    }
                    let primary_opt = states["model"].clone();
                    if primary_opt.iter().any(|p| p.is_none()) {
                        return Ok(None);
                    }
                    let primary_paths: Vec<PathBuf> =
                        primary_opt.into_iter().map(|p| p.unwrap()).collect();
                    for p in &primary_paths {
                        if model_descriptor(p, scene)?
                            .get("borrow_opaque")
                            .and_then(|v| v.as_bool())
                            != Some(true)
                        {
                            return Ok(None);
                        }
                    }
                    let primary_surf = load_surface_union(&primary_paths)?;
                    for variant in states.values() {
                        if variant.iter().any(|p| p.is_none()) {
                            return Ok(None);
                        }
                        let vpaths: Vec<PathBuf> =
                            variant.iter().map(|p| p.clone().unwrap()).collect();
                        for p in &vpaths {
                            if model_descriptor(p, scene)?
                                .get("borrow_opaque")
                                .and_then(|v| v.as_bool())
                                != Some(true)
                            {
                                return Ok(None);
                            }
                        }
                        if load_surface_union(&vpaths)?.triangles != primary_surf.triangles {
                            return Ok(None);
                        }
                    }
                    primary_paths.into_iter().map(Some).collect()
                };
                if raw_paths.iter().any(|p| p.is_none()) {
                    return Ok(None);
                }
                let paths: Vec<PathBuf> = raw_paths.into_iter().map(|p| p.unwrap()).collect();
                for p in &paths {
                    if model_descriptor(p, scene)?
                        .get("all_surfaces_covered")
                        .and_then(|v| v.as_bool())
                        != Some(true)
                    {
                        return Ok(None);
                    }
                }
                let local = load_surface_union(&paths)?;
                let b = local.bounds;
                let tr = parse_transform(&instance)?;
                let mut corners = Vec::with_capacity(8);
                for a in [0, 3] {
                    for bb in [1, 4] {
                        for c in [2, 5] {
                            corners.push(placed([b[a], b[bb], b[c]], &tr));
                        }
                    }
                }
                let world_box = bounds(&corners);
                if let Some(db) = domain_box {
                    if (0..3).any(|i| world_box[i] > db[i + 3] || world_box[i + 3] < db[i]) {
                        return Ok(None);
                    }
                }
                Ok(Some(SceneEntry {
                    paths,
                    instance,
                    world_box,
                }))
            })();
            if let Ok(Some(e)) = entry_res {
                entries.push(e);
            }
        }
        if entries.is_empty() {
            bail!("no resolved scene render surfaces");
        }
        let mut nodes = Vec::new();
        let idxs: Vec<usize> = (0..entries.len()).collect();
        build_scene_node(&entries, idxs, &mut nodes);
        let root_bounds = *nodes[0].aabb();
        Ok(Self {
            entries,
            nodes,
            bounds: root_bounds,
        })
    }
}

fn build_scene_node(
    entries: &[SceneEntry],
    mut idxs: Vec<usize>,
    nodes: &mut Vec<SceneNode>,
) -> usize {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for &i in &idxs {
        let eb = &entries[i].world_box;
        for a in 0..3 {
            if eb[a] < b[a] {
                b[a] = eb[a];
            }
            if eb[a + 3] > b[a + 3] {
                b[a + 3] = eb[a + 3];
            }
        }
    }
    let idx = nodes.len();
    nodes.push(SceneNode::Leaf(b, Vec::new()));
    if idxs.len() <= 4 {
        nodes[idx] = SceneNode::Leaf(b, idxs);
    } else {
        let mut axis = 0usize;
        let mut span = b[3] - b[0];
        for a in 1..3 {
            let s = b[a + 3] - b[a];
            if s > span {
                span = s;
                axis = a;
            }
        }
        idxs.sort_by(|&i, &j| {
            let ki = entries[i].world_box[axis] + entries[i].world_box[axis + 3];
            let kj = entries[j].world_box[axis] + entries[j].world_box[axis + 3];
            ki.partial_cmp(&kj).unwrap_or(Ordering::Equal)
        });
        let mid = idxs.len() / 2;
        let right_v = idxs.split_off(mid);
        let left = build_scene_node(entries, idxs, nodes);
        let right = build_scene_node(entries, right_v, nodes);
        nodes[idx] = SceneNode::Branch(b, left, right);
    }
    idx
}

#[derive(Copy, Clone)]
struct HeapEntry(f64, usize);
impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && self.1 == other.1
    }
}
impl Eq for HeapEntry {}
impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .0
            .partial_cmp(&self.0)
            .unwrap_or(Ordering::Equal)
            .then_with(|| other.1.cmp(&self.1))
    }
}

impl ConvexTarget for SceneSurface {
    fn closest_tri(&self, point: Vec3) -> (f64, Vec3, Tri3) {
        let mut best = f64::INFINITY;
        let mut closest = [0.0; 3];
        let mut triangle = [[0.0; 3]; 3];
        let mut queue = BinaryHeap::new();
        queue.push(HeapEntry(box_distance2(point, &self.bounds), 0));
        while let Some(HeapEntry(lower, index)) = queue.pop() {
            if lower > best * best {
                break;
            }
            match &self.nodes[index] {
                SceneNode::Leaf(_, ents) => {
                    for &e_idx in ents {
                        let e = &self.entries[e_idx];
                        if box_distance2(point, &e.world_box) > best * best {
                            continue;
                        }
                        if let Ok(surf) = object_surface(&e.paths, &e.instance) {
                            let cand = surf.closest_triangle(point);
                            if cand.0 < best {
                                best = cand.0;
                                closest = cand.1;
                                triangle = cand.2;
                            }
                        }
                    }
                }
                SceneNode::Branch(_, a, b) => {
                    for &child in &[*a, *b] {
                        let d = box_distance2(point, self.nodes[child].aabb());
                        if d <= best * best {
                            queue.push(HeapEntry(d, child));
                        }
                    }
                }
            }
        }
        (best, closest, triangle)
    }

    fn union_bound(&self, tri: &Tri3, tolerance: f64) -> Option<f64> {
        let mut b = bounds(tri);
        for i in 0..3 {
            b[i] -= tolerance;
            b[i + 3] += tolerance;
        }
        let mut tris = Vec::new();
        for e in &self.entries {
            if (0..3).any(|i| e.world_box[i] > b[i + 3] || e.world_box[i + 3] < b[i]) {
                continue;
            }
            let model = object_surface(&e.paths, &e.instance).ok()?;
            for face in model.nearby_faces(&b) {
                tris.push(model.triangles[face]);
                if tris.len() > 2048 {
                    return None;
                }
            }
        }
        union_bound_over(tri, tolerance, &tris)
    }
}

fn art_pair(cert: &PyJson) -> (PyJson, PyJson) {
    let m = cert.get("method").and_then(|v| v.as_str());
    if m == Some("identical_indexed_surface") {
        return (cert.clone(), cert.clone());
    }
    if m == Some("visual_only_bidirectional_hausdorff") {
        return (
            cert.get("reference_to_source")
                .cloned()
                .unwrap_or_else(|| PyJson::ObjOrd(Vec::new())),
            cert.get("source_to_reference")
                .cloned()
                .unwrap_or_else(|| PyJson::ObjOrd(Vec::new())),
        );
    }
    if let (Some(f), Some(r)) = (cert.get("art_forward"), cert.get("art_reverse")) {
        return (f.clone(), r.clone());
    }
    (PyJson::ObjOrd(Vec::new()), PyJson::ObjOrd(Vec::new()))
}

#[allow(clippy::too_many_arguments)]
pub fn scene_certificates(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    geometry: &str,
    source_geometry: &str,
    local: &BTreeMap<String, PyJson>,
    tolerance: f64,
    max_cells: usize,
) -> Result<BTreeMap<String, PyJson>> {
    let instance = reference
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?
        .clone();
    let source_instance = source
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing source instance"))?
        .clone();
    let a_states = reference.render_states(geometry, Some(&instance));
    let b_states = source.render_states(source_geometry, Some(&source_instance));
    let mut results = BTreeMap::new();

    for (state, certificate) in local {
        let a_cam = camera_descriptor(reference, &instance)?;
        let b_cam = camera_descriptor(source, &source_instance)?;
        if !camera_visibility_identical(reference, source, identity)? {
            results.insert(
                state.clone(),
                PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".to_string())),
                    ("complete", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str(
                            "different camera-fade geometry can hide different surfaces"
                                .to_string(),
                        ),
                    ),
                ]),
            );
            continue;
        }
        let a_opt = a_states.get(state).unwrap_or(&a_states["model"]);
        let b_opt = b_states.get(state).unwrap_or(&b_states["model"]);
        if a_opt.iter().any(|p| p.is_none()) || b_opt.iter().any(|p| p.is_none()) {
            results.insert(
                state.clone(),
                PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".to_string())),
                    ("complete", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str("missing render-state model".to_string()),
                    ),
                ]),
            );
            continue;
        }
        let a_paths: Vec<PathBuf> = a_opt.iter().map(|p| p.clone().unwrap()).collect();
        let b_paths: Vec<PathBuf> = b_opt.iter().map(|p| p.clone().unwrap()).collect();
        let (fwd, rev) = art_pair(certificate);
        let placed_proof = placed_certificate(
            reference, source, identity, &a_paths, &b_paths, &fwd, &rev, tolerance, max_cells,
        )?;
        if placed_proof.get("status").and_then(|v| v.as_str()) == Some("pass") {
            results.insert(state.clone(), placed_proof);
            continue;
        }
        let ref_life = reference.borrow_lifetime(&instance);
        let src_life = source.borrow_lifetime(&source_instance);
        let lifetime = PyJson::obj_ord([
            ("reference", ref_life.clone()),
            ("source", src_life.clone()),
        ]);
        if ref_life.get("eligible").and_then(|v| v.as_bool()) != Some(true)
            || src_life.get("eligible").and_then(|v| v.as_bool()) != Some(true)
        {
            results.insert(
                state.clone(),
                PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".to_string())),
                    ("complete", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str(
                            "own class lifetime is not proven static for scene borrowing"
                                .to_string(),
                        ),
                    ),
                    ("lifetime", lifetime),
                ]),
            );
            continue;
        }
        if a_cam.get("can_fade").and_then(|v| v.as_bool()) == Some(true)
            || b_cam.get("can_fade").and_then(|v| v.as_bool()) == Some(true)
        {
            results.insert(
                state.clone(),
                PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".to_string())),
                    ("complete", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str(
                            "camera-fadable own model cannot borrow neighboring art".to_string(),
                        ),
                    ),
                ]),
            );
            continue;
        }
        let mut all_cov = true;
        for p in &a_paths {
            if model_descriptor(p, reference)?
                .get("all_surfaces_covered")
                .and_then(|v| v.as_bool())
                != Some(true)
            {
                all_cov = false;
            }
        }
        for p in &b_paths {
            if model_descriptor(p, source)?
                .get("all_surfaces_covered")
                .and_then(|v| v.as_bool())
                != Some(true)
            {
                all_cov = false;
            }
        }
        if !all_cov {
            results.insert(
                state.clone(),
                PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".to_string())),
                    ("complete", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str(
                            "partially drawn own model cannot borrow coverage with unsubmitted triangles"
                                .to_string(),
                        ),
                    ),
                ]),
            );
            continue;
        }
        let scene_res: Result<PyJson> = (|| {
            let own_a = object_surface(&a_paths, &instance)?;
            let own_b = object_surface(&b_paths, &source_instance)?;
            let expand = |b: Aabb| -> Aabb {
                [
                    b[0] - tolerance,
                    b[1] - tolerance,
                    b[2] - tolerance,
                    b[3] + tolerance,
                    b[4] + tolerance,
                    b[5] + tolerance,
                ]
            };
            let target_b = SceneSurface::build(
                source,
                identity.0,
                state,
                identity,
                Some(expand(own_a.bounds)),
            )?;
            let target_a = SceneSurface::build(
                reference,
                identity.0,
                state,
                identity,
                Some(expand(own_b.bounds)),
            )?;
            let gpu = scene_bounds(
                reference, source, identity, &a_paths, &b_paths, &target_a, &target_b,
            )?;
            let fwd_err = gpu
                .get("forward_error_m")
                .and_then(|v| v.as_f64())
                .unwrap_or(f64::INFINITY);
            let rev_err = gpu
                .get("reverse_error_m")
                .and_then(|v| v.as_f64())
                .unwrap_or(f64::INFINITY);
            let fwd_budget = tolerance - fwd_err;
            let rev_budget = tolerance - rev_err;
            if fwd_budget.min(rev_budget) <= 0.0 {
                return Ok(PyJson::obj_ord([
                    ("status", PyJson::Str("unmeasured".to_string())),
                    ("complete", PyJson::Bool(false)),
                    (
                        "reason",
                        PyJson::Str("scene GPU envelopes consume the added-gap budget".to_string()),
                    ),
                    ("world_gpu_bounds", gpu),
                ]));
            }
            let forward = art_certificate(&own_a, &target_b, fwd_budget, max_cells)?;
            let reverse = art_certificate(&own_b, &target_a, rev_budget, max_cells)?;
            let passed = forward.get("status").and_then(|v| v.as_str()) == Some("pass")
                && reverse.get("status").and_then(|v| v.as_str()) == Some("pass");
            let mut entries = vec![
                (
                    "status".to_string(),
                    PyJson::Str(if passed { "pass" } else { "unmeasured" }.to_string()),
                ),
                ("complete".to_string(), PyJson::Bool(passed)),
                (
                    "method".to_string(),
                    PyJson::Str("whole_scene_bidirectional_hausdorff".to_string()),
                ),
                ("reference_to_source".to_string(), forward),
                ("source_to_reference".to_string(), reverse),
                ("lifetime".to_string(), lifetime),
                ("world_gpu_bounds".to_string(), gpu),
                (
                    "reference_candidates".to_string(),
                    PyJson::Int(target_a.entries.len() as i64),
                ),
                (
                    "source_candidates".to_string(),
                    PyJson::Int(target_b.entries.len() as i64),
                ),
            ];
            if !passed {
                entries.push((
                    "reason".to_string(),
                    PyJson::Str(
                        "scene-union artwork bound unresolved; not a confirmed physical gap"
                            .to_string(),
                    ),
                ));
            }
            Ok(PyJson::ObjOrd(entries))
        })();
        match scene_res {
            Ok(v) => {
                results.insert(state.clone(), v);
            }
            Err(exc) => {
                results.insert(
                    state.clone(),
                    PyJson::obj_ord([
                        ("status", PyJson::Str("unmeasured".to_string())),
                        ("complete", PyJson::Bool(false)),
                        ("reason", PyJson::Str(exc.to_string())),
                    ]),
                );
            }
        }
    }
    Ok(results)
}
