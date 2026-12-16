//! Fast ordinary-float active-contact probe against PS2.

use crate::alignment::collision_check::REQUIRED_MAPS;
use crate::alignment::contact::{
    draw_surfaces, layer_bodies, parse_collision_props, DrawSurfaceRecord,
};
use crate::alignment::fingerprint::safe_child;
use crate::alignment::fmath_exact;
use crate::alignment::known::{default_known_path, load_known_rows};
use crate::alignment::scene::{load_surface, parse_transform_val, InstanceId, Scene};
use crate::alignment::surface::{
    placed, primitive_distance_val, primitive_samples_val, require_rigid, surface_samples, Surface,
    Vec3,
};
use crate::json::{self, value::Value, Style};
use crate::util;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const MARGIN_M: f64 = 0.01;
pub const PROBE_METHOD: &str = "ordinary_float_active_contact_samples";

fn file_sha256(path: &Path) -> Result<String> {
    crate::util::sha256_file(path)
}

pub(crate) fn vec3_val(p: Vec3) -> Value {
    Value::Arr(vec![
        Value::Float(p[0]),
        Value::Float(p[1]),
        Value::Float(p[2]),
    ])
}

pub(crate) fn val_to_vec3(v: &Value) -> Option<Vec3> {
    let arr = v.as_arr()?;
    if arr.len() != 3 {
        return None;
    }
    Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?])
}

fn to_value<T: Serialize>(v: &T) -> Value {
    Value::parse(&json::to_string(v, Style::compact().allow_nan()).unwrap()).unwrap()
}

#[derive(Clone)]
pub struct LayerContact {
    pub mesh: Option<Arc<Surface>>,
    pub primitives: Vec<Value>,
}

impl LayerContact {
    pub fn build(scene: &Scene, instance: &Value, layer: &str) -> Result<Self> {
        let cls = scene.resolve_class(instance)?;
        let (geom_opt, _) = scene.resolve(instance)?;
        let base = cls
            .get("base")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(geometry) = geom_opt else {
            return Ok(Self {
                mesh: None,
                primitives: Vec::new(),
            });
        };
        if !scene.collisions.contains_key(&geometry) || base == "trap" {
            return Ok(Self {
                mesh: None,
                primitives: Vec::new(),
            });
        }
        let (folder, entry) = &scene.collisions[&geometry];
        let has_glb = entry
            .get("glb")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        let prims = entry.get("prims").and_then(Value::as_arr).unwrap_or(&[]);
        let mut bodies: Vec<(String, u8)> = Vec::new();
        if has_glb {
            bodies.push(("collisionmesh".to_string(), 0));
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
            bodies.push((name, mask_f as u8));
        }
        let props = parse_collision_props(cls);
        let active = layer_bodies(&bodies, &props, layer);
        let offset = usize::from(has_glb);
        let mesh = if has_glb && active[0] {
            let rel = entry.get("glb").unwrap().as_str().unwrap();
            Some(load_surface(&safe_child(folder, rel)?)?)
        } else {
            None
        };
        let mut primitives = Vec::new();
        for (i, p) in prims.iter().enumerate() {
            if !active[offset + i] {
                continue;
            }
            let kind = p.get("kind").and_then(Value::as_str).unwrap_or("");
            if !matches!(kind, "box" | "sphere" | "cylinder") {
                bail!("unsupported active collision primitive");
            }
            primitives.push(p.clone());
        }
        Ok(Self { mesh, primitives })
    }

    pub fn points(&self, count: usize) -> Result<Vec<Vec3>> {
        let mut pts = match &self.mesh {
            Some(m) => surface_samples(m, count)?,
            None => Vec::new(),
        };
        for prim in &self.primitives {
            pts.extend(primitive_samples_val(prim)?);
        }
        Ok(pts)
    }

