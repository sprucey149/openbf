//! Absolute active-contact proxy, all-placement group bounds, and contact
//! certificates.

use crate::alignment::class_inputs::StaticLifetimeProof;
use crate::alignment::collision_cli::certificate_problems;
use crate::alignment::fingerprint::{digest_any, digest_val, safe_child, GlbFile};
use crate::alignment::fmath_exact;
use crate::alignment::model_deps::model_descriptor_typed;
use crate::alignment::query_frame::{f32_checked, query_frame, QueryFrameReceipt, Transform3};
use crate::alignment::scene::{
    load_surface, parse_transform_val, surface_from_triangles, InstanceId, MissingClass, Scene,
};
use crate::alignment::scene_surface::camera_descriptor_typed;
use crate::alignment::surface::{
    art_certificate_typed, placed, primitive_patches_val, require_rigid, triangle_patch_val, v_dot,
    v_sub, Patch, PatchDomain, Surface, SurfaceCert, Tri3, Vec3,
};
use crate::json::num::fsum;
use crate::json::{self, value::Value, Style};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

pub const BODY_BASIS: &str = "assets::body_layers ordered soldier|ordnance; vehicles/flyers world contacts use soldier; hover ground/bolts use ordnance; VEHICLE is reserved";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DrawSurfaceRecord {
    pub model: String,
    pub primitive: i64,
    pub tiers: Vec<String>,
    pub coverage: Vec<String>,
    pub triangles: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BodyCatalogMesh {
    pub name: String,
    pub kind: String,
    pub soldier: bool,
    pub ordnance: bool,
    pub runtime_built: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BodyCatalogPrim {
    pub name: Value,
    pub kind: String,
    pub mask: Value,
    pub soldier: bool,
    pub ordnance: bool,
    pub runtime_built: bool,
    pub location: Value,
    pub dims: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BodyCatalogRow {
    Mesh(BodyCatalogMesh),
    Prim(BodyCatalogPrim),
}

impl BodyCatalogRow {
    pub fn runtime_built(&self) -> bool {
        match self {
            BodyCatalogRow::Mesh(m) => m.runtime_built,
            BodyCatalogRow::Prim(p) => p.runtime_built,
        }
    }

    pub fn soldier(&self) -> bool {
        match self {
            BodyCatalogRow::Mesh(m) => m.soldier,
            BodyCatalogRow::Prim(p) => p.soldier,
        }
    }

    pub fn ordnance(&self) -> bool {
        match self {
            BodyCatalogRow::Mesh(m) => m.ordnance,
            BodyCatalogRow::Prim(p) => p.ordnance,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProxyFrameMesh {
    pub body: Value,
    pub primitive_index: Option<i64>,
    pub radius_m: f64,
    pub error_m: f64,
    #[serde(flatten)]
    pub query_frame: QueryFrameReceipt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProxyFramePrim {
    pub body: Value,
    pub primitive_index: i64,
    pub radius_m: f64,
    pub proxy_local_error_m: f64,
    pub error_m: f64,
    #[serde(flatten)]
    pub query_frame: QueryFrameReceipt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProxyFrame {
    Mesh(Box<ProxyFrameMesh>),
    Prim(Box<ProxyFramePrim>),
}

impl ProxyFrame {
    fn primitive_index(&self) -> Option<i64> {
        match self {
            ProxyFrame::Mesh(m) => m.primitive_index,
            ProxyFrame::Prim(p) => Some(p.primitive_index),
        }
    }

    fn radius_m(&self) -> f64 {
        match self {
            ProxyFrame::Mesh(m) => m.radius_m,
            ProxyFrame::Prim(p) => p.radius_m,
        }
    }

    fn body(&self) -> &Value {
        match self {
            ProxyFrame::Mesh(m) => &m.body,
            ProxyFrame::Prim(p) => &p.body,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorstQueryFrame {
    pub identity: [usize; 2],
    pub body: Value,
    #[serde(flatten)]
    pub query_frame: QueryFrameReceipt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContactLifetime {
    pub reference: StaticLifetimeProof,
    pub source: StaticLifetimeProof,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlacementBoundRow {
    pub identity: [usize; 2],
    pub stretch_upper: f64,
    pub query_error_m: f64,
    pub draw_error_m: f64,
    pub combined_error_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AbsoluteContactEarlyFail {
    pub method: String,
    pub status: String,
    pub complete: bool,
    pub body_basis: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AbsoluteContactDomainFail {
    pub method: String,
    pub status: String,
    pub complete: bool,
    pub body_basis: String,
    pub body_catalog: Vec<BodyCatalogRow>,
    pub query_domains_identical: bool,
    pub query_domains: Vec<String>,
    pub domain_relation: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AbsoluteContactFull {
    pub method: String,
    pub status: String,
    pub complete: bool,
    pub body_basis: String,
    pub body_catalog: Vec<BodyCatalogRow>,
    pub query_domains_identical: bool,
    pub query_domains: Vec<String>,
    pub domain_relation: String,
    pub collision_to_art: SurfaceCert,
    pub art_to_collision: SurfaceCert,
    pub numeric_guard_m: f64,
    pub stretch_upper: f64,
    pub lifetime: ContactLifetime,
    pub query_frames: String,
    pub camera_fade_absent: bool,
    pub body_catalog_sha256: String,
    pub draws: Vec<DrawSurfaceRecord>,
    pub analytic_proxy_error_m: f64,
    pub query_frame_evidence: Vec<ProxyFrame>,
    pub placement_bounds: Vec<PlacementBoundRow>,
    pub placement_ids: Vec<[usize; 2]>,
    pub domain_instances_sha256: String,
    pub worst_query_frame: Option<WorstQueryFrame>,
    pub residual_increase_certified_upper_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_art_attempt: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AbsoluteContactReceipt {
    EarlyFail(AbsoluteContactEarlyFail),
    DomainFail(AbsoluteContactDomainFail),
    Full(Box<AbsoluteContactFull>),
}

impl AbsoluteContactReceipt {
    pub fn status(&self) -> &str {
        match self {
            AbsoluteContactReceipt::EarlyFail(x) => &x.status,
            AbsoluteContactReceipt::DomainFail(x) => &x.status,
            AbsoluteContactReceipt::Full(x) => &x.status,
        }
    }

    pub fn to_value(&self) -> Value {
        Value::parse(&json::to_string(self, Style::compact()).unwrap()).unwrap()
    }
}

pub fn layer_bodies(bodies: &[(String, u8)], props: &[(String, String)], layer: &str) -> Vec<bool> {
    let bit: u8 = if layer == "soldier" { 1 } else { 16 };
    let mut kept: Vec<bool> = bodies
        .iter()
        .map(|(_, mask)| *mask == 0 || (mask & bit) != 0)
        .collect();
    let mut acc = vec![false; bodies.len()];
    for (key, name) in props {
        let idx = bodies.iter().position(|(b, _)| b == name);
        if key == layer {
            if name == "none" || name == "clear" {
                acc.fill(false);
                kept = acc.clone();
            } else if let Some(i) = idx {
                acc[i] = true;
                kept = acc.clone();
            }
        } else if key == "vehicle_only" {
            if let Some(i) = idx {
                kept[i] = false;
            }
        }
    }
    kept
}

pub fn parse_collision_props(cls: &Value) -> Vec<(String, String)> {
    cls.get("collision")
        .and_then(Value::as_arr)
        .unwrap_or(&[])
        .iter()
        .filter_map(|p| {
            let arr = p.as_arr()?;
            if arr.len() < 2 {
                return None;
            }
            Some((arr[0].as_str()?.to_string(), arr[1].as_str()?.to_string()))
        })
        .collect()
}

pub fn axis_frame(tr: &Transform3) -> bool {
    let cols = tr.rotation;
    for col in cols {
        for v in col {
            if v != -1.0 && v != 0.0 && v != 1.0 {
                return false;
            }
        }
        if fsum(col.iter().map(|v| v.abs())) != 1.0 {
            return false;
        }
    }
    for r in 0..3 {
        if fsum(cols.iter().map(|col| col[r].abs())) != 1.0 {
            return false;
        }
    }
    true
}

pub type DrawSurfacesResult = (
    Option<Arc<Surface>>,
    Option<Arc<Surface>>,
    Vec<DrawSurfaceRecord>,
);
pub type ProxySurfaceResult = (Arc<Surface>, f64, Vec<BodyCatalogRow>, Vec<ProxyFrame>);

pub fn draw_surfaces(scene: &mut Scene, paths: &[PathBuf]) -> Result<DrawSurfacesResult> {
    let mut potential = Vec::new();
    let mut covered = Vec::new();
    let mut records = Vec::new();
    let tiers: &[&str] = if scene.reference_art {
        &["ps2"]
    } else {
        &["ps2", "pc"]
    };
    for path in paths {
        let desc = model_descriptor_typed(path, scene)?;
        let glb = GlbFile::read(path)?;
        let mut parts = Vec::new();
        for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
            for p in mesh
                .get("primitives")
                .and_then(Value::as_arr)
                .unwrap_or(&[])
            {
                parts.push(p);
            }
        }
        for (ordinal, part) in parts.iter().enumerate() {
            let pos_i =
                part.get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(Value::as_i64)
                    .ok_or_else(|| anyhow::anyhow!("missing POSITION"))? as usize;
            let idx_i =
                part.get("indices")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| anyhow::anyhow!("missing indices"))? as usize;
            let positions = glb.accessor_vec3(pos_i)?;
            let indices = glb.accessor_u32(idx_i)?;
            let tris = Surface::new(&positions, &indices)?.triangles;
            let states: Vec<String> = desc
                .records
                .iter()
                .filter(|r| r.primitive == ordinal)
                .map(|r| r.coverage.clone())
                .collect();
            if states.len() != tiers.len() {
                bail!("incomplete effective draw tier proof");
            }
            if states.iter().any(|s| s != "absent") {
                potential.extend(tris.iter().copied());
            }
            if states.iter().all(|s| s == "full") {
                covered.extend(tris.iter().copied());
            }
            let fname = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            records.push(DrawSurfaceRecord {
                model: fname,
                primitive: ordinal as i64,
                tiers: tiers.iter().map(|t| (*t).to_string()).collect(),
                coverage: states,
                triangles: tris.len() as i64,
            });
        }
    }
    Ok((
        surface_from_triangles(&potential)?,
        surface_from_triangles(&covered)?,
        records,
    ))
}

pub struct ContactSurface {
    pub catalog: Vec<BodyCatalogRow>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub patches: Vec<Patch>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub mesh: Option<Arc<Surface>>,
}

impl ContactSurface {
    pub fn build(scene: &Scene, identity: InstanceId, strict_frame: bool) -> Result<Self> {
        let inst = scene
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing instance"))?;
        let cls = scene.resolve_class(inst)?;
        let (geom_opt, _) = scene.resolve(inst)?;
        let mut catalog = Vec::new();
        let mut patches = Vec::new();
        let mut triangles = Vec::new();
        let base = cls
            .get("base")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(geometry) = geom_opt else {
            return Ok(Self {
                catalog,
                patches,
                mesh: None,
            });
        };
        if base == "trap" || !scene.collisions.contains_key(&geometry) {
            return Ok(Self {
                catalog,
                patches,
                mesh: None,
            });
        }
        let (folder, entry) = &scene.collisions[&geometry];
        let has_glb = entry
            .get("glb")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        let prims = entry.get("prims").and_then(Value::as_arr).unwrap_or(&[]);
        let mut rows: Vec<(String, u8)> = Vec::new();
        if has_glb {
            rows.push(("collisionmesh".to_string(), 0));
        }
        for p in prims {
            let name = p
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let mask_f = p
                .get("mask")
                .map(|v| {
                    v.as_f64()
                        .ok_or_else(|| anyhow::anyhow!("invalid authored collision mask"))
                })
                .transpose()?
                .unwrap_or(0.0);
            if !mask_f.is_finite() || mask_f.fract() != 0.0 || !(0.0..=255.0).contains(&mask_f) {
                bail!("invalid authored collision mask");
            }
            rows.push((name, mask_f as u8));
        }
        let props = parse_collision_props(cls);
        let soldier = layer_bodies(&rows, &props, "soldier");
        let ordnance = layer_bodies(&rows, &props, "ordnance");
        let mut offset = 0usize;
        let mut loaded_mesh: Option<Arc<Surface>> = None;
        if has_glb {
            let rel = entry.get("glb").unwrap().as_str().unwrap();
            let active = soldier[0] || ordnance[0];
            let mesh = load_surface(&safe_child(folder, rel)?)?;
            for &[a, b, c] in &mesh.triangles {
                let ab = v_sub(b, a);
                let ac = v_sub(c, a);
                let area2 = v_dot(ab, ab) * v_dot(ac, ac) - v_dot(ab, ac).powi(2);
                if area2 <= 0.0 {
                    bail!("collision mesh has a degenerate face; runtime acceptance not proved");
                }
            }
            catalog.push(BodyCatalogRow::Mesh(BodyCatalogMesh {
                name: "collisionmesh".to_string(),
                kind: "mesh".to_string(),
                soldier: soldier[0],
                ordnance: ordnance[0],
                runtime_built: active,
            }));
            if active {
                triangles.extend(mesh.triangles.iter().copied());
                loaded_mesh = Some(mesh);
            }
            offset = 1;
        }
        for (i, prim) in prims.iter().enumerate() {
            let active = soldier[offset + i] || ordnance[offset + i];
            let kind = prim.get("kind").and_then(Value::as_str).unwrap_or("");
            let built = active && matches!(kind, "box" | "sphere" | "cylinder");
            catalog.push(BodyCatalogRow::Prim(BodyCatalogPrim {
                name: prim.get("name").cloned().unwrap_or(Value::Null),
                kind: kind.to_string(),
                mask: prim.get("mask").cloned().unwrap_or(Value::Int(0)),
                soldier: soldier[offset + i],
                ordnance: ordnance[offset + i],
                runtime_built: built,
                location: prim.get("translation").cloned().unwrap_or(Value::Null),
                dims: prim.get("dims").cloned().unwrap_or(Value::Null),
            }));
            if !built {
                continue;
            }
            if strict_frame {
                let tr = parse_transform_val(prim)?;
                if !axis_frame(&tr) {
                    bail!("absolute contact requires a proved primitive query frame");
                }
            }
            let p_patches = primitive_patches_val(prim, i)?;
            if kind == "box" {
                for p in &p_patches {
                    if let PatchDomain::Triangle(t) = &p.domain {
                        triangles.push(*t);
                    }
                }
            }
            patches.extend(p_patches);
        }
        if let Some(m) = loaded_mesh {
            for (i, &tri) in m.triangles.iter().enumerate() {
                patches.push(triangle_patch_val(
                    tri,
                    vec![
                        Value::Str("active_collision_triangle".to_string()),
                        Value::Int(i as i64),
                    ],
                ));
            }
        }
        Ok(Self {
            catalog,
            patches,
            mesh: surface_from_triangles(&triangles)?,
        })
    }
}

fn norm3(v: Vec3) -> f64 {
    v_dot(v, v).sqrt()
}

fn unit3(v: Vec3) -> Result<Vec3> {
    let l = norm3(v);
    if l == 0.0 {
        bail!("zero proxy radial vector");
    }
    Ok([v[0] / l, v[1] / l, v[2] / l])
}

pub fn analytic_proxy(kind: &str, dims: [f64; 3], budget: f64) -> Result<(Vec<Tri3>, f64)> {
    let r = dims[0];
    if kind == "box" {
        let p = Value::obj([
            ("kind", Value::Str("box".to_string())),
            ("name", Value::Str("proxy".to_string())),
            (
                "dims",
                Value::Arr(dims.into_iter().map(Value::Float).collect()),
            ),
            (
                "rotation",
                Value::Arr(vec![
                    Value::Arr(vec![
                        Value::Float(1.0),
                        Value::Float(0.0),
                        Value::Float(0.0),
                    ]),
                    Value::Arr(vec![
                        Value::Float(0.0),
                        Value::Float(1.0),
                        Value::Float(0.0),
                    ]),
                    Value::Arr(vec![
                        Value::Float(0.0),
                        Value::Float(0.0),
                        Value::Float(1.0),
                    ]),
                ]),
            ),
            (
                "translation",
                Value::Arr(vec![
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                ]),
            ),
        ]);
        let tris = primitive_patches_val(&p, 0)?
            .into_iter()
            .filter_map(|patch| match patch.domain {
                PatchDomain::Triangle(t) => Some(t),
                _ => None,
            })
            .collect();
        return Ok((tris, 0.0));
    }
    if r <= 0.0 || budget <= 0.0 {
        bail!("degenerate analytic body has no certified proxy");
    }
    if kind == "cylinder" {
        let half = dims[1] / 2.0;
        if half <= 0.0 {
            bail!("degenerate analytic cylinder");
        }
        let angle = (1.0 - budget / r).clamp(-1.0, 1.0).acos();
        let raw_count = if angle != 0.0 {
            (PI / angle).ceil().max(8.0) as usize
        } else {
            1_000_001
        };
        let count = raw_count.next_power_of_two();
        if count > 100_000 {
            bail!("analytic cylinder proxy work limit");
        }
        let ring: Vec<(f64, f64)> = (0..count)
            .map(|i| {
                let a = TAU * (i as f64) / (count as f64);
                (r * a.cos(), r * a.sin())
            })
            .collect();
        let mut tris = Vec::with_capacity(count * 4);
        for i in 0..count {
            let (x, z) = ring[i];
            let (nx, nz) = ring[(i + 1) % count];
            let a = [x, -half, z];
            let b = [nx, -half, nz];
            let c = [nx, half, nz];
            let d = [x, half, z];
            tris.push([a, b, c]);
            tris.push([a, c, d]);
            tris.push([[0.0, -half, 0.0], b, a]);
            tris.push([[0.0, half, 0.0], d, c]);
        }
        let err = r * (1.0 - (PI / (count as f64)).cos()) + 1e-12 * 1.0_f64.max(r).max(half);
        return Ok((tris, err.next_up()));
    }
    if kind != "sphere" {
        bail!("unsupported proxy primitive");
    }
    let xp = [1.0, 0.0, 0.0];
    let xn = [-1.0, 0.0, 0.0];
    let yp = [0.0, 1.0, 0.0];
    let yn = [0.0, -1.0, 0.0];
    let zp = [0.0, 0.0, 1.0];
    let zn = [0.0, 0.0, -1.0];
    let mut tris: Vec<Tri3> = Vec::new();
    for y in [yp, yn] {
        for (x, z) in [(xp, zp), (zp, xn), (xn, zn), (zn, xp)] {
            tris.push([y, x, z]);
        }
    }
    loop {
        let mut min_dot = f64::INFINITY;
        for &[a, b, c] in &tris {
            for (u, v) in [(a, b), (b, c), (c, a)] {
                let d = v_dot(u, v);
                if d < min_dot {
                    min_dot = d;
                }
            }
        }
        let err = r * (1.0 - min_dot) + 32e-12 * 1.0_f64.max(r);
        if err <= budget {
            let scaled: Vec<Tri3> = tris
                .into_iter()
                .map(|[a, b, c]| {
                    [
                        [a[0] * r, a[1] * r, a[2] * r],
                        [b[0] * r, b[1] * r, b[2] * r],
                        [c[0] * r, c[1] * r, c[2] * r],
                    ]
                })
                .collect();
            return Ok((scaled, err.next_up()));
        }
        if tris.len() * 4 > 1_000_000 {
            bail!("analytic sphere proxy work limit");
        }
        let mut refined = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let ab = unit3([a[0] + b[0], a[1] + b[1], a[2] + b[2]])?;
            let bc = unit3([b[0] + c[0], b[1] + c[1], b[2] + c[2]])?;
            let ca = unit3([c[0] + a[0], c[1] + a[1], c[2] + a[2]])?;
            refined.push([a, ab, ca]);
            refined.push([ab, b, bc]);
            refined.push([ca, bc, c]);
            refined.push([ab, bc, ca]);
        }
        tris = refined;
    }
}

pub fn proxy_surface(
    scene: &Scene,
    identity: InstanceId,
    tolerance: f64,
) -> Result<ProxySurfaceResult> {
    let selection = ContactSurface::build(scene, identity, false)?;
    if selection.catalog.is_empty() {
        bail!("class has no runtime contact body");
    }
    let inst = scene
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing instance"))?;
    let (Some(geometry), _) = scene.resolve(inst)? else {
        bail!("missing geometry");
    };
    let (folder, entry) = &scene.collisions[&geometry];
    let inst_tr = parse_transform_val(inst)?;
    let mut triangles = Vec::new();
    let mut worst = 0.0_f64;
    let mut frames = Vec::new();
    let mut offset = 0usize;

    if let Some(rel) = entry
        .get("glb")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        if selection.catalog[0].runtime_built() {
            let local = load_surface(&safe_child(folder, rel)?)?;
            let qf = query_frame(&inst_tr, None)?;
            let radius = local
                .vertices
                .iter()
                .map(|&p| norm3(p))
                .fold(0.0_f64, f64::max);
            let error = qf.rotation_error_per_unit * radius + qf.translation_error_m;
            let qtr = Transform3 {
                rotation: qf.rotation,
                translation: qf.translation,
            };
            for &tri in &local.triangles {
                triangles.push([
                    placed(tri[0], &qtr),
                    placed(tri[1], &qtr),
                    placed(tri[2], &qtr),
                ]);
            }
            worst = worst.max(error);
            frames.push(ProxyFrame::Mesh(Box::new(ProxyFrameMesh {
                body: Value::Str("collisionmesh".to_string()),
                primitive_index: None,
                radius_m: radius,
                error_m: error,
                query_frame: qf.to_receipt(),
            })));
        }
        offset = 1;
    }

    for (i, p) in entry
        .get("prims")
        .and_then(Value::as_arr)
        .unwrap_or(&[])
        .iter()
        .enumerate()
    {
        if !selection.catalog[offset + i].runtime_built() {
            continue;
        }
        let d_arr = p
            .get("dims")
            .and_then(Value::as_arr)
            .ok_or_else(|| anyhow::anyhow!("missing dims"))?;
        if d_arr.len() != 3 {
            bail!("invalid dims");
        }
        let dims = [
            f32_checked(d_arr[0].as_f64().unwrap_or(f64::NAN))?,
            f32_checked(d_arr[1].as_f64().unwrap_or(f64::NAN))?,
            f32_checked(d_arr[2].as_f64().unwrap_or(f64::NAN))?,
        ];
        let ptr = parse_transform_val(p)?;
        let qf = query_frame(&inst_tr, Some(&ptr))?;
        let stretch = qf.rotation.iter().flat_map(|c| c.iter()).map(|&v| v * v);
        let stretch = fsum(stretch).sqrt();
        let kind = p.get("kind").and_then(Value::as_str).unwrap_or("");
        let (local_tris, proxy_err) =
            analytic_proxy(kind, dims, tolerance / (16.0 * 1.0_f64.max(stretch)))?;
        let radius = if kind == "box" {
            norm3(dims)
        } else if kind == "sphere" {
            dims[0]
        } else {
            fmath_exact::hypot(&[dims[0], dims[1] / 2.0])
        };
        let bound = proxy_err * stretch
            + qf.rotation_error_per_unit * radius
            + qf.translation_error_m
            + 1e-10 * 1.0_f64.max(radius);
        let qtr = Transform3 {
            rotation: qf.rotation,
            translation: qf.translation,
        };
        for tri in local_tris {
            triangles.push([
                placed(tri[0], &qtr),
                placed(tri[1], &qtr),
                placed(tri[2], &qtr),
            ]);
        }
        worst = worst.max(bound);
        frames.push(ProxyFrame::Prim(Box::new(ProxyFramePrim {
            body: p.get("name").cloned().unwrap_or(Value::Null),
            primitive_index: i as i64,
            radius_m: radius,
            proxy_local_error_m: proxy_err,
            error_m: bound,
            query_frame: qf.to_receipt(),
        })));
        if triangles.len() > 1_000_000 {
            bail!("complete active collision proxy work limit");
        }
    }
    let Some(result) = surface_from_triangles(&triangles)? else {
        bail!("no actual active collision surface");
    };
    Ok((result, worst.next_up(), selection.catalog, frames))
}

struct GroupContext {
    proxy: Arc<Surface>,
    potential: Arc<Surface>,
    covered: Arc<Surface>,
    draws: Vec<DrawSurfaceRecord>,
    catalog: Vec<BodyCatalogRow>,
    frames: Vec<ProxyFrame>,
    error: f64,
    stretch: f64,
    lifetime: ContactLifetime,
    placement_bounds: Vec<PlacementBoundRow>,
    placement_ids: Vec<[usize; 2]>,
    domain_instances_sha256: String,
    worst_query_frame: Option<WorstQueryFrame>,
    proxy_error: f64,
}

fn group_context(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    paths: &[PathBuf],
    tolerance: f64,
) -> Result<GroupContext> {
    let inst = reference
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?
        .clone();
    let src_inst = source
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing source instance"))?
        .clone();
    let (Some(geometry), _) = reference.resolve(&inst)? else {
        bail!("missing reference geometry");
    };
    let (Some(src_geom), _) = source.resolve(&src_inst)? else {
        bail!("missing source geometry");
    };
    let policy = reference.collision_policy_typed(&inst)?;
    if source.collision_identity(&src_geom)? != reference.collision_identity(&geometry)? {
        bail!("absolute contact source collision differs");
    }
    if source.collision_policy_typed(&src_inst)? != policy {
        bail!("absolute contact source body policy differs");
    }

    let wanted: Vec<Option<PathBuf>> = paths.iter().cloned().map(Some).collect();
    let mut members: Vec<InstanceId> = Vec::new();
    let skip = |e: anyhow::Error| -> Result<()> {
        if e.is::<MissingClass>() {
            Ok(())
        } else {
            Err(e)
        }
    };
    for &(key, ref instance) in &reference.instances {
        let rg = match reference.resolve(instance) {
            Ok((g, _)) => g,
            Err(e) => {
                skip(e)?;
                continue;
            }
        };
        if rg.as_ref() != Some(&geometry) || reference.collision_policy_typed(instance)? != policy {
            continue;
        }
        let Some(other) = source.get_instance(key) else {
            continue;
        };
        let sg = match source.resolve(other) {
            Ok((g, _)) => g,
            Err(e) => {
                skip(e)?;
                continue;
            }
        };
        let Some(sg) = sg.filter(|g| *g == src_geom) else {
            continue;
        };
        if source.collision_policy_typed(other)? != policy {
            continue;
        }
        let variants = source.render_states(&sg, Some(other));
        if !variants.values().any(|v| v == &wanted) {
            continue;
        }
        if other != instance {
            bail!("matching contact placement differs from corrected reference");
        }
        members.push(key);
    }
    if !members.contains(&identity) {
        bail!("absolute contact instance absent from exhaustive group");
    }

    let mut local_scene = reference.clone();
    let mut identity_inst = inst.clone();
    if let Value::Obj(ref mut entries) = identity_inst {
        for (k, v) in entries.iter_mut() {
            if k == "rotation" {
                *v = Value::Arr(vec![
                    Value::Arr(vec![
                        Value::Float(1.0),
                        Value::Float(0.0),
                        Value::Float(0.0),
                    ]),
                    Value::Arr(vec![
                        Value::Float(0.0),
                        Value::Float(1.0),
                        Value::Float(0.0),
                    ]),
                    Value::Arr(vec![
                        Value::Float(0.0),
                        Value::Float(0.0),
                        Value::Float(1.0),
                    ]),
                ]);
            } else if k == "translation" {
                *v = Value::Arr(vec![
                    Value::Float(0.0),
                    Value::Float(0.0),
                    Value::Float(0.0),
                ]);
            }
        }
    }
    local_scene.set_instance(identity, identity_inst);
    let (proxy, proxy_error, catalog, frames) = proxy_surface(&local_scene, identity, tolerance)?;
    let (pot_opt, cov_opt, draws) = draw_surfaces(source, paths)?;
    let (Some(potential), Some(covered)) = (pot_opt, cov_opt) else {
        bail!("absolute contact lacks guaranteed drawn art");
    };
    let mut extent = 1.0_f64;
    for p in &potential.vertices {
        for &v in p {
            extent = extent.max(v.abs());
        }
    }
    let collision = reference.collisions[&geometry].1.clone();
    let prims = collision
        .get("prims")
        .and_then(Value::as_arr)
        .unwrap_or(&[]);

    let mut bounds_rows = Vec::new();
    let mut worst_error = 0.0_f64;
    let mut stretch_max = 1.0_f64;
    let mut raw_inputs = Vec::new();
    let mut lifetimes: Option<ContactLifetime> = None;
    let mut worst_frame: Option<WorstQueryFrame> = None;

    for &key in &members {
        let a = reference.get_instance(key).unwrap().clone();
        let b = source.get_instance(key).unwrap().clone();
        let lr = reference.borrow_lifetime_typed(&a);
        let ls = source.borrow_lifetime_typed(&b);
        if !lr.eligible || !ls.eligible {
            bail!("contact group contains an unproved lifetime");
        }
        if camera_descriptor_typed(source, &b)?.can_fade {
            bail!("contact group contains camera-fadable source art");
        }
        let life = ContactLifetime {
            reference: lr,
            source: ls,
        };
        let life_val = Value::parse(&json::to_string(&life, Style::compact())?)?;
        lifetimes = Some(life);
        let tra = parse_transform_val(&a)?;
        let trb = parse_transform_val(&b)?;
        require_rigid(&tra)?;
        require_rigid(&trb)?;
        let mut cols = [[0.0_f64; 3]; 3];
        for c in 0..3 {
            for r in 0..3 {
                cols[c][r] = f32_checked(tra.rotation[c][r])?;
            }
        }
        let mut max_gram = 0.0_f64;
        for i in 0..3 {
            let s = fsum((0..3).map(|j| v_dot(cols[i], cols[j]).abs()));
            max_gram = max_gram.max(s);
        }
        let stretch = 1.0_f64.max(max_gram.sqrt() + 1e-12);
        stretch_max = stretch_max.max(stretch);

        let mut body_error = 0.0_f64;
        let mut body_at: Option<(Value, QueryFrameReceipt)> = None;
        for frame in &frames {
            let prim_tr = match frame.primitive_index() {
                Some(idx) => Some(parse_transform_val(&prims[idx as usize])?),
                None => None,
            };
            let actual = query_frame(&tra, prim_tr.as_ref())?;
            let err =
                actual.rotation_error_per_unit * frame.radius_m() + actual.translation_error_m;
            if err >= body_error {
                body_error = err;
                body_at = Some((frame.body().clone(), actual.to_receipt()));
            }
        }
        let mut row_sum = 0.0_f64;
        for r in 0..3 {
            row_sum = row_sum.max(fsum(cols.iter().map(|col| col[r].abs())));
        }
        let max_tr = f32_checked(tra.translation[0])?
            .abs()
            .max(f32_checked(tra.translation[1])?.abs())
            .max(f32_checked(tra.translation[2])?.abs());
        let draw_error = (32.0 * 2.0_f64.powi(-23) * (row_sum * extent + max_tr + 1.0)).next_up();
        let error = body_error + proxy_error * stretch + draw_error;
        let id_arr = [key.0, key.1];
        if error >= worst_error {
            worst_error = error;
            if let Some((body, qf)) = body_at {
                worst_frame = Some(WorstQueryFrame {
                    identity: id_arr,
                    body,
                    query_frame: qf,
                });
            }
        }
        bounds_rows.push(PlacementBoundRow {
            identity: id_arr,
            stretch_upper: stretch,
            query_error_m: body_error,
            draw_error_m: draw_error,
            combined_error_m: error,
        });
        raw_inputs.push(Value::Arr(vec![
            Value::Arr(vec![Value::Int(key.0 as i64), Value::Int(key.1 as i64)]),
            a,
            b,
            life_val,
        ]));
    }
    let placement_ids: Vec<[usize; 2]> = members.iter().map(|&(o, i)| [o, i]).collect();
    let domain_sha = digest_val(&Value::Arr(raw_inputs))?;
    Ok(GroupContext {
        proxy,
        potential,
        covered,
        draws,
        catalog,
        frames,
        error: worst_error,
        stretch: stretch_max,
        lifetime: lifetimes.ok_or_else(|| anyhow::anyhow!("empty contact group"))?,
        placement_bounds: bounds_rows,
        placement_ids,
        domain_instances_sha256: domain_sha,
        worst_query_frame: worst_frame,
        proxy_error,
    })
}

pub fn absolute_contact(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    paths: &[PathBuf],
    tolerance: f64,
    max_cells: usize,
) -> AbsoluteContactReceipt {
    let mut domain_catalog: Option<(Vec<BodyCatalogRow>, bool)> = None;
    let res: Result<AbsoluteContactReceipt> = (|| {
        let a = reference
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?
            .clone();
        let b = source
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing source instance"))?
            .clone();
        let lr = reference.borrow_lifetime_typed(&a);
        let ls = source.borrow_lifetime_typed(&b);
        if !lr.eligible || !ls.eligible {
            bail!("absolute contact requires static lifetime in reference and source");
        }
        if camera_descriptor_typed(source, &b)?.can_fade {
            bail!("absolute contact cannot borrow a camera-hidden own surface");
        }
        let inventory = ContactSurface::build(reference, identity, false)?.catalog;
        let identical = inventory
            .iter()
            .filter(|r| r.runtime_built())
            .all(|r| r.soldier() == r.ordnance());
        domain_catalog = Some((inventory, identical));
        if !identical {
            bail!("soldier and ordnance contact domains differ; a union cannot prove either layer");
        }
        let (Some(geometry), _) = reference.resolve(&a)? else {
            bail!("missing geometry");
        };
        let mut path_sig = String::new();
        for p in paths {
            let meta = fs::metadata(p)?;
            let mns = fmath_exact::mtime_ns(&meta);
            path_sig.push_str(&format!("{}|{mns}|{};", p.display(), meta.len()));
        }
        let cache_key = format!(
            "{}|{:?}|{}|{path_sig}|{tolerance}|{max_cells}",
            geometry,
            reference.collision_identity(&geometry)?,
            digest_any(&reference.collision_policy_typed(&a)?)?
        );
        if let Some(hit) = source.contact_group_cache.get(&cache_key) {
            return Ok(hit.clone());
        }
        let ctx = group_context(reference, source, identity, paths, tolerance)?;
        let budget = (tolerance - ctx.error) / ctx.stretch;
        if budget <= 0.0 {
            bail!("query/analytic/draw bounds consume absolute contact budget");
        }
        let forward = art_certificate_typed(&ctx.proxy, &*ctx.covered, budget, max_cells)?;
        let reverse = art_certificate_typed(&ctx.potential, &*ctx.proxy, budget, max_cells)?;
        let passed = forward.status == "pass" && reverse.status == "pass";
        let cat_sha = digest_any(&ctx.catalog)?;
        let residual_upper = if passed {
            let fu = forward.certified_upper_m.flatten().unwrap_or(f64::INFINITY);
            let ru = reverse.certified_upper_m.flatten().unwrap_or(f64::INFINITY);
            Some(fu.max(ru) * ctx.stretch + ctx.error)
        } else {
            None
        };
        let full = AbsoluteContactReceipt::Full(Box::new(AbsoluteContactFull {
            method: "absolute_active_contact_bound".to_string(),
            status: if passed { "pass" } else { "unmeasured" }.to_string(),
            complete: passed,
            body_basis: BODY_BASIS.to_string(),
            body_catalog: ctx.catalog,
            query_domains_identical: true,
            query_domains: vec!["soldier".to_string(), "ordnance".to_string()],
            domain_relation: "identical_runtime_body_membership".to_string(),
            collision_to_art: forward,
            art_to_collision: reverse,
            numeric_guard_m: ctx.error,
            stretch_upper: ctx.stretch,
            lifetime: ctx.lifetime,
            query_frames: "outward_f32_all_query_frame_intervals_v2".to_string(),
            camera_fade_absent: true,
            body_catalog_sha256: cat_sha,
            draws: ctx.draws,
            analytic_proxy_error_m: ctx.proxy_error,
            query_frame_evidence: ctx.frames,
            placement_bounds: ctx.placement_bounds,
            placement_ids: ctx.placement_ids,
            domain_instances_sha256: ctx.domain_instances_sha256,
            worst_query_frame: ctx.worst_query_frame,
            residual_increase_certified_upper_m: residual_upper,
            reason: (!passed).then(|| {
                "absolute contact bound unresolved; this does not prove a regression over PS2"
                    .to_string()
            }),
            reference_art_attempt: None,
        }));
        source.contact_group_cache.insert(cache_key, full.clone());
        Ok(full)
    })();
    match res {
        Ok(v) => v,
        Err(exc) => match domain_catalog {
            Some((body_catalog, query_domains_identical)) => {
                AbsoluteContactReceipt::DomainFail(AbsoluteContactDomainFail {
                    method: "absolute_active_contact_bound".to_string(),
                    status: "unmeasured".to_string(),
                    complete: false,
                    body_basis: BODY_BASIS.to_string(),
                    body_catalog,
                    query_domains_identical,
                    query_domains: vec!["soldier".to_string(), "ordnance".to_string()],
                    domain_relation: "identical_runtime_body_membership".to_string(),
                    reason: exc.to_string(),
                })
            }
            None => AbsoluteContactReceipt::EarlyFail(AbsoluteContactEarlyFail {
                method: "absolute_active_contact_bound".to_string(),
                status: "unmeasured".to_string(),
                complete: false,
                body_basis: BODY_BASIS.to_string(),
                reason: exc.to_string(),
            }),
        },
    }
}

pub fn contact_problems(receipt: &Value, tolerance: f64) -> Vec<String> {
    let qd_ok = receipt
        .get("query_domains")
        .and_then(Value::as_arr)
        .is_some_and(|a| {
            a.len() == 2 && a[0].as_str() == Some("soldier") && a[1].as_str() == Some("ordnance")
        });
    if receipt.get("status").and_then(Value::as_str) != Some("pass")
        || receipt.get("complete").and_then(Value::as_bool) != Some(true)
        || receipt.get("body_basis").and_then(Value::as_str) != Some(BODY_BASIS)
        || receipt.get("query_frames").and_then(Value::as_str)
            != Some("outward_f32_all_query_frame_intervals_v2")
        || receipt.get("camera_fade_absent").and_then(Value::as_bool) != Some(true)
        || receipt
            .get("query_domains_identical")
            .and_then(Value::as_bool)
            != Some(true)
        || !qd_ok
        || receipt.get("domain_relation").and_then(Value::as_str)
            != Some("identical_runtime_body_membership")
    {
        return vec!["incomplete absolute active contact proof".to_string()];
    }
    let guard = receipt.get("numeric_guard_m").and_then(Value::as_f64);
    let upper = receipt
        .get("residual_increase_certified_upper_m")
        .and_then(Value::as_f64);
    let stretch = receipt.get("stretch_upper").and_then(Value::as_f64);
    let (Some(guard), Some(upper), Some(stretch)) = (guard, upper, stretch) else {
        return vec!["invalid absolute contact bound/float guard".to_string()];
    };
    if !guard.is_finite()
        || !(0.0 <= guard && guard < tolerance)
        || !upper.is_finite()
        || upper > tolerance
        || !stretch.is_finite()
        || stretch < 1.0
    {
        return vec!["invalid absolute contact bound/float guard".to_string()];
    }
    let catalog = receipt.get("body_catalog").and_then(Value::as_arr);
    let life = receipt.get("lifetime");
    let draws = receipt.get("draws").and_then(Value::as_arr);
    let qfe = receipt.get("query_frame_evidence").and_then(Value::as_arr);
    let life_ok = life.and_then(Value::as_obj).is_some_and(|e| {
        let keys: BTreeSet<&str> = e.iter().map(|(k, _)| k.as_str()).collect();
        let exp: BTreeSet<&str> = ["reference", "source"].into_iter().collect();
        keys == exp
            && e.iter().all(|(_, v)| {
                v.get("eligible").and_then(Value::as_bool) == Some(true)
                    && v.get("class_inputs_sha256")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.len() == 64)
                    && v.get("class_files")
                        .and_then(Value::as_i64)
                        .is_some_and(|n| n >= 1)
            })
    });
    let cat_ok = catalog.is_some_and(|c| {
        !c.is_empty()
            && digest_val(&Value::Arr(c.to_vec())).ok().as_deref()
                == receipt.get("body_catalog_sha256").and_then(Value::as_str)
            && c.iter()
                .any(|r| r.get("runtime_built").and_then(Value::as_bool) == Some(true))
            && c.iter().all(|r| {
                let s = r.get("soldier").and_then(Value::as_bool);
                let o = r.get("ordnance").and_then(Value::as_bool);
                let rb = r.get("runtime_built").and_then(Value::as_bool);
                matches!((s, o, rb), (Some(s), Some(o), Some(rb)) if !rb || s == o)
            })
    });
    if !cat_ok || !life_ok || draws.is_none_or(|d| d.is_empty()) || qfe.is_none_or(|q| q.is_empty())
    {
        return vec!["missing actual collision, draw or lifetime domain evidence".to_string()];
    }
    let placements = receipt.get("placement_bounds").and_then(Value::as_arr);
    let ids = receipt.get("placement_ids").and_then(Value::as_arr);
    let p_ok = match (placements, ids) {
        (Some(p), Some(id_list)) if !p.is_empty() => {
            let p_ids: Vec<Value> = p
                .iter()
                .map(|r| r.get("identity").cloned().unwrap_or(Value::Null))
                .collect();
            let mut seen = BTreeSet::new();
            let uniq = id_list.iter().all(|v| {
                v.as_arr()
                    .is_some_and(|a| a.len() == 2 && seen.insert((a[0].as_i64(), a[1].as_i64())))
            });
            p_ids == id_list
                && uniq
                && receipt
                    .get("domain_instances_sha256")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.len() == 64)
                && p.iter().all(|r| {
                    let ce = r.get("combined_error_m").and_then(Value::as_f64);
                    let st = r.get("stretch_upper").and_then(Value::as_f64);
                    ce.is_some_and(|v| (0.0..=guard).contains(&v))
                        && st.is_some_and(|v| (1.0..=stretch).contains(&v))
                })
        }
        _ => false,
    };
    if !p_ok {
        return vec!["missing all-placement contact domain bounds".to_string()];
    }
    let Some(proxy) = receipt
        .get("analytic_proxy_error_m")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v >= 0.0)
    else {
        return vec!["invalid analytic proxy error bound".to_string()];
    };
    for row in placements.unwrap() {
        let qe = row.get("query_error_m").and_then(Value::as_f64);
        let de = row.get("draw_error_m").and_then(Value::as_f64);
        let ce = row.get("combined_error_m").and_then(Value::as_f64);
        let st = row.get("stretch_upper").and_then(Value::as_f64);
        let ok = matches!((qe, de, ce, st), (Some(qe), Some(de), Some(ce), Some(st))
            if qe.is_finite() && qe >= 0.0 && de.is_finite() && de >= 0.0 && ce >= qe + proxy * st + de);
        if !ok {
            return vec![
                "contact placement error components exceed the reported guard".to_string(),
            ];
        }
    }
    let sub_budget = (tolerance - guard) / stretch;
    let mut probs = Vec::new();
    for name in ["collision_to_art", "art_to_collision"] {
        probs.extend(certificate_problems(
            receipt.get(name).unwrap_or(&Value::Null),
            sub_budget,
        ));
    }
    probs
}

#[allow(clippy::too_many_arguments)]
pub fn supplement_states(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    source_states: &BTreeMap<String, Vec<Option<PathBuf>>>,
    proofs: &BTreeMap<String, Value>,
    opacity_pass: &BTreeMap<String, bool>,
    tolerance: f64,
    max_cells: usize,
) -> BTreeMap<String, Value> {
    let mut result = proofs.clone();
    for (state, proof) in proofs {
        let proof_pass = proof.get("status").and_then(Value::as_str) == Some("pass");
        let op_pass = opacity_pass.get(state).copied().unwrap_or(false);
        if proof_pass && op_pass {
            continue;
        }
        let paths_opt = source_states.get(state).unwrap_or(&source_states["model"]);
        if paths_opt.iter().any(|p| p.is_none()) {
            continue;
        }
        let paths: Vec<PathBuf> = paths_opt.iter().map(|p| p.clone().unwrap()).collect();
        let abs = absolute_contact(reference, source, identity, &paths, tolerance, max_cells);
        if abs.status() == "pass" {
            let mut merged = abs.to_value();
            if let Value::Obj(ref mut e) = merged {
                e.push(("reference_art_attempt".to_string(), proof.clone()));
            }
            result.insert(state.clone(), merged);
        } else {
            let mut merged = proof.clone();
            if let Value::Obj(ref mut e) = merged {
                e.push(("absolute_contact_attempt".to_string(), abs.to_value()));
            }
            result.insert(state.clone(), merged);
        }
    }
    result
}
