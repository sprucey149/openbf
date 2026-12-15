//! Fast ordinary-float active-contact probe against PS2
//! (port of scripts/render_alignment_probe.py).

use crate::alignment::collision_check::REQUIRED_MAPS;
use crate::alignment::contact::{draw_surfaces, layer_bodies, parse_collision_props};
use crate::alignment::fingerprint::safe_child;
use crate::alignment::known::{default_known_path, load_known};
use crate::alignment::scene::{load_surface, parse_transform, InstanceId, Scene};
use crate::alignment::surface::{
    placed, primitive_distance, primitive_samples, require_rigid, surface_samples, Surface, Vec3,
};
use crate::util;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const MARGIN_M: f64 = 0.01;
pub const PROBE_METHOD: &str = "ordinary_float_active_contact_samples";

fn file_sha256(path: &Path) -> Result<String> {
    let bytes = fs::read(path)?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(format!("{:x}", h.finalize()))
}

pub(crate) fn vec3_json(p: Vec3) -> PyJson {
    PyJson::Arr(vec![
        PyJson::Float(p[0]),
        PyJson::Float(p[1]),
        PyJson::Float(p[2]),
    ])
}

pub(crate) fn json_to_vec3(v: &PyJson) -> Option<Vec3> {
    let arr = v.as_arr()?;
    if arr.len() != 3 {
        return None;
    }
    Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?])
}

// ---- LayerContact & render_alignment_probe.py ----

#[derive(Clone)]
pub struct LayerContact {
    pub mesh: Option<Arc<Surface>>,
    pub primitives: Vec<PyJson>,
}

impl LayerContact {
    pub fn build(scene: &Scene, instance: &PyJson, layer: &str) -> Result<Self> {
        let cls = scene.resolve_class(instance)?;
        let (geom_opt, _) = scene.resolve(instance)?;
        let base = cls
            .get("base")
            .and_then(|v| v.as_str())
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
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty());
        let prims = entry.get("prims").and_then(|v| v.as_arr()).unwrap_or(&[]);
        let mut bodies: Vec<(String, u8)> = Vec::new();
        if has_glb {
            bodies.push(("collisionmesh".to_string(), 0));
        }
        for p in prims {
            let name = p
                .get("name")
                .and_then(|v| v.as_str())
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
            let kind = p.get("kind").and_then(|v| v.as_str()).unwrap_or("");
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
            pts.extend(primitive_samples(prim)?);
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
            best = best.min(primitive_distance(point, p)?);
            any = true;
        }
        if !any {
            bail!("no active contact surface");
        }
        Ok(best)
    }
}

#[derive(Clone)]
pub(crate) struct ProbeWitness {
    point: Vec3,
    ps2_point: Option<Vec3>,
    ps2_residual_m: f64,
    source_residual_m: f64,
    extra_gap_m: f64,
}

