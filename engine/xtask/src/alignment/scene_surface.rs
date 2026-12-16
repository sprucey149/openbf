//! Camera visibility descriptors and two-level scene render-surface BVH
//! (split from scene.rs; port of scripts/render_scene_surface.py).

use crate::alignment::class_inputs::StaticLifetimeProof;
use crate::alignment::fingerprint::{digest_sorted, glb_geometry, GlbFile};
use crate::alignment::gpu_identity::{
    placed_certificate_typed, scene_bounds_typed, PlacedCert, SceneBoundsReceipt,
};
use crate::alignment::model_deps::model_descriptor_typed;
use crate::alignment::scene::{
    file_key, load_surface_union, parse_transform_val, InstanceId, Scene, SurfaceKey,
};
use crate::alignment::surface::{
    art_certificate_typed, bounds, box_distance2, placed, union_bound_over, v_dot, Aabb,
    ConvexTarget, Surface, SurfaceCert, Tri3, Vec3,
};
use crate::alignment::terrain_deps::val_is_truthy;
use crate::json::Value;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

// ---- Camera visibility (render_scene_surface.py) ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraDescriptor {
    pub can_fade: bool,
    pub footprint_m: f64,
    pub geometry_sha256: String,
    pub contact_surface: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraCert {
    pub status: String,
    pub complete: bool,
    pub reference: CameraDescriptor,
    pub source: CameraDescriptor,
    pub method: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneCertLifetime {
    pub reference: StaticLifetimeProof,
    pub source: StaticLifetimeProof,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneUnmeasuredCert {
    pub status: String,
    pub complete: bool,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifetime: Option<SceneCertLifetime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_gpu_bounds: Option<SceneBoundsReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WholeSceneCert {
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub reference_to_source: SurfaceCert,
    pub source_to_reference: SurfaceCert,
    pub lifetime: SceneCertLifetime,
    pub world_gpu_bounds: SceneBoundsReceipt,
    pub reference_candidates: usize,
    pub source_candidates: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SceneStateCert {
    Placed(PlacedCert),
    WholeScene(Box<WholeSceneCert>),
    Unmeasured(SceneUnmeasuredCert),
}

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
    let glb = GlbFile::read(path)?;
    let accessors = glb
        .doc
        .get("accessors")
        .and_then(Value::as_arr)
        .unwrap_or(&[]);
    let mut ranges: Vec<(i64, Option<i64>)> = Vec::new();
    let mut flags = Vec::new();
    for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
        let extras = mesh.get("extras").filter(|v| !matches!(v, Value::Null));
        let flag = match extras.and_then(|e| e.get("contact_surface")) {
            None => false,
            Some(Value::Bool(b)) => *b,
            _ => bail!("contact_surface draw policy is not a bool"),
        };
        flags.push(flag);
        for part in mesh
            .get("primitives")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
        {
            let pos_i =
                part.get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(Value::as_i64)
                    .ok_or_else(|| anyhow::anyhow!("missing POSITION"))? as usize;
            let pc = accessors[pos_i]
                .get("count")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let ic = part.get("indices").and_then(Value::as_i64).map(|i| {
                accessors[i as usize]
                    .get("count")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            });
            ranges.push((pc, ic));
        }
    }
    let sig = digest_sorted(&(&positions, &indices, &ranges, &flags))?;
    let val = (bounds(&positions), sig, flags.iter().any(|&f| f));
    camera_mesh_cache().lock().unwrap().insert(key, val.clone());
    Ok(val)
}

pub fn camera_descriptor_typed(scene: &Scene, instance: &Value) -> Result<CameraDescriptor> {
    let (_, path) = scene.resolve(instance)?;
    let Some(path) = path else {
        bail!("camera blocker primary model missing");
    };
    let (box_, sig, contact) = camera_mesh(&path)?;
    let tr = parse_transform_val(instance)?;
    let r = tr.rotation;
    let footprint = ((box_[3] - box_[0]) * v_dot(r[0], r[0]).sqrt())
        .max((box_[5] - box_[2]) * v_dot(r[2], r[2]).sqrt());
    let can_fade = !contact && footprint <= 4.0 + 1e-6 * 1.0_f64.max(footprint);
    Ok(CameraDescriptor {
        can_fade,
        footprint_m: footprint,
        geometry_sha256: sig,
        contact_surface: contact,
    })
}

pub fn camera_visibility_certificate_typed(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
) -> Result<CameraCert> {
    let a = camera_descriptor_typed(
        reference,
        reference
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?,
    )?;
    let b = camera_descriptor_typed(
        source,
        source
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing source instance"))?,
    )?;
    let superset = !b.can_fade;
    let identical = a.can_fade == b.can_fade && a.geometry_sha256 == b.geometry_sha256;
    let passed = superset || identical;
    let method = if superset {
        "source_visibility_superset"
    } else if identical {
        "identical_camera_fade"
    } else {
        "unproved_camera_fade"
    };
    Ok(CameraCert {
        status: if passed { "pass" } else { "unmeasured" }.to_string(),
        complete: passed,
        reference: a,
        source: b,
        method: method.to_string(),
    })
}

pub fn camera_visibility_identical(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
) -> Result<bool> {
    Ok(camera_visibility_certificate_typed(reference, source, identity)?.status == "pass")
}

pub fn camera_problems_val(receipt: &Value) -> Vec<String> {
    if receipt.as_obj().is_none()
        || receipt.get("status").and_then(Value::as_str) != Some("pass")
        || receipt.get("complete").and_then(Value::as_bool) != Some(true)
    {
        return vec!["missing camera visibility certificate".to_string()];
    }
    for key in ["reference", "source"] {
        let Some(row) = receipt.get(key).filter(|v| v.as_obj().is_some()) else {
            return vec!["invalid camera visibility descriptor".to_string()];
        };
        let cf = row.get("can_fade").and_then(Value::as_bool);
        let cs = row.get("contact_surface").and_then(Value::as_bool);
        let fp = row.get("footprint_m").and_then(Value::as_f64);
        let sha = row.get("geometry_sha256").and_then(Value::as_str);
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
    let method = receipt.get("method").and_then(Value::as_str);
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

pub fn object_surface(paths: &[PathBuf], instance: &Value) -> Result<Arc<Surface>> {
    let local = load_surface_union(paths)?;
    let tr = parse_transform_val(instance)?;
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
    pub instance: Value,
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
        let all_ids: Vec<(InstanceId, Value)> = scene.instances.clone();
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
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if (base != "prop" && base != "building")
                        || cls.get("door").is_some_and(val_is_truthy)
                        || cls.get("turret_rig").is_some_and(val_is_truthy)
                    {
                        return Ok(None);
                    }
                    if !scene.borrow_lifetime_typed(&instance).eligible {
                        return Ok(None);
                    }
                    if camera_descriptor_typed(scene, &instance)?.can_fade {
                        return Ok(None);
                    }
                    let primary_opt = states["model"].clone();
                    if primary_opt.iter().any(|p| p.is_none()) {
                        return Ok(None);
                    }
                    let primary_paths: Vec<PathBuf> =
                        primary_opt.into_iter().map(|p| p.unwrap()).collect();
                    for p in &primary_paths {
                        if !model_descriptor_typed(p, scene)?.borrow_opaque {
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
                            if !model_descriptor_typed(p, scene)?.borrow_opaque {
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
                    if !model_descriptor_typed(p, scene)?.all_surfaces_covered {
                        return Ok(None);
                    }
                }
                let local = load_surface_union(&paths)?;
                let b = local.bounds;
                let tr = parse_transform_val(&instance)?;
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

fn art_pair(cert: &Value) -> (Value, Value) {
    let m = cert.get("method").and_then(Value::as_str);
    if m == Some("identical_indexed_surface") {
        return (cert.clone(), cert.clone());
    }
    if m == Some("visual_only_bidirectional_hausdorff") {
        return (
            cert.get("reference_to_source")
                .cloned()
                .unwrap_or_else(|| Value::Obj(Vec::new())),
            cert.get("source_to_reference")
                .cloned()
                .unwrap_or_else(|| Value::Obj(Vec::new())),
        );
    }
    if let (Some(f), Some(r)) = (cert.get("art_forward"), cert.get("art_reverse")) {
        return (f.clone(), r.clone());
    }
    (Value::Obj(Vec::new()), Value::Obj(Vec::new()))
}

fn unmeasured_state(reason: impl Into<String>) -> SceneStateCert {
    SceneStateCert::Unmeasured(SceneUnmeasuredCert {
        status: "unmeasured".to_string(),
        complete: false,
        reason: reason.into(),
        lifetime: None,
        world_gpu_bounds: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn scene_certificates_typed(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    geometry: &str,
    source_geometry: &str,
    local: &BTreeMap<String, Value>,
    tolerance: f64,
    max_cells: usize,
) -> Result<BTreeMap<String, SceneStateCert>> {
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
        let a_cam = camera_descriptor_typed(reference, &instance)?;
        let b_cam = camera_descriptor_typed(source, &source_instance)?;
        if !camera_visibility_identical(reference, source, identity)? {
            results.insert(
                state.clone(),
                unmeasured_state("different camera-fade geometry can hide different surfaces"),
            );
            continue;
        }
        let a_opt = a_states.get(state).unwrap_or(&a_states["model"]);
        let b_opt = b_states.get(state).unwrap_or(&b_states["model"]);
        if a_opt.iter().any(|p| p.is_none()) || b_opt.iter().any(|p| p.is_none()) {
            results.insert(
                state.clone(),
                unmeasured_state("missing render-state model"),
            );
            continue;
        }
        let a_paths: Vec<PathBuf> = a_opt.iter().map(|p| p.clone().unwrap()).collect();
        let b_paths: Vec<PathBuf> = b_opt.iter().map(|p| p.clone().unwrap()).collect();
        let (fwd, rev) = art_pair(certificate);
        let placed_proof = placed_certificate_typed(
            reference, source, identity, &a_paths, &b_paths, &fwd, &rev, tolerance, max_cells,
        )?;
        if placed_proof.status() == "pass" {
            results.insert(state.clone(), SceneStateCert::Placed(placed_proof));
            continue;
        }
        let ref_life = reference.borrow_lifetime_typed(&instance);
        let src_life = source.borrow_lifetime_typed(&source_instance);
        let lifetime = SceneCertLifetime {
            reference: ref_life.clone(),
            source: src_life.clone(),
        };
        if !ref_life.eligible || !src_life.eligible {
            results.insert(
                state.clone(),
                SceneStateCert::Unmeasured(SceneUnmeasuredCert {
                    status: "unmeasured".to_string(),
                    complete: false,
                    reason: "own class lifetime is not proven static for scene borrowing"
                        .to_string(),
                    lifetime: Some(lifetime),
                    world_gpu_bounds: None,
                }),
            );
            continue;
        }
        if a_cam.can_fade || b_cam.can_fade {
            results.insert(
                state.clone(),
                unmeasured_state("camera-fadable own model cannot borrow neighboring art"),
            );
            continue;
        }
        let mut all_cov = true;
        for p in &a_paths {
            if !model_descriptor_typed(p, reference)?.all_surfaces_covered {
                all_cov = false;
            }
        }
        for p in &b_paths {
            if !model_descriptor_typed(p, source)?.all_surfaces_covered {
                all_cov = false;
            }
        }
        if !all_cov {
            results.insert(
                state.clone(),
                unmeasured_state(
                    "partially drawn own model cannot borrow coverage with unsubmitted triangles",
                ),
            );
            continue;
        }
        let scene_res: Result<SceneStateCert> = (|| {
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
            let gpu = scene_bounds_typed(
                reference, source, identity, &a_paths, &b_paths, &target_a, &target_b,
            )?;
            let fwd_budget = tolerance - gpu.forward_error_m;
            let rev_budget = tolerance - gpu.reverse_error_m;
            if fwd_budget.min(rev_budget) <= 0.0 {
                return Ok(SceneStateCert::Unmeasured(SceneUnmeasuredCert {
                    status: "unmeasured".to_string(),
                    complete: false,
                    reason: "scene GPU envelopes consume the added-gap budget".to_string(),
                    lifetime: None,
                    world_gpu_bounds: Some(gpu),
                }));
            }
            let forward = art_certificate_typed(&own_a, &target_b, fwd_budget, max_cells)?;
            let reverse = art_certificate_typed(&own_b, &target_a, rev_budget, max_cells)?;
            let passed = forward.status == "pass" && reverse.status == "pass";
            Ok(SceneStateCert::WholeScene(Box::new(WholeSceneCert {
                status: if passed { "pass" } else { "unmeasured" }.to_string(),
                complete: passed,
                method: "whole_scene_bidirectional_hausdorff".to_string(),
                reference_to_source: forward,
                source_to_reference: reverse,
                lifetime,
                world_gpu_bounds: gpu,
                reference_candidates: target_a.entries.len(),
                source_candidates: target_b.entries.len(),
                reason: (!passed).then(|| {
                    "scene-union artwork bound unresolved; not a confirmed physical gap".to_string()
                }),
            })))
        })();
        match scene_res {
            Ok(v) => {
                results.insert(state.clone(), v);
            }
            Err(exc) => {
                results.insert(state.clone(), unmeasured_state(exc.to_string()));
            }
        }
    }
    Ok(results)
}