    pub fn distance(&self, point: Vec3) -> Result<f64> {
        let mut best = f64::INFINITY;
        let mut any = false;
        if let Some(m) = &self.mesh {
            best = best.min(m.distance(point));
            any = true;
        }
        for p in &self.primitives {
            best = best.min(primitive_distance_val(point, p)?);
            any = true;
        }
        if !any {
            bail!("no active contact surface");
        }
        Ok(best)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ProbeWitness {
    pub(crate) point: Vec3,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ps2_point: Option<Vec3>,
    pub(crate) ps2_residual_m: f64,
    pub(crate) source_residual_m: f64,
    pub(crate) extra_gap_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReachableWorst {
    #[serde(flatten)]
    pub(crate) witness: ProbeWitness,
    pub world_point: Vec3,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OverallWorst {
    #[serde(flatten)]
    pub(crate) witness: ProbeWitness,
    pub world_point: Vec3,
    pub in_playable_boundary: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerNoContact {
    pub status: String,
    pub samples: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerUnknown {
    pub status: String,
    pub samples: i64,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerMeasured {
    pub status: String,
    pub samples: i64,
    pub(crate) worst: ProbeWitness,
    pub(crate) collision_to_art: Option<ProbeWitness>,
    pub(crate) art_to_collision: Option<ProbeWitness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LayerResult {
    NoContact(LayerNoContact),
    Unknown(LayerUnknown),
    Measured(Box<LayerMeasured>),
}

impl LayerResult {
    pub fn status(&self) -> &str {
        match self {
            LayerResult::NoContact(x) => &x.status,
            LayerResult::Unknown(x) => &x.status,
            LayerResult::Measured(x) => &x.status,
        }
    }

    #[cfg(test)]
    pub fn samples(&self) -> i64 {
        match self {
            LayerResult::NoContact(x) => x.samples,
            LayerResult::Unknown(x) => x.samples,
            LayerResult::Measured(x) => x.samples,
        }
    }

    #[cfg(test)]
    pub fn worst_extra_gap_m(&self) -> Option<f64> {
        match self {
            LayerResult::Measured(x) => Some(x.worst.extra_gap_m),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ProbeStateLayers {
    soldier: LayerResult,
    ordnance: LayerResult,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ProbeStateRow {
    layers: ProbeStateLayers,
    reference_draws: Vec<DrawSurfaceRecord>,
    source_draws: Vec<DrawSurfaceRecord>,
    reference_model_sha256: Vec<String>,
    source_model_sha256: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProbeMapRow {
    pub source: String,
    pub map: String,
    pub placements: i64,
    pub extra_source_placements: Vec<[usize; 2]>,
    pub counts: BTreeMap<String, i64>,
    pub objects: Vec<Value>,
    pub reachable_worst: Option<ReachableWorst>,
    pub reachable_gap_max_m: Option<f64>,
}

#[derive(Serialize)]
struct ProbeMapErrorRow {
    source: String,
    map: String,
    placements: i64,
    counts: BTreeMap<String, i64>,
    objects: Vec<Value>,
    reason: String,
}

#[derive(Serialize)]
struct ProbeCompactRow {
    source: String,
    map: String,
    before_gap_m: Value,
    after_gap_m: Value,
    before_extra_m: Value,
    after_extra_m: Value,
    counts: Value,
    worst_location: Value,
}

#[derive(Serialize)]
struct ProbeReport {
    schema: i64,
    method: String,
    margin_m: f64,
    samples_per_surface: i64,
    geometry_selection: Vec<String>,
    scope: String,
    coverage: String,
    reference: String,
    source_paths: Value,
    instrument_sha256: String,
    known_candidates: Vec<Value>,
    per_map: Vec<ProbeCompactRow>,
    maps: Vec<Value>,
}

fn peak_witness<'a>(vals: impl Iterator<Item = &'a ProbeWitness>) -> Option<&'a ProbeWitness> {
    let mut best: Option<&'a ProbeWitness> = None;
    for w in vals {
        if best.is_none_or(|b| w.extra_gap_m > b.extra_gap_m) {
            best = Some(w);
        }
    }
    best
}

pub(crate) fn measure_layer(
    contact: &LayerContact,
    reference_art: Option<&Surface>,
    source_covered: Option<&Surface>,
    source_potential: Option<&Surface>,
    count: usize,
) -> Result<(LayerResult, Vec<ProbeWitness>)> {
    let points = contact.points(count)?;
    if points.is_empty() {
        return Ok((
            LayerResult::NoContact(LayerNoContact {
                status: "no_active_contact".to_string(),
                samples: 0,
            }),
            Vec::new(),
        ));
    }
    let (Some(ref_art), Some(src_cov), Some(src_pot)) =
        (reference_art, source_covered, source_potential)
    else {
        return Ok((
            LayerResult::Unknown(LayerUnknown {
                status: "unknown".to_string(),
                samples: points.len() as i64,
                reason: "no guaranteed drawn surface".to_string(),
            }),
            Vec::new(),
        ));
    };
    let mut forward = Vec::with_capacity(points.len());
    for p in points {
        let baseline = ref_art.distance(p);
        let candidate = src_cov.distance(p);
        forward.push(ProbeWitness {
            point: p,
            ps2_point: None,
            ps2_residual_m: baseline,
            source_residual_m: candidate,
            extra_gap_m: candidate - baseline,
        });
    }
    let mut reverse = Vec::new();
    for p in surface_samples(src_pot, count)? {
        let (_, closest) = ref_art.closest(p);
        let baseline = contact.distance(closest)?;
        let candidate = contact.distance(p)?;
        reverse.push(ProbeWitness {
            point: p,
            ps2_point: Some(closest),
            ps2_residual_m: baseline,
            source_residual_m: candidate,
            extra_gap_m: candidate - baseline,
        });
    }
    let n_samples = (forward.len() + reverse.len()) as i64;
    let fwd_peak = peak_witness(forward.iter()).cloned();
    let rev_peak = peak_witness(reverse.iter()).cloned();
    let mut all = forward;
    all.extend(reverse);
    let worst = peak_witness(all.iter()).unwrap().clone();
    let st = if worst.extra_gap_m > MARGIN_M {
        "offender"
    } else {
        "sample_clear"
    };
    Ok((
        LayerResult::Measured(Box::new(LayerMeasured {
            status: st.to_string(),
            samples: n_samples,
            worst,
            collision_to_art: fwd_peak,
            art_to_collision: rev_peak,
            reason: None,
        })),
        all,
    ))
}

#[derive(Clone)]
struct ProbeStateCache {
    layers: BTreeMap<String, (LayerResult, Vec<ProbeWitness>)>,
    reference_draws: Vec<DrawSurfaceRecord>,
    source_draws: Vec<DrawSurfaceRecord>,
    reference_model_sha256: Vec<String>,
    source_model_sha256: Vec<String>,
}

pub fn measure_map(
    reference_root: &Path,
    source_root: &Path,
    key: &str,
    source_name: &str,
    samples: usize,
    wanted: &[String],
) -> Result<ProbeMapRow> {
    let mut reference = Scene::load(reference_root, key, true)?;
    let mut source = Scene::load(source_root, key, false)?;
    let mut rows: Vec<Value> = Vec::new();
    let mut cache: HashMap<(Vec<String>, Vec<String>, String, String), ProbeStateCache> =
        HashMap::new();
    let mut best_rw: Option<ReachableWorst> = None;
    let mut best_rw_val = f64::NEG_INFINITY;
    let mut max_rg: Option<f64> = None;

    let ref_instances = reference.instances.clone();
    for (identity, instance) in ref_instances {
        let mut geometry_opt: Option<String> = None;
        match reference.resolve(&instance) {
            Ok((g, _)) => {
                if !wanted.is_empty() && g.as_ref().is_none_or(|gn| !wanted.iter().any(|w| w == gn))
                {
                    continue;
                }
                geometry_opt = g;
            }
            Err(_) => {
                if !wanted.is_empty() {
                    continue;
                }
            }
        }
        let mut row = Value::obj([
            (
                "layer",
                Value::Str(reference.layer_names[identity.0].clone()),
            ),
            ("layer_ordinal", Value::Int(identity.0 as i64)),
            ("index", Value::Int(identity.1 as i64)),
            ("name", instance.get("name").cloned().unwrap_or(Value::Null)),
            (
                "geometry",
                geometry_opt
                    .as_ref()
                    .map_or(Value::Null, |g| Value::Str(g.clone())),
            ),
            (
                "translation",
                instance.get("translation").cloned().unwrap_or(Value::Null),
            ),
        ]);
        let step: Result<()> = (|| {
            let other = source
                .get_instance(identity)
                .ok_or_else(|| anyhow::anyhow!("missing source placement"))?
                .clone();
            let tr = parse_transform_val(&instance)?;
            require_rigid(&tr)?;
            if instance != other {
                bail!("source placement differs from PS2");
            }
            let (src_geom_opt, _) = source.resolve(&other)?;
            let pol_ref = reference.collision_policy_typed(&instance)?;
            let pol_src = source.collision_policy_typed(&other)?;
            let cid_ref = match &geometry_opt {
                Some(g) => reference.collision_identity(g)?,
                None => None,
            };
            let cid_src = match &src_geom_opt {
                Some(g) => source.collision_identity(g)?,
                None => None,
            };
            if pol_ref != pol_src || cid_ref != cid_src {
                bail!("source collision or layer policy differs from PS2");
            }
            let Some(geometry) = geometry_opt else {
                row.set("status", Value::Str("no_render_geometry".to_string()));
                return Ok(());
            };
            let src_geom = src_geom_opt.unwrap();
            let states = reference.render_states(&geometry, Some(&instance));
            let src_states = source.render_states(&src_geom, Some(&other));
            row.set("collision_sha256", cid_ref.map_or(Value::Null, Value::Str));
            let all_states: BTreeSet<String> =
                states.keys().chain(src_states.keys()).cloned().collect();
            let mut state_rows: BTreeMap<String, ProbeStateRow> = BTreeMap::new();
            let mut observations: Vec<ProbeWitness> = Vec::new();
            let pol_str = json::to_string(&pol_ref, Style::compact())?;
            for state in all_states {
                let a = states.get(&state).unwrap_or(&states["model"]);
                let b = src_states.get(&state).unwrap_or(&src_states["model"]);
                if a.iter().any(|p| p.is_none()) || b.iter().any(|p| p.is_none()) {
                    bail!("missing configured draw model");
                }
                let ap: Vec<PathBuf> = a.iter().map(|p| p.clone().unwrap()).collect();
                let bp: Vec<PathBuf> = b.iter().map(|p| p.clone().unwrap()).collect();
                let ckey = (
                    ap.iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    bp.iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    geometry.clone(),
                    pol_str.clone(),
                );
                if !cache.contains_key(&ckey) {
                    let (_, baseline, ref_draws) = draw_surfaces(&mut reference, &ap)?;
                    let (potential, covered, draws) = draw_surfaces(&mut source, &bp)?;
                    let mut layers = BTreeMap::new();
                    let partial = ref_draws
                        .iter()
                        .chain(draws.iter())
                        .any(|r| r.coverage.iter().any(|c| c == "partial"));
                    for lname in ["soldier", "ordnance"] {
                        let contact = LayerContact::build(&reference, &instance, lname)?;
                        let (mut lr, lw) = measure_layer(
                            &contact,
                            baseline.as_deref(),
                            covered.as_deref(),
                            potential.as_deref(),
                            samples,
                        )?;
                        if partial {
                            if let LayerResult::Measured(ref mut m) = lr {
                                if m.status != "no_active_contact" && m.status != "unknown" {
                                    m.status = "unknown".to_string();
                                    m.reason = Some(
                                        "partial alpha coverage needs a visible-surface check; numeric candidates retained"
                                            .to_string(),
                                    );
                                }
                            }
                        }
                        layers.insert(lname.to_string(), (lr, lw));
                    }
                    let mut r_shas = Vec::new();
                    for p in &ap {
                        r_shas.push(file_sha256(p)?);
                    }
                    let mut s_shas = Vec::new();
                    for p in &bp {
                        s_shas.push(file_sha256(p)?);
                    }
                    cache.insert(
                        ckey.clone(),
                        ProbeStateCache {
                            layers,
                            reference_draws: ref_draws,
                            source_draws: draws,
                            reference_model_sha256: r_shas,
                            source_model_sha256: s_shas,
                        },
                    );
                }
                let res = &cache[&ckey];
                let (soldier_lr, soldier_lw) = &res.layers["soldier"];
                let (ordnance_lr, ordnance_lw) = &res.layers["ordnance"];
                observations.extend(soldier_lw.iter().cloned());
                observations.extend(ordnance_lw.iter().cloned());
                state_rows.insert(
                    state,
                    ProbeStateRow {
                        layers: ProbeStateLayers {
                            soldier: soldier_lr.clone(),
                            ordnance: ordnance_lr.clone(),
                        },
                        reference_draws: res.reference_draws.clone(),
                        source_draws: res.source_draws.clone(),
                        reference_model_sha256: res.reference_model_sha256.clone(),
                        source_model_sha256: res.source_model_sha256.clone(),
                    },
                );
            }
            let layer_statuses: Vec<&str> = state_rows
                .values()
                .flat_map(|s| [s.layers.soldier.status(), s.layers.ordnance.status()])
                .collect();
            let status = if layer_statuses.contains(&"unknown") {
                "unknown"
            } else if layer_statuses.contains(&"offender") {
                "offender"
            } else if layer_statuses.contains(&"sample_clear") {
                "sample_clear"
            } else {
                "no_active_contact"
            };
            row.set("states", to_value(&state_rows));
            row.set("status", Value::Str(status.to_string()));
            let reachable: Vec<&ProbeWitness> = observations
                .iter()
                .filter(|w| reference.in_play(placed(w.point, &tr)))
                .collect();
            if let Some(rw) = peak_witness(reachable.iter().copied()) {
                let rw_row = ReachableWorst {
                    witness: rw.clone(),
                    world_point: placed(rw.point, &tr),
                };
                if rw.extra_gap_m > best_rw_val {
                    best_rw_val = rw.extra_gap_m;
                    best_rw = Some(rw_row.clone());
                }
                row.set("reachable_worst", to_value(&rw_row));
                let max_gap = reachable
                    .iter()
                    .map(|w| w.source_residual_m)
                    .fold(f64::NEG_INFINITY, f64::max);
                max_rg = Some(max_rg.map_or(max_gap, |cur| cur.max(max_gap)));
                row.set("reachable_gap_max_m", Value::Float(max_gap));
            }
            if let Some(w) = peak_witness(observations.iter()) {
                let wp = placed(w.point, &tr);
                let ov = OverallWorst {
                    witness: w.clone(),
                    world_point: wp,
                    in_playable_boundary: reference.in_play(wp),
                };
                row.set("worst", to_value(&ov));
            }
            Ok(())
        })();
        if let Err(err) = step {
            row.set("status", Value::Str("unknown".to_string()));
            row.set("reason", Value::Str(err.to_string()));
        }
        rows.push(row);
    }

    let mut extra: Vec<InstanceId> = source
        .instances
        .iter()
        .map(|&(id, _)| id)
        .filter(|id| !reference.instance_index.contains_key(id))
        .collect();
    extra.sort();
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for r in &rows {
        if let Some(st) = r.get("status").and_then(Value::as_str) {
            *counts.entry(st.to_string()).or_insert(0) += 1;
        }
    }
    Ok(ProbeMapRow {
        source: source_name.to_string(),
        map: key.to_string(),
        placements: rows.len() as i64,
        extra_source_placements: extra.into_iter().map(|(a, b)| [a, b]).collect(),
        counts,
        objects: rows,
        reachable_worst: best_rw,
        reachable_gap_max_m: max_rg,
    })
}

pub fn run_probe(args: Vec<String>) -> Result<i32> {
    let mut reference: Option<PathBuf> = None;
    let mut raw_cases: Vec<String> = Vec::new();
    let mut maps: Vec<String> = Vec::new();
    let mut geometries: Vec<String> = Vec::new();
    let mut samples = 256usize;
    let mut out: Option<PathBuf> = None;
    let mut before_path: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask alignment probe --reference DIR --case NAME=ASSETS [--map MAP] [--geometry G] [--samples N] --out FILE [--before FILE]"
                );
                return Ok(0);
            }
            "--reference" if i + 1 < args.len() => {
                reference = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--case" if i + 1 < args.len() => {
                raw_cases.push(args[i + 1].clone());
                i += 2;
            }
            "--map" if i + 1 < args.len() => {
                maps.push(args[i + 1].clone());
                i += 2;
            }
            "--geometry" if i + 1 < args.len() => {
                geometries.push(args[i + 1].clone());
                i += 2;
            }
            "--samples" if i + 1 < args.len() => {
                samples = args[i + 1].parse::<usize>()?;
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--before" if i + 1 < args.len() => {
                before_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return util::usage(format!("unknown argument {other}")),
        }
    }
    let (Some(ref_dir), Some(out_path)) = (reference, out) else {
        return util::usage("--reference and --out are required");
    };
    if raw_cases.is_empty() {
        return util::usage("at least one --case NAME=ASSETS is required");
    }
    if samples < 4 {
        return util::usage("--samples must be at least four");
    }
    let mut cases = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in &raw_cases {
        let Some((name, folder)) = raw.split_once('=') else {
            return util::usage("each case must have a unique nonempty NAME=ASSETS");
        };
        if name.is_empty() || folder.is_empty() || !seen.insert(name.to_string()) {
            return util::usage("each case must have a unique nonempty NAME=ASSETS");
        }
        cases.push((name.to_string(), PathBuf::from(folder)));
    }
    let map_list: Vec<String> = if maps.is_empty() {
        REQUIRED_MAPS.iter().map(|s| (*s).to_string()).collect()
    } else {
        maps.clone()
    };
    let mut rows = Vec::new();
    for (name, folder) in &cases {
        for key in &map_list {
            let row = match measure_map(&ref_dir, folder, key, name, samples, &geometries) {
                Ok(r) => to_value(&r),
                Err(err) => to_value(&ProbeMapErrorRow {
                    source: name.clone(),
                    map: key.clone(),
                    placements: 0,
                    counts: BTreeMap::from([("unknown".to_string(), 1)]),
                    objects: Vec::new(),
                    reason: err.to_string(),
                }),
            };
            let cs = row
                .get("counts")
                .map(fmath_exact::value_repr)
                .unwrap_or_else(|| "None".to_string());
            println!("{name} {key} {cs}");
            rows.push(row);
        }
    }

    let before = match before_path {
        Some(bp) => Some(Value::parse(&fs::read_to_string(bp)?)?),
        None => None,
    };
    if let Some(ref b) = before {
        let geom_val = Value::Arr(geometries.iter().cloned().map(Value::Str).collect());
        let bg = b
            .get("geometry_selection")
            .cloned()
            .unwrap_or_else(|| Value::Arr(Vec::new()));
        if b.get("method").and_then(Value::as_str) != Some(PROBE_METHOD)
            || b.get("margin_m").and_then(Value::as_f64) != Some(MARGIN_M)
            || b.get("samples_per_surface").and_then(Value::as_i64) != Some(samples as i64)
            || bg != geom_val
        {
            return util::usage("--before uses a different measurement method or margin");
        }
    }
    let mut previous: HashMap<(String, String), Value> = HashMap::new();
    if let Some(ref b) = before {
        for r in b.get("maps").and_then(Value::as_arr).unwrap_or(&[]) {
            if let (Some(s), Some(m)) = (
                r.get("source").and_then(Value::as_str),
                r.get("map").and_then(Value::as_str),
            ) {
                previous.insert((s.to_string(), m.to_string()), r.clone());
            }
        }
    }
    let mut compact = Vec::new();
    for r in &rows {
        let sk = r
            .get("source")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mk = r
            .get("map")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let old = previous.get(&(sk.clone(), mk.clone()));
        compact.push(ProbeCompactRow {
            source: sk,
            map: mk,
            before_gap_m: old
                .and_then(|o| o.get("reachable_gap_max_m"))
                .cloned()
                .unwrap_or(Value::Null),
            after_gap_m: r.get("reachable_gap_max_m").cloned().unwrap_or(Value::Null),
            before_extra_m: old
                .and_then(|o| o.get("reachable_worst"))
                .and_then(|w| w.get("extra_gap_m"))
                .cloned()
                .unwrap_or(Value::Null),
            after_extra_m: r
                .get("reachable_worst")
                .and_then(|w| w.get("extra_gap_m"))
                .cloned()
                .unwrap_or(Value::Null),
            counts: r.get("counts").cloned().unwrap_or(Value::Null),
            worst_location: r
                .get("reachable_worst")
                .and_then(|w| w.get("world_point"))
                .cloned()
                .unwrap_or(Value::Null),
        });
    }

    let known_candidates: Vec<Value> = load_known_rows(&default_known_path())?
        .into_iter()
        .map(|row| Value::Obj(row.file_order_entries))
        .collect();
    let mut src_paths = Vec::new();
    for (name, folder) in &cases {
        let resolved = fs::canonicalize(folder)
            .unwrap_or_else(|_| folder.clone())
            .to_string_lossy()
            .into_owned();
        src_paths.push((name.clone(), Value::Str(resolved)));
    }
    let ref_resolved = fs::canonicalize(&ref_dir)
        .unwrap_or_else(|_| ref_dir.clone())
        .to_string_lossy()
        .into_owned();
    let scope = if !maps.is_empty() || !geometries.is_empty() {
        "diagnostic selection"
    } else {
        "all catalog maps"
    };
    let report = ProbeReport {
        schema: 1,
        method: PROBE_METHOD.to_string(),
        margin_m: MARGIN_M,
        samples_per_surface: samples as i64,
        geometry_selection: geometries,
        scope: scope.to_string(),
        coverage: "deterministic per-model active-contact samples; no complete maximum, scene-occlusion, reachability path or all-pose claim".to_string(),
        reference: ref_resolved,
        source_paths: Value::Obj(src_paths),
        instrument_sha256: instrument_sha256(&[include_bytes!("probe.rs")]),
        known_candidates,
        per_map: compact,
        maps: rows.clone(),
    };
    if let Some(p) = out_path.parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p)?;
        }
    }
    fs::write(
        &out_path,
        format!(
            "{}\n",
            json::to_string(&report, Style::indent(2).allow_nan())?
        ),
    )?;

    let fail = rows.iter().any(|r| {
        let c = r.get("counts");
        !r.get("extra_source_placements")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
            .is_empty()
            || r.get("placements").and_then(Value::as_i64).unwrap_or(0) == 0
            || c.and_then(|m| m.get("unknown"))
                .and_then(Value::as_i64)
                .unwrap_or(0)
                != 0
            || c.and_then(|m| m.get("offender"))
                .and_then(Value::as_i64)
                .unwrap_or(0)
                != 0
    });
    Ok(i32::from(fail))
}

/// SHA-256 of the measuring source files compiled into this binary.
pub(crate) fn instrument_sha256(files: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for bytes in files {
        h.update(bytes);
    }
    format!("{:x}", h.finalize())
}