impl ProbeWitness {
    fn to_json(&self) -> PyJson {
        let mut e = vec![("point".to_string(), vec3_json(self.point))];
        if let Some(pp) = self.ps2_point {
            e.push(("ps2_point".to_string(), vec3_json(pp)));
        }
        e.push((
            "ps2_residual_m".to_string(),
            PyJson::Float(self.ps2_residual_m),
        ));
        e.push((
            "source_residual_m".to_string(),
            PyJson::Float(self.source_residual_m),
        ));
        e.push(("extra_gap_m".to_string(), PyJson::Float(self.extra_gap_m)));
        PyJson::ObjOrd(e)
    }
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
) -> Result<(PyJson, Vec<ProbeWitness>)> {
    let points = contact.points(count)?;
    if points.is_empty() {
        return Ok((
            PyJson::obj_ord([
                ("status", PyJson::Str("no_active_contact".to_string())),
                ("samples", PyJson::Int(0)),
            ]),
            Vec::new(),
        ));
    }
    let (Some(ref_art), Some(src_cov), Some(src_pot)) =
        (reference_art, source_covered, source_potential)
    else {
        return Ok((
            PyJson::obj_ord([
                ("status", PyJson::Str("unknown".to_string())),
                ("samples", PyJson::Int(points.len() as i64)),
                (
                    "reason",
                    PyJson::Str("no guaranteed drawn surface".to_string()),
                ),
            ]),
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
    let fwd_peak = peak_witness(forward.iter()).map(|w| w.to_json());
    let rev_peak = peak_witness(reverse.iter()).map(|w| w.to_json());
    let mut all = forward;
    all.extend(reverse);
    let worst = peak_witness(all.iter()).unwrap();
    let st = if worst.extra_gap_m > MARGIN_M {
        "offender"
    } else {
        "sample_clear"
    };
    let json = PyJson::obj_ord([
        ("status", PyJson::Str(st.to_string())),
        ("samples", PyJson::Int(n_samples)),
        ("worst", worst.to_json()),
        ("collision_to_art", fwd_peak.unwrap_or(PyJson::Null)),
        ("art_to_collision", rev_peak.unwrap_or(PyJson::Null)),
    ]);
    Ok((json, all))
}

#[derive(Clone)]
struct ProbeStateCache {
    layers: BTreeMap<String, (PyJson, Vec<ProbeWitness>)>,
    reference_draws: Vec<PyJson>,
    source_draws: Vec<PyJson>,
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
) -> Result<PyJson> {
    let mut reference = Scene::load(reference_root, key, true)?;
    let mut source = Scene::load(source_root, key, false)?;
    let mut rows = Vec::new();
    let mut cache: HashMap<(Vec<String>, Vec<String>, String, String), ProbeStateCache> =
        HashMap::new();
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
        let mut row = PyJson::obj_ord([
            (
                "layer",
                PyJson::Str(reference.layer_names[identity.0].clone()),
            ),
            ("layer_ordinal", PyJson::Int(identity.0 as i64)),
            ("index", PyJson::Int(identity.1 as i64)),
            (
                "name",
                instance.get("name").cloned().unwrap_or(PyJson::Null),
            ),
            (
                "geometry",
                geometry_opt
                    .as_ref()
                    .map_or(PyJson::Null, |g| PyJson::Str(g.clone())),
            ),
            (
                "translation",
                instance.get("translation").cloned().unwrap_or(PyJson::Null),
            ),
        ]);
        let step: Result<()> = (|| {
            let other = source
                .get_instance(identity)
                .ok_or_else(|| anyhow::anyhow!("missing source placement"))?
                .clone();
            let tr = parse_transform(&instance)?;
            require_rigid(&tr)?;
            if instance != other {
                bail!("source placement differs from PS2");
            }
            let (src_geom_opt, _) = source.resolve(&other)?;
            let pol_ref = reference.collision_policy(&instance)?;
            let pol_src = source.collision_policy(&other)?;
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
                set_field(
                    &mut row,
                    "status",
                    PyJson::Str("no_render_geometry".to_string()),
                );
                return Ok(());
            };
            let src_geom = src_geom_opt.unwrap();
            let states = reference.render_states(&geometry, Some(&instance));
            let src_states = source.render_states(&src_geom, Some(&other));
            set_field(
                &mut row,
                "collision_sha256",
                cid_ref.map_or(PyJson::Null, PyJson::Str),
            );
            let all_states: BTreeSet<String> =
                states.keys().chain(src_states.keys()).cloned().collect();
            let mut state_rows = BTreeMap::new();
            let mut observations: Vec<ProbeWitness> = Vec::new();
            let pol_str = pol_ref.dumps_sorted_compact()?;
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
                    for lname in ["soldier", "ordnance"] {
                        let contact = LayerContact::build(&reference, &instance, lname)?;
                        let (mut lj, lw) = measure_layer(
                            &contact,
                            baseline.as_deref(),
                            covered.as_deref(),
                            potential.as_deref(),
                            samples,
                        )?;
                        let partial = ref_draws.iter().chain(draws.iter()).any(|r| {
                            r.get("coverage")
                                .and_then(|v| v.as_arr())
                                .unwrap_or(&[])
                                .iter()
                                .any(|c| c.as_str() == Some("partial"))
                        });
                        if partial {
                            let st = lj.get("status").and_then(|v| v.as_str()).unwrap_or("");
                            if st != "no_active_contact" && st != "unknown" {
                                set_field(&mut lj, "status", PyJson::Str("unknown".to_string()));
                                set_field(
                                    &mut lj,
                                    "reason",
                                    PyJson::Str(
                                        "partial alpha coverage needs a visible-surface check; numeric candidates retained"
                                            .to_string(),
                                    ),
                                );
                            }
                        }
                        layers.insert(lname.to_string(), (lj, lw));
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
                let mut lmap = Vec::new();
                for lname in ["soldier", "ordnance"] {
                    let (lj, lw) = &res.layers[lname];
                    observations.extend(lw.iter().cloned());
                    lmap.push((lname.to_string(), lj.clone()));
                }
                state_rows.insert(
                    state,
                    PyJson::obj_ord([
                        ("layers", PyJson::ObjOrd(lmap)),
                        ("reference_draws", PyJson::Arr(res.reference_draws.clone())),
                        ("source_draws", PyJson::Arr(res.source_draws.clone())),
                        (
                            "reference_model_sha256",
                            PyJson::Arr(
                                res.reference_model_sha256
                                    .iter()
                                    .cloned()
                                    .map(PyJson::Str)
                                    .collect(),
                            ),
                        ),
                        (
                            "source_model_sha256",
                            PyJson::Arr(
                                res.source_model_sha256
                                    .iter()
                                    .cloned()
                                    .map(PyJson::Str)
                                    .collect(),
                            ),
                        ),
                    ]),
                );
            }
            let layer_statuses: Vec<&str> = state_rows
                .values()
                .flat_map(|s| {
                    ["soldier", "ordnance"].into_iter().filter_map(|ln| {
                        s.get("layers")
                            .and_then(|l| l.get(ln))
                            .and_then(|v| v.get("status"))
                            .and_then(|x| x.as_str())
                    })
                })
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
            set_field(&mut row, "states", PyJson::Obj(state_rows));
            set_field(&mut row, "status", PyJson::Str(status.to_string()));
            let reachable: Vec<&ProbeWitness> = observations
                .iter()
                .filter(|w| reference.in_play(placed(w.point, &tr)))
                .collect();
            if let Some(rw) = peak_witness(reachable.iter().copied()) {
                let mut rwj = rw.to_json();
                set_field(&mut rwj, "world_point", vec3_json(placed(rw.point, &tr)));
                set_field(&mut row, "reachable_worst", rwj);
                let max_gap = reachable
                    .iter()
                    .map(|w| w.source_residual_m)
                    .fold(f64::NEG_INFINITY, f64::max);
                set_field(&mut row, "reachable_gap_max_m", PyJson::Float(max_gap));
            }
            if let Some(w) = peak_witness(observations.iter()) {
                let wp = placed(w.point, &tr);
                let mut wj = w.to_json();
                set_field(&mut wj, "world_point", vec3_json(wp));
                set_field(
                    &mut wj,
                    "in_playable_boundary",
                    PyJson::Bool(reference.in_play(wp)),
                );
                set_field(&mut row, "worst", wj);
            }
            Ok(())
        })();
        if let Err(err) = step {
            set_field(&mut row, "status", PyJson::Str("unknown".to_string()));
            set_field(&mut row, "reason", PyJson::Str(err.to_string()));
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
        if let Some(st) = r.get("status").and_then(|v| v.as_str()) {
            *counts.entry(st.to_string()).or_insert(0) += 1;
        }
    }
    let mut best_rw: Option<PyJson> = None;
    let mut best_rw_val = f64::NEG_INFINITY;
    let mut max_rg: Option<f64> = None;
    for r in &rows {
        if let Some(rw) = r.get("reachable_worst") {
            if let Some(eg) = rw.get("extra_gap_m").and_then(|v| v.as_f64()) {
                if eg > best_rw_val {
                    best_rw_val = eg;
                    best_rw = Some(rw.clone());
                }
            }
        }
        if let Some(g) = r.get("reachable_gap_max_m").and_then(|v| v.as_f64()) {
            max_rg = Some(max_rg.map_or(g, |cur| cur.max(g)));
        }
    }
    Ok(PyJson::obj_ord([
        ("source", PyJson::Str(source_name.to_string())),
        ("map", PyJson::Str(key.to_string())),
        ("placements", PyJson::Int(rows.len() as i64)),
        (
            "extra_source_placements",
            PyJson::Arr(
                extra
                    .into_iter()
                    .map(|(a, b)| PyJson::Arr(vec![PyJson::Int(a as i64), PyJson::Int(b as i64)]))
                    .collect(),
            ),
        ),
        (
            "counts",
            PyJson::Obj(
                counts
                    .into_iter()
                    .map(|(k, v)| (k, PyJson::Int(v)))
                    .collect(),
            ),
        ),
        ("objects", PyJson::Arr(rows)),
        ("reachable_worst", best_rw.unwrap_or(PyJson::Null)),
        (
            "reachable_gap_max_m",
            max_rg.map_or(PyJson::Null, PyJson::Float),
        ),
    ]))
}

pub(crate) fn set_field(obj: &mut PyJson, key: &str, val: PyJson) {
    if let PyJson::ObjOrd(entries) = obj {
        if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
            *slot = val;
        } else {
            entries.push((key.to_string(), val));
        }
    }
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
                Ok(r) => r,
                Err(err) => PyJson::obj_ord([
                    ("source", PyJson::Str(name.clone())),
                    ("map", PyJson::Str(key.clone())),
                    ("placements", PyJson::Int(0)),
                    ("counts", PyJson::obj_ord([("unknown", PyJson::Int(1))])),
                    ("objects", PyJson::Arr(Vec::new())),
                    ("reason", PyJson::Str(err.to_string())),
                ]),
            };
            // Python printed the counts dict with print().
            let cs = crate::alignment::pynum::py_str(row.get("counts"));
            println!("{name} {key} {cs}");
            rows.push(row);
        }
    }

    let before = match before_path {
        Some(bp) => Some(PyJson::parse_ordered(&fs::read_to_string(bp)?)?),
        None => None,
    };
    if let Some(ref b) = before {
        let geom_json = PyJson::Arr(geometries.iter().cloned().map(PyJson::Str).collect());
        let bg = b
            .get("geometry_selection")
            .cloned()
            .unwrap_or_else(|| PyJson::Arr(Vec::new()));
        if b.get("method").and_then(|v| v.as_str()) != Some(PROBE_METHOD)
            || b.get("margin_m").and_then(|v| v.as_f64()) != Some(MARGIN_M)
            || b.get("samples_per_surface").and_then(|v| v.as_i64()) != Some(samples as i64)
            || bg != geom_json
        {
            return util::usage("--before uses a different measurement method or margin");
        }
    }
    let mut previous: HashMap<(String, String), PyJson> = HashMap::new();
    if let Some(ref b) = before {
        for r in b.get("maps").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            if let (Some(s), Some(m)) = (
                r.get("source").and_then(|v| v.as_str()),
                r.get("map").and_then(|v| v.as_str()),
            ) {
                previous.insert((s.to_string(), m.to_string()), r.clone());
            }
        }
    }
    let mut compact = Vec::new();
    for r in &rows {
        let sk = r
            .get("source")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mk = r
            .get("map")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let old = previous.get(&(sk.clone(), mk.clone()));
        compact.push(PyJson::obj_ord([
            ("source", PyJson::Str(sk)),
            ("map", PyJson::Str(mk)),
            (
                "before_gap_m",
                old.and_then(|o| o.get("reachable_gap_max_m"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            (
                "after_gap_m",
                r.get("reachable_gap_max_m")
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            (
                "before_extra_m",
                old.and_then(|o| o.get("reachable_worst"))
                    .and_then(|w| w.get("extra_gap_m"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            (
                "after_extra_m",
                r.get("reachable_worst")
                    .and_then(|w| w.get("extra_gap_m"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
            ("counts", r.get("counts").cloned().unwrap_or(PyJson::Null)),
            (
                "worst_location",
                r.get("reachable_worst")
                    .and_then(|w| w.get("world_point"))
                    .cloned()
                    .unwrap_or(PyJson::Null),
            ),
        ]));
    }

    let known_entries = load_known(&default_known_path())?;
    let known_json = PyJson::Arr(known_entries);
    let mut src_paths = Vec::new();
    for (name, folder) in &cases {
        let resolved = fs::canonicalize(folder)
            .unwrap_or_else(|_| folder.clone())
            .to_string_lossy()
            .into_owned();
        src_paths.push((name.clone(), PyJson::Str(resolved)));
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
    let report = PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("method", PyJson::Str(PROBE_METHOD.to_string())),
        ("margin_m", PyJson::Float(MARGIN_M)),
        ("samples_per_surface", PyJson::Int(samples as i64)),
        (
            "geometry_selection",
            PyJson::Arr(geometries.into_iter().map(PyJson::Str).collect()),
        ),
        ("scope", PyJson::Str(scope.to_string())),
        (
            "coverage",
            PyJson::Str(
                "deterministic per-model active-contact samples; no complete maximum, scene-occlusion, reachability path or all-pose claim"
                    .to_string(),
            ),
        ),
        ("reference", PyJson::Str(ref_resolved)),
        ("source_paths", PyJson::ObjOrd(src_paths)),
        // Python hashed its own script; this hashes the Rust measuring source.
        ("instrument_sha256", PyJson::Str(instrument_sha256(&[include_bytes!("probe.rs")]))),
        ("known_candidates", known_json),
        ("per_map", PyJson::Arr(compact)),
        ("maps", PyJson::Arr(rows.clone())),
    ]);
    if let Some(p) = out_path.parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p)?;
        }
    }
    fs::write(
        &out_path,
        format!("{}\n", report.dumps_indent_allow_nan(2)?),
    )?;

    let fail = rows.iter().any(|r| {
        let c = r.get("counts");
        !r.get("extra_source_placements")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .is_empty()
            || r.get("placements").and_then(|v| v.as_i64()).unwrap_or(0) == 0
            || c.and_then(|m| m.get("unknown"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                != 0
            || c.and_then(|m| m.get("offender"))
                .and_then(|v| v.as_i64())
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
