//! Placed render art vs corrected collision gate (port of
//! scripts/render_collision_check.py).

use crate::alignment::attachment_check::attachment_map;
use crate::alignment::class_inputs::fnv;
use crate::alignment::contact::supplement_states;
use crate::alignment::fingerprint::{digest, obj_entries};
use crate::alignment::gpu_identity::native_anomaly_identity;
use crate::alignment::model_deps::model_dependencies;
use crate::alignment::scene::{
    camera_visibility_certificate, camera_visibility_identical, load_surface, load_surface_union,
    opacity_signature, parse_transform, scene_certificates, InstanceId, Scene,
};
use crate::alignment::surface::{
    art_certificate, bounds, box_distance_lower, certify_surface, placed, require_rigid,
    surface_samples, triangle_distance_upper, triangle_patch, Surface, Vec3,
};
use crate::alignment::terrain_check::terrain_map;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub const SCHEMA: i64 = 2;
pub const METHOD: &str = "continuous_surface_certificates";
pub const DEFAULT_MAX_CELLS: usize = 100_000;
pub const MAX_TOLERANCE_M: f64 = 0.1;
pub const DEFAULT_TOLERANCE_M: f64 = 0.01;
pub const MARGIN_REASON: &str = "0.01 m added contact-gap budget beyond the PS2 residual at the same collision point: one centimetre is small relative to the current 0.5 m soldier radius and 0.6 m step, and does not permit enlargement of gameplay collision. This is an alignment budget, not a float-error estimate. Double-precision proof bounds separately include 1e-9 times local coordinate magnitude for roundoff.";

pub const REQUIRED_MAPS: &[&str] = &[
    "bf1_bes1", "bf1_bes2", "bf1_end1", "bf1_geo1", "bf1_hot1", "bf1_kam1", "bf1_kas1", "bf1_kas2",
    "bf1_nab1", "bf1_nab2", "bf1_rhn1", "bf1_rhn2", "bf1_tat2", "bf1_yav1", "bf1_yav2", "bf2_cor1",
    "bf2_dag1", "bf2_dea1", "bf2_end1", "bf2_fel1", "bf2_geo1", "bf2_hot1", "bf2_kam1", "bf2_kas2",
    "bf2_mus1", "bf2_myg1", "bf2_nab2", "bf2_pol1", "bf2_tan1", "bf2_tat3", "bf2_uta1", "bf2_yav1",
    "bf2_spa1", "bf2_spa3", "bf2_spa6", "bf2_spa7", "bf2_spa8", "bf2_spa9", "tat1", "tat2",
];

fn set_field(obj: &mut PyJson, key: &str, val: PyJson) {
    if let PyJson::ObjOrd(entries) = obj {
        if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| k == key) {
            *slot = val;
        } else {
            entries.push((key.to_string(), val));
        }
    }
}

fn remove_field(obj: &mut PyJson, key: &str) {
    if let PyJson::ObjOrd(entries) = obj {
        entries.retain(|(k, _)| k != key);
    }
}

fn merge_obj(dst: &mut PyJson, src: PyJson) {
    if let PyJson::ObjOrd(entries) = src {
        for (k, v) in entries {
            set_field(dst, &k, v);
        }
    }
}

fn vec3_json(p: Vec3) -> PyJson {
    PyJson::Arr(vec![
        PyJson::Float(p[0]),
        PyJson::Float(p[1]),
        PyJson::Float(p[2]),
    ])
}

fn json_to_vec3(v: &PyJson) -> Option<Vec3> {
    let arr = v.as_arr()?;
    if arr.len() != 3 {
        return None;
    }
    Some([arr[0].as_f64()?, arr[1].as_f64()?, arr[2].as_f64()?])
}

pub fn continuous_alignment(
    ref_scene: &Scene,
    geometry: &str,
    reference: &Surface,
    source: &Surface,
    tolerance: f64,
    max_cells: usize,
    collision_work: bool,
) -> Result<PyJson> {
    if reference.triangles == source.triangles {
        let exact = PyJson::obj_ord([
            ("status", PyJson::Str("pass".to_string())),
            (
                "method",
                PyJson::Str("identical_indexed_surface".to_string()),
            ),
            ("complete", PyJson::Bool(true)),
            ("maximum_observed_m", PyJson::Float(0.0)),
            ("certified_upper_m", PyJson::Float(0.0)),
            ("cells", PyJson::Int(0)),
            ("queries", PyJson::Int(0)),
        ]);
        return Ok(PyJson::obj_ord([
            ("complete", PyJson::Bool(true)),
            ("status", PyJson::Str("pass".to_string())),
            ("forward", exact.clone()),
            ("reverse", exact.clone()),
            ("art_forward", exact.clone()),
            ("art_reverse", exact),
        ]));
    }
    let forward_art = art_certificate(reference, source, tolerance, max_cells)?;
    let forward = if forward_art.get("status").and_then(|v| v.as_str()) == Some("pass") {
        let mut f = forward_art.clone();
        set_field(
            &mut f,
            "method",
            PyJson::Str("reference_to_source_hausdorff_sufficient_bound".to_string()),
        );
        f
    } else if collision_work {
        let patches = ref_scene.collision_patches(geometry)?;
        let mut f = certify_surface(
            &patches,
            |p| {
                let ref_d = reference.distance(p);
                let src_d = source.distance(p);
                let delta = src_d - ref_d;
                let (_, _, tri) = source.closest_triangle(p);
                let upper =
                    triangle_distance_upper(p, &tri) - box_distance_lower(p, &reference.bounds);
                Ok((
                    upper,
                    delta,
                    vec![
                        ("reference_residual_m".to_string(), PyJson::Float(ref_d)),
                        ("source_residual_m".to_string(), PyJson::Float(src_d)),
                    ],
                ))
            },
            2.0,
            tolerance,
            max_cells,
            Some(source),
            Some(|p: Vec3| {
                let a = reference.distance(p);
                let b = source.distance(p);
                Ok((
                    b - a,
                    vec![
                        ("reference_residual_m".to_string(), PyJson::Float(a)),
                        ("source_residual_m".to_string(), PyJson::Float(b)),
                    ],
                ))
            }),
        )?;
        set_field(
            &mut f,
            "method",
            PyJson::Str("pointwise_collision_residual_difference".to_string()),
        );
        f
    } else {
        PyJson::obj_ord([
            ("status", PyJson::Str("unmeasured".to_string())),
            ("complete", PyJson::Bool(false)),
            (
                "reason",
                PyJson::Str(
                    "local differential not maximized; scene-surface proof required".to_string(),
                ),
            ),
        ])
    };

    let reverse_art = art_certificate(source, reference, tolerance, max_cells)?;
    let reverse = if reverse_art.get("status").and_then(|v| v.as_str()) == Some("pass") {
        let mut r = reverse_art.clone();
        set_field(
            &mut r,
            "method",
            PyJson::Str("source_to_reference_hausdorff_sufficient_bound".to_string()),
        );
        r
    } else if collision_work {
        let patches: Vec<_> = source
            .triangles
            .iter()
            .enumerate()
            .map(|(i, &tri)| {
                triangle_patch(
                    tri,
                    vec![
                        PyJson::Str("art_triangle".to_string()),
                        PyJson::Int(i as i64),
                    ],
                )
            })
            .collect();
        let mut r = certify_surface(
            &patches,
            |p| {
                let (art_d, nearest) = reference.closest(p);
                let source_d = ref_scene.collision_distance(geometry, p)?;
                let reference_d = ref_scene.collision_distance(geometry, nearest)?;
                let (_, _, tri) = reference.closest_triangle(p);
                let upper = triangle_distance_upper(p, &tri);
                Ok((
                    upper,
                    source_d - reference_d,
                    vec![
                        (
                            "reference_residual_m".to_string(),
                            PyJson::Float(reference_d),
                        ),
                        ("source_residual_m".to_string(), PyJson::Float(source_d)),
                        ("reference_point".to_string(), vec3_json(nearest)),
                        ("art_distance_m".to_string(), PyJson::Float(art_d)),
                    ],
                ))
            },
            1.0,
            tolerance,
            max_cells,
            Some(reference),
            None::<fn(Vec3) -> Result<(f64, Vec<(String, PyJson)>)>>,
        )?;
        set_field(
            &mut r,
            "method",
            PyJson::Str("reference_art_distance_sufficient_bound".to_string()),
        );
        r
    } else {
        PyJson::obj_ord([
            ("status", PyJson::Str("unmeasured".to_string())),
            ("complete", PyJson::Bool(false)),
            (
                "reason",
                PyJson::Str(
                    "local differential not maximized; scene-surface proof required".to_string(),
                ),
            ),
        ])
    };
    let fs = forward.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let rs = reverse.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let status = if fs == "offender" || rs == "offender" {
        "offender"
    } else if fs == "unmeasured" || rs == "unmeasured" {
        "unmeasured"
    } else {
        "pass"
    };
    Ok(PyJson::obj_ord([
        ("complete", PyJson::Bool(status == "pass")),
        ("status", PyJson::Str(status.to_string())),
        ("forward", forward),
        ("reverse", reverse),
        ("art_forward", forward_art),
        ("art_reverse", reverse_art),
    ]))
}

pub fn percentile(values: &[f64], fraction: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let idx = ((fraction * ((sorted.len() - 1) as f64)) as usize).min(sorted.len() - 1);
    Some(sorted[idx])
}

pub fn unresolved_class_baseline(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
) -> Result<Option<PyJson>> {
    let inst = reference
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?
        .clone();
    let Some(other) = source.get_instance(identity) else {
        return Ok(None);
    };
    let cls_raw = inst
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cls_low = cls_raw.to_ascii_lowercase();
    if other != &inst
        || reference.classes.contains_key(&cls_low)
        || source.classes.contains_key(&cls_low)
    {
        return Ok(None);
    }
    if reference.doc.get("source_game") != source.doc.get("source_game") {
        return Ok(None);
    }
    let prop = |name: &str| -> Option<String> {
        let key = fnv(name);
        inst.get("props")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .find_map(|pair| {
                let arr = pair.as_arr()?;
                if arr.len() >= 2 && arr[0].as_f64().map(|f| f as u32) == Some(key) {
                    arr[1].as_str().map(str::to_string)
                } else {
                    None
                }
            })
    };
    let capture_reg = prop("CaptureRegion");
    let control_reg = prop("ControlRegion");
    let spawn_path = prop("SpawnPath");
    let space_post = cls_low == "com_bldg_controlzone_ctf" && spawn_path.is_some();
    let is_post = capture_reg.is_some() || space_post;
    let dep_names: Vec<String> = if is_post {
        [capture_reg, control_reg].into_iter().flatten().collect()
    } else {
        Vec::new()
    };
    let layout_inputs = |scene: &Scene| -> PyJson {
        let regions: Vec<PyJson> = dep_names
            .iter()
            .map(|n| {
                let nl = n.to_ascii_lowercase();
                scene
                    .doc
                    .get("regions")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[])
                    .iter()
                    .find(|r| {
                        r.get("name")
                            .and_then(|v| v.as_str())
                            .is_some_and(|rn| rn.to_ascii_lowercase() == nl)
                    })
                    .cloned()
                    .unwrap_or(PyJson::Null)
            })
            .collect();
        let path_val = if is_post {
            spawn_path.as_ref().map_or(PyJson::Null, |sp| {
                let sl = sp.to_ascii_lowercase();
                scene
                    .doc
                    .get("paths")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[])
                    .iter()
                    .find(|r| {
                        r.get("name")
                            .and_then(|v| v.as_str())
                            .is_some_and(|rn| rn.to_ascii_lowercase() == sl)
                    })
                    .cloned()
                    .unwrap_or(PyJson::Null)
            })
        } else {
            PyJson::Null
        };
        PyJson::obj_ord([("regions", PyJson::Arr(regions)), ("spawn_path", path_val)])
    };
    let layout_a = layout_inputs(reference);
    let layout_b = layout_inputs(source);
    if layout_a != layout_b {
        return Ok(None);
    }
    for scene in [&*reference, &*source] {
        let leaf = scene
            .doc
            .get("leaf")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[]);
        let grass = scene
            .doc
            .get("foliage")
            .and_then(|f| f.get("grass"))
            .and_then(|v| v.as_arr())
            .unwrap_or(&[]);
        if leaf.iter().chain(grass.iter()).any(|row| {
            row.get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|n| n.to_ascii_lowercase() == cls_low)
        }) {
            return Ok(None);
        }
    }
    let (a_sha, a_files, consumer_a) = {
        let ci = reference.class_inputs()?;
        (
            ci.sha256.clone(),
            ci.files,
            ci.missing_direct_class_consumers(&cls_raw)?,
        )
    };
    let (b_sha, consumer_b) = {
        let ci = source.class_inputs()?;
        (
            ci.sha256.clone(),
            ci.missing_direct_class_consumers(&cls_raw)?,
        )
    };
    let skip_a = consumer_a
        .get("skip")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let skip_b = consumer_b
        .get("skip")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !skip_a || !skip_b {
        bail!(
            "unresolved class has a raw dynamic consumer: reference={}, source={}",
            crate::alignment::pynum::py_str(consumer_a.get("engine_base")),
            crate::alignment::pynum::py_str(consumer_b.get("engine_base"))
        );
    }
    Ok(Some(PyJson::obj_ord([
        ("status", PyJson::Str("baseline_runtime_skip".to_string())),
        ("geometry", PyJson::Null),
        ("class_collision_identical", PyJson::Bool(true)),
        ("resolved_class_absent_both", PyJson::Bool(true)),
        ("raw_class_inputs_identical", PyJson::Bool(a_sha == b_sha)),
        ("raw_class_inputs_sha256", PyJson::Str(a_sha)),
        ("raw_class_files", PyJson::Int(a_files as i64)),
        ("runtime_consumer_skip_proven", PyJson::Bool(true)),
        ("layout_inputs_identical", PyJson::Bool(true)),
        ("layout_inputs_sha256", PyJson::Str(digest(&layout_a)?)),
        (
            "raw_consumer_proof",
            PyJson::obj_ord([("reference", consumer_a), ("source", consumer_b)]),
        ),
        (
            "baseline",
            PyJson::Str(
                "PS2 and source both skip ordinary world art/collision; raw station/turret consumers also skip; referenced layout inputs are identical; procedural/attached art requires the companion receipt"
                    .to_string(),
            ),
        ),
    ])))
}

pub fn absent_render_baseline(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    geometry: &str,
    source_geometry: &str,
) -> Result<Option<PyJson>> {
    let inst = reference
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?;
    if source.get_instance(identity) != Some(inst) {
        return Ok(None);
    }
    let (a_sha, a_files) = {
        let ci = reference.class_inputs()?;
        (ci.sha256.clone(), ci.files)
    };
    let b_sha = source.class_inputs()?.sha256.clone();
    if a_sha != b_sha {
        return Ok(None);
    }
    let coll = reference.collision_identity(geometry)?;
    if coll != source.collision_identity(source_geometry)? {
        return Ok(None);
    }
    Ok(Some(PyJson::obj_ord([
        (
            "status",
            PyJson::Str(
                if coll.is_some() {
                    "baseline_collision_only"
                } else {
                    "baseline_no_render_geometry"
                }
                .to_string(),
            ),
        ),
        ("render_absent_both", PyJson::Bool(true)),
        ("collision_identical", PyJson::Bool(true)),
        ("class_collision_identical", PyJson::Bool(true)),
        ("raw_class_inputs_identical", PyJson::Bool(true)),
        ("raw_class_inputs_sha256", PyJson::Str(a_sha)),
        ("raw_class_files", PyJson::Int(a_files as i64)),
        (
            "baseline",
            PyJson::Str(
                "PS2 and source both resolve no direct drawn model; identical collision and raw class inputs retain this invisible-body/skipped-model baseline; indirect art requires the companion receipt"
                    .to_string(),
            ),
        ),
    ])))
}

struct PrimaryCacheEntry {
    ref_surface: Arc<Surface>,
    src_surface: Arc<Surface>,
    collision_points: Vec<Vec3>,
    ref_d: Vec<f64>,
    src_d: Vec<f64>,
    art_points: Vec<Vec3>,
    art_d: Vec<f64>,
    reverse_delta: Vec<f64>,
    triangles: usize,
    certificate: PyJson,
}

#[allow(clippy::too_many_arguments)]
pub fn compare_map(
    reference: &Path,
    other: &Path,
    key: &str,
    label: &str,
    tolerance: f64,
    samples: usize,
    max_cells: usize,
    mut progress: Option<&mut dyn FnMut(&str)>,
) -> Result<PyJson> {
    let mut ref_scene = Scene::load(reference, key, true)?;
    let mut src_scene = Scene::load(other, key, false)?;
    let mut rows: Vec<PyJson> = Vec::new();
    let mut primary_cache: HashMap<(String, String, String), PrimaryCacheEntry> = HashMap::new();
    let mut variant_cache: HashMap<(Vec<String>, Vec<String>, String), PyJson> = HashMap::new();

    let ref_instances = ref_scene.instances.clone();
    for (identity, inst) in ref_instances {
        let started = Instant::now();
        let (ordinal, index) = identity;
        let mut row = PyJson::obj_ord([
            ("layer", PyJson::Str(ref_scene.layer_names[ordinal].clone())),
            ("layer_ordinal", PyJson::Int(ordinal as i64)),
            ("index", PyJson::Int(index as i64)),
            (
                "source_layer",
                src_scene
                    .layer_names
                    .get(ordinal)
                    .map_or(PyJson::Null, |s| PyJson::Str(s.clone())),
            ),
            (
                "name",
                PyJson::Str(
                    inst.get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                ),
            ),
            (
                "class_name",
                inst.get("class").cloned().unwrap_or(PyJson::Null),
            ),
            (
                "translation",
                inst.get("translation").cloned().unwrap_or(PyJson::Null),
            ),
        ]);

        let step: Result<()> = (|| {
            let tr = parse_transform(&inst)?;
            require_rigid(&tr)?;
            let (geometry_opt, ref_model_opt) = ref_scene.resolve(&inst)?;
            set_field(
                &mut row,
                "geometry",
                geometry_opt
                    .as_ref()
                    .map_or(PyJson::Null, |g| PyJson::Str(g.clone())),
            );
            set_field(
                &mut row,
                "translation",
                inst.get("translation").cloned().unwrap_or(PyJson::Null),
            );
            let Some(src_inst) = src_scene.get_instance(identity).cloned() else {
                bail!("placement missing from source");
            };
            for field in ["name", "class", "rotation", "translation", "props"] {
                if src_inst.get(field) != inst.get(field) {
                    bail!("source placement differs from corrected reference");
                }
            }
            let (src_geom_opt, src_model_opt) = src_scene.resolve(&src_inst)?;
            let class_coll_id =
                ref_scene.collision_policy(&inst)? == src_scene.collision_policy(&src_inst)?;
            set_field(
                &mut row,
                "class_collision_identical",
                PyJson::Bool(class_coll_id),
            );
            if !class_coll_id {
                bail!("resolved source class collision-layer or motion policy differs from PS2");
            }
            if geometry_opt.is_none() && src_geom_opt.is_none() {
                set_field(
                    &mut row,
                    "status",
                    PyJson::Str("baseline_no_render_geometry".to_string()),
                );
                set_field(
                    &mut row,
                    "baseline",
                    PyJson::Str(
                        "PS2 and source both resolve no render or geometry collision".to_string(),
                    ),
                );
                return Ok(());
            }
            let (Some(geometry), Some(src_geom)) = (geometry_opt, src_geom_opt) else {
                bail!("source render geometry presence differs");
            };
            let coll_id = ref_scene.collision_identity(&geometry)?
                == src_scene.collision_identity(&src_geom)?;
            set_field(&mut row, "collision_identical", PyJson::Bool(coll_id));
            if !coll_id {
                bail!("corrected source collision differs from PS2 reference");
            }
            let (Some(ref_model), Some(src_model)) = (&ref_model_opt, &src_model_opt) else {
                if ref_model_opt.is_none() && src_model_opt.is_none() {
                    if let Some(base) = absent_render_baseline(
                        &mut ref_scene,
                        &mut src_scene,
                        identity,
                        &geometry,
                        &src_geom,
                    )? {
                        merge_obj(&mut row, base);
                        return Ok(());
                    }
                }
                bail!(
                    "missing render model: reference={}, source={}",
                    ref_model_opt.is_some(),
                    src_model_opt.is_some()
                );
            };
            let ref_model = ref_model.clone();
            let src_model = src_model.clone();
            let ckey = (
                ref_model.to_string_lossy().into_owned(),
                src_model.to_string_lossy().into_owned(),
                geometry.clone(),
            );
            if !primary_cache.contains_key(&ckey) {
                let m_started = Instant::now();
                let ref_surface = load_surface(&ref_model)?;
                let src_surface = load_surface(&src_model)?;
                let (collision_points, triangles) =
                    ref_scene.collision_samples(&geometry, samples)?;
                let entry = if collision_points.is_empty() {
                    let visual = if ref_surface.triangles == src_surface.triangles {
                        PyJson::obj_ord([
                            ("status", PyJson::Str("pass".to_string())),
                            ("complete", PyJson::Bool(true)),
                            (
                                "method",
                                PyJson::Str("identical_indexed_surface".to_string()),
                            ),
                            ("maximum_observed_m", PyJson::Float(0.0)),
                        ])
                    } else {
                        let a = art_certificate(&ref_surface, &*src_surface, tolerance, max_cells)?;
                        let b = art_certificate(&src_surface, &*ref_surface, tolerance, max_cells)?;
                        let ok = a.get("status").and_then(|v| v.as_str()) == Some("pass")
                            && b.get("status").and_then(|v| v.as_str()) == Some("pass");
                        PyJson::obj_ord([
                            ("complete", PyJson::Bool(ok)),
                            (
                                "status",
                                PyJson::Str(if ok { "pass" } else { "unmeasured" }.to_string()),
                            ),
                            (
                                "method",
                                PyJson::Str("visual_only_bidirectional_hausdorff".to_string()),
                            ),
                            ("reference_to_source", a),
                            ("source_to_reference", b),
                        ])
                    };
                    PrimaryCacheEntry {
                        ref_surface,
                        src_surface,
                        collision_points: Vec::new(),
                        ref_d: Vec::new(),
                        src_d: Vec::new(),
                        art_points: Vec::new(),
                        art_d: Vec::new(),
                        reverse_delta: Vec::new(),
                        triangles,
                        certificate: visual,
                    }
                } else {
                    let ref_d: Vec<f64> = collision_points
                        .iter()
                        .map(|&p| ref_surface.distance(p))
                        .collect();
                    let same_bytes = fs::read(&ref_model)? == fs::read(&src_model)?;
                    let src_d = if same_bytes {
                        ref_d.clone()
                    } else {
                        collision_points
                            .iter()
                            .map(|&p| src_surface.distance(p))
                            .collect()
                    };
                    let art_points = surface_samples(&src_surface, samples)?;
                    let same_art = ref_surface.triangles == src_surface.triangles;
                    let pairs: Vec<(f64, Vec3)> = if same_art {
                        art_points.iter().map(|&p| (0.0, p)).collect()
                    } else {
                        art_points.iter().map(|&p| ref_surface.closest(p)).collect()
                    };
                    let art_d: Vec<f64> = pairs.iter().map(|&(d, _)| d).collect();
                    let reverse_delta: Vec<f64> = if same_art {
                        vec![0.0; art_points.len()]
                    } else {
                        let mut out = Vec::with_capacity(art_points.len());
                        for (&p, &(_, nearest)) in art_points.iter().zip(pairs.iter()) {
                            let d1 = ref_scene.collision_distance(&geometry, p)?;
                            let d2 = ref_scene.collision_distance(&geometry, nearest)?;
                            out.push(d1 - d2);
                        }
                        out
                    };
                    let certificate = continuous_alignment(
                        &ref_scene,
                        &geometry,
                        &ref_surface,
                        &src_surface,
                        tolerance,
                        max_cells,
                        false,
                    )?;
                    PrimaryCacheEntry {
                        ref_surface,
                        src_surface,
                        collision_points,
                        ref_d,
                        src_d,
                        art_points,
                        art_d,
                        reverse_delta,
                        triangles,
                        certificate,
                    }
                };
                if let Some(ref mut cb) = progress {
                    cb(&format!(
                        "{label} {key} model {geometry} {:.3}s",
                        m_started.elapsed().as_secs_f64()
                    ));
                }
                primary_cache.insert(ckey.clone(), entry);
            }
            let cached = &primary_cache[&ckey];
            let certificate = cached.certificate.clone();
            let has_collision_points = !cached.collision_points.is_empty();
            set_field(
                &mut row,
                "collision_triangles",
                PyJson::Int(cached.triangles as i64),
            );
            set_field(&mut row, "surface_certificate", certificate.clone());

            let ref_states = ref_scene.render_states(&geometry, Some(&inst));
            let src_states = src_scene.render_states(&src_geom, Some(&src_inst));
            let all_states: BTreeSet<String> = ref_states
                .keys()
                .chain(src_states.keys())
                .cloned()
                .collect();

            let mut variants: BTreeMap<String, PyJson> = BTreeMap::new();
            for state in &all_states {
                let a = ref_states.get(state).unwrap_or(&ref_states["model"]);
                let b = src_states.get(state).unwrap_or(&src_states["model"]);
                if a == &[Some(ref_model.clone())] && b == &[Some(src_model.clone())] {
                    variants.insert(state.clone(), certificate.clone());
                    continue;
                }
                if a.iter().any(|p| p.is_none()) || b.iter().any(|p| p.is_none()) {
                    variants.insert(
                        state.clone(),
                        PyJson::obj_ord([
                            ("status", PyJson::Str("unmeasured".to_string())),
                            ("complete", PyJson::Bool(false)),
                            (
                                "reason",
                                PyJson::Str("missing configured render-state model".to_string()),
                            ),
                        ]),
                    );
                    continue;
                }
                let ap: Vec<PathBuf> = a.iter().map(|p| p.clone().unwrap()).collect();
                let bp: Vec<PathBuf> = b.iter().map(|p| p.clone().unwrap()).collect();
                let vkey = (
                    ap.iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    bp.iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    geometry.clone(),
                );
                if !variant_cache.contains_key(&vkey) {
                    let r = load_surface_union(&ap)?;
                    let s = load_surface_union(&bp)?;
                    let variant = if has_collision_points {
                        continuous_alignment(
                            &ref_scene, &geometry, &r, &s, tolerance, max_cells, false,
                        )?
                    } else if r.triangles == s.triangles {
                        PyJson::obj_ord([
                            ("status", PyJson::Str("pass".to_string())),
                            ("complete", PyJson::Bool(true)),
                            (
                                "method",
                                PyJson::Str("identical_indexed_surface".to_string()),
                            ),
                            ("maximum_observed_m", PyJson::Float(0.0)),
                        ])
                    } else {
                        let aa = art_certificate(&r, &*s, tolerance, max_cells)?;
                        let bb = art_certificate(&s, &*r, tolerance, max_cells)?;
                        let ok = aa.get("status").and_then(|v| v.as_str()) == Some("pass")
                            && bb.get("status").and_then(|v| v.as_str()) == Some("pass");
                        PyJson::obj_ord([
                            (
                                "status",
                                PyJson::Str(if ok { "pass" } else { "unmeasured" }.to_string()),
                            ),
                            ("complete", PyJson::Bool(ok)),
                            (
                                "method",
                                PyJson::Str("visual_only_bidirectional_hausdorff".to_string()),
                            ),
                            ("reference_to_source", aa),
                            ("source_to_reference", bb),
                        ])
                    };
                    variant_cache.insert(vkey.clone(), variant);
                }
                variants.insert(state.clone(), variant_cache[&vkey].clone());
            }
            set_field(
                &mut row,
                "render_state_certificates",
                PyJson::Obj(variants.clone()),
            );

            let mut opacity: BTreeMap<String, PyJson> = BTreeMap::new();
            let mut draw_deps: BTreeMap<String, PyJson> = BTreeMap::new();
            for state in &all_states {
                let a = ref_states.get(state).unwrap_or(&ref_states["model"]);
                let b = src_states.get(state).unwrap_or(&src_states["model"]);
                if a.iter().any(|p| p.is_none()) || b.iter().any(|p| p.is_none()) {
                    opacity.insert(
                        state.clone(),
                        PyJson::obj_ord([
                            ("status", PyJson::Str("unmeasured".to_string())),
                            (
                                "error",
                                PyJson::Str("missing render-state model".to_string()),
                            ),
                        ]),
                    );
                    continue;
                }
                let ap: Vec<PathBuf> = a.iter().map(|p| p.clone().unwrap()).collect();
                let bp: Vec<PathBuf> = b.iter().map(|p| p.clone().unwrap()).collect();
                let mut a_sigs = Vec::new();
                for p in &ap {
                    if let Some(s) = opacity_signature(p, &mut ref_scene)? {
                        a_sigs.push(PyJson::Str(s));
                    }
                }
                let mut b_sigs = Vec::new();
                for p in &bp {
                    if let Some(s) = opacity_signature(p, &mut src_scene)? {
                        b_sigs.push(PyJson::Str(s));
                    }
                }
                let equal = a_sigs == b_sigs;
                opacity.insert(
                    state.clone(),
                    PyJson::obj_ord([
                        (
                            "status",
                            PyJson::Str(if equal { "pass" } else { "unmeasured" }.to_string()),
                        ),
                        ("reference_sha256", PyJson::Arr(a_sigs)),
                        ("source_sha256", PyJson::Arr(b_sigs)),
                        (
                            "reason",
                            PyJson::Str(
                                if equal {
                                    "identical opacity dependencies"
                                } else {
                                    "different opacity dependencies require visible-surface measurement"
                                }
                                .to_string(),
                            ),
                        ),
                    ]),
                );
                draw_deps.insert(
                    state.clone(),
                    model_dependencies(&mut ref_scene, &mut src_scene, &ap, &bp)?,
                );
            }
            set_field(&mut row, "world_draw_dependencies", PyJson::Obj(draw_deps));
            set_field(
                &mut row,
                "opacity_certificates",
                PyJson::Obj(opacity.clone()),
            );
            set_field(
                &mut row,
                "reference_opacity_basis",
                PyJson::Str("PS2 base textures only".to_string()),
            );
            set_field(
                &mut row,
                "source_opacity_basis",
                PyJson::Str("all present base/enhanced texture tiers".to_string()),
            );
            let lod_eq = ref_scene.lod_switch(&inst, &geometry)?
                == src_scene.lod_switch(&src_inst, &src_geom)?;
            set_field(&mut row, "lod_switch_identical", PyJson::Bool(lod_eq));

            let mut rsw = BTreeMap::new();
            for (state, variant) in &variants {
                let mut dir_map = Vec::new();
                if let Some(entries) = obj_entries(variant) {
                    for (direction, value) in entries {
                        if let Some(pt) = value
                            .get("witness")
                            .and_then(|w| w.get("point"))
                            .and_then(json_to_vec3)
                        {
                            dir_map.push((direction.to_string(), vec3_json(placed(pt, &tr))));
                        }
                    }
                }
                rsw.insert(state.clone(), PyJson::ObjOrd(dir_map));
            }
            set_field(&mut row, "render_state_world_witnesses", PyJson::Obj(rsw));

            let mut local_status = if variants
                .values()
                .any(|v| v.get("status").and_then(|s| s.as_str()) == Some("offender"))
            {
                "offender"
            } else if variants
                .values()
                .any(|v| v.get("status").and_then(|s| s.as_str()) == Some("unmeasured"))
                || opacity
                    .values()
                    .any(|v| v.get("status").and_then(|s| s.as_str()) != Some("pass"))
            {
                "unmeasured"
            } else {
                "pass"
            };
            let cached = &primary_cache[&ckey];
            if cached
                .ref_d
                .iter()
                .zip(cached.src_d.iter())
                .any(|(&a, &b)| b - a > tolerance)
                || cached.reverse_delta.iter().any(|&v| v > tolerance)
            {
                local_status = "offender";
            }
            set_field(
                &mut row,
                "local_object_status",
                PyJson::Str(local_status.to_string()),
            );
            set_field(
                &mut row,
                "local_object_status_kind",
                PyJson::Str(
                    "all-authored-body per-model sample flag; inactive layers and scene partition are not physical-gap proof"
                        .to_string(),
                ),
            );
            set_field(
                &mut row,
                "camera_visibility_identical",
                PyJson::Bool(camera_visibility_identical(
                    &ref_scene, &src_scene, identity,
                )?),
            );
            set_field(
                &mut row,
                "camera_visibility_certificate",
                camera_visibility_certificate(&ref_scene, &src_scene, identity)?,
            );
            let scene_proof_raw = scene_certificates(
                &mut ref_scene,
                &mut src_scene,
                identity,
                &geometry,
                &src_geom,
                &variants,
                tolerance,
                max_cells,
            )?;
            let scene_proof = supplement_states(
                &mut ref_scene,
                &mut src_scene,
                identity,
                &src_states,
                &scene_proof_raw,
                &opacity,
                tolerance,
                max_cells,
            );
            set_field(
                &mut row,
                "scene_surface_certificates",
                PyJson::Obj(scene_proof.clone()),
            );
            let elapsed = started.elapsed().as_secs_f64();
            set_field(&mut row, "measurement_seconds", PyJson::Float(elapsed));
            if elapsed >= 0.1 {
                if let Some(ref mut cb) = progress {
                    cb(&format!(
                        "{label} {key} object {ordinal}:{index} {geometry} {elapsed:.3}s"
                    ));
                }
            }
            let mut sw_map = BTreeMap::new();
            for (state, proof) in &scene_proof {
                if proof.get("method").and_then(|v| v.as_str())
                    == Some("whole_scene_bidirectional_hausdorff")
                {
                    let mut dm = Vec::new();
                    if let Some(entries) = obj_entries(proof) {
                        for (dir, val) in entries {
                            if let Some(pt) = val.get("witness").and_then(|w| w.get("point")) {
                                if !matches!(pt, PyJson::Null) {
                                    dm.push((dir.to_string(), pt.clone()));
                                }
                            }
                        }
                    }
                    sw_map.insert(state.clone(), PyJson::ObjOrd(dm));
                }
            }
            set_field(&mut row, "scene_world_witnesses", PyJson::Obj(sw_map));

            let all_scene_pass = scene_proof
                .values()
                .all(|v| v.get("status").and_then(|s| s.as_str()) == Some("pass"));
            let all_op_ok = opacity.iter().all(|(st, val)| {
                val.get("status").and_then(|s| s.as_str()) == Some("pass")
                    || scene_proof
                        .get(st)
                        .and_then(|p| p.get("method"))
                        .and_then(|m| m.as_str())
                        == Some("absolute_active_contact_bound")
            });
            let variant_status = if all_scene_pass && all_op_ok && lod_eq {
                "pass"
            } else {
                "unmeasured"
            };

            let cached = &primary_cache[&ckey];
            if cached.collision_points.is_empty() {
                let st = if variant_status == "pass" {
                    "baseline_visual_only"
                } else {
                    "unmeasured"
                };
                set_field(&mut row, "status", PyJson::Str(st.to_string()));
                set_field(
                    &mut row,
                    "baseline",
                    PyJson::Str(
                        "PS2 and source both have render art without a geometry collision surface"
                            .to_string(),
                    ),
                );
                if st == "unmeasured" {
                    set_field(
                        &mut row,
                        "error",
                        PyJson::Str(
                            "different visual-only art lacks a continuous correspondence certificate"
                                .to_string(),
                        ),
                    );
                }
                return Ok(());
            }

            let src_tr = parse_transform(&src_inst)?;
            let chosen: Vec<usize> = cached
                .collision_points
                .iter()
                .enumerate()
                .filter(|(_, &p)| ref_scene.in_play(placed(p, &tr)))
                .map(|(i, _)| i)
                .collect();
            set_field(
                &mut row,
                "surface_samples",
                PyJson::Int(cached.collision_points.len() as i64),
            );
            set_field(
                &mut row,
                "playable_samples",
                PyJson::Int(chosen.len() as i64),
            );
            set_field(
                &mut row,
                "diagnostic_maxima_kind",
                PyJson::Str(
                    "sampled lower bounds on maxima; not complete PS2 residual maxima".to_string(),
                ),
            );
            set_field(
                &mut row,
                "diagnostic_percentiles_kind",
                PyJson::Str("percentiles of deterministic diagnostic samples only".to_string()),
            );
            set_field(
                &mut row,
                "diagnostic_collision_basis",
                PyJson::Str(
                    "all authored bodies; includes inactive layers, not an actual player-contact subset"
                        .to_string(),
                ),
            );
            let ref_world: Vec<Vec3> = cached
                .ref_surface
                .vertices
                .iter()
                .map(|&p| placed(p, &tr))
                .collect();
            let src_world: Vec<Vec3> = cached
                .src_surface
                .vertices
                .iter()
                .map(|&p| placed(p, &src_tr))
                .collect();
            let rb = bounds(&ref_world);
            let sb = bounds(&src_world);
            let rb_delta = (0..6)
                .map(|i| (rb[i] - sb[i]).abs())
                .fold(0.0_f64, f64::max);
            set_field(
                &mut row,
                "reference_render_bounds",
                PyJson::Arr(rb.into_iter().map(PyJson::Float).collect()),
            );
            set_field(
                &mut row,
                "source_render_bounds",
                PyJson::Arr(sb.into_iter().map(PyJson::Float).collect()),
            );
            set_field(
                &mut row,
                "render_bounds_max_delta_m",
                PyJson::Float(rb_delta),
            );

            let ref_play: Vec<Vec3> = ref_world
                .iter()
                .copied()
                .filter(|&p| ref_scene.in_play(p))
                .collect();
            let src_play: Vec<Vec3> = src_world
                .iter()
                .copied()
                .filter(|&p| ref_scene.in_play(p))
                .collect();
            let play_bounds = if !ref_play.is_empty() && !src_play.is_empty() {
                let rpb = bounds(&ref_play);
                let spb = bounds(&src_play);
                Some(
                    (0..6)
                        .map(|i| (rpb[i] - spb[i]).abs())
                        .fold(0.0_f64, f64::max),
                )
            } else {
                None
            };
            set_field(
                &mut row,
                "playable_render_bounds_max_delta_m",
                play_bounds.map_or(PyJson::Null, PyJson::Float),
            );
            let bounds_regressed =
                play_bounds.is_some_and(|pb| pb > tolerance) && rb_delta > tolerance;
            set_field(
                &mut row,
                "render_bounds_regressed",
                PyJson::Bool(bounds_regressed),
            );
            let max_opt = |vals: &[f64]| -> PyJson {
                if vals.is_empty() {
                    PyJson::Null
                } else {
                    PyJson::Float(vals.iter().copied().fold(f64::NEG_INFINITY, f64::max))
                }
            };
            let ref_c: Vec<f64> = chosen.iter().map(|&i| cached.ref_d[i]).collect();
            let src_c: Vec<f64> = chosen.iter().map(|&i| cached.src_d[i]).collect();
            let delta: Vec<f64> = chosen
                .iter()
                .map(|&i| cached.src_d[i] - cached.ref_d[i])
                .collect();
            set_field(&mut row, "collision_to_reference_max_m", max_opt(&ref_c));
            set_field(&mut row, "collision_to_source_max_m", max_opt(&src_c));
            set_field(&mut row, "surface_residual_increase_max_m", max_opt(&delta));
            set_field(
                &mut row,
                "surface_residual_increase_p95_m",
                percentile(&delta, 0.95).map_or(PyJson::Null, PyJson::Float),
            );
            set_field(
                &mut row,
                "surface_samples_regressed",
                PyJson::Int(delta.iter().filter(|&&d| d > tolerance).count() as i64),
            );
            let art_chosen: Vec<usize> = cached
                .art_points
                .iter()
                .enumerate()
                .filter(|(_, &p)| ref_scene.in_play(placed(p, &tr)))
                .map(|(i, _)| i)
                .collect();
            let art_delta: Vec<f64> = art_chosen.iter().map(|&i| cached.art_d[i]).collect();
            set_field(
                &mut row,
                "render_to_reference_samples",
                PyJson::Int(art_chosen.len() as i64),
            );
            set_field(&mut row, "render_to_reference_max_m", max_opt(&art_delta));
            set_field(
                &mut row,
                "render_to_reference_p95_m",
                percentile(&art_delta, 0.95).map_or(PyJson::Null, PyJson::Float),
            );
            set_field(
                &mut row,
                "render_to_reference_samples_regressed",
                PyJson::Int(art_delta.iter().filter(|&&d| d > tolerance).count() as i64),
            );
            let rev_play: Vec<f64> = art_chosen
                .iter()
                .map(|&i| cached.reverse_delta[i])
                .collect();
            set_field(
                &mut row,
                "render_to_collision_residual_increase_max_m",
                max_opt(&rev_play),
            );
            set_field(
                &mut row,
                "render_to_collision_samples_regressed",
                PyJson::Int(rev_play.iter().filter(|&&d| d > tolerance).count() as i64),
            );
            let ref_art_in_play = !ref_play.is_empty()
                || surface_samples(&cached.ref_surface, samples)?
                    .into_iter()
                    .any(|p| ref_scene.in_play(placed(p, &tr)));
            let src_art_in_play = !src_play.is_empty() || !art_chosen.is_empty();
            set_field(
                &mut row,
                "reference_art_in_play",
                PyJson::Bool(ref_art_in_play),
            );
            set_field(
                &mut row,
                "source_art_in_play",
                PyJson::Bool(src_art_in_play),
            );
            set_field(&mut row, "status", PyJson::Str(variant_status.to_string()));
            set_field(
                &mut row,
                "coverage",
                PyJson::Str(
                    "complete object, including outside playable bounds and surfaces visible from play"
                        .to_string(),
                ),
            );
            if variant_status == "unmeasured" {
                set_field(
                    &mut row,
                    "error",
                    PyJson::Str(
                        "continuous surface certificate unresolved; see forward/reverse reasons"
                            .to_string(),
                    ),
                );
            }
            let mut ww = Vec::new();
            for dir in ["forward", "reverse"] {
                if let Some(pt) = certificate
                    .get(dir)
                    .and_then(|d| d.get("witness"))
                    .and_then(|w| w.get("point"))
                    .and_then(json_to_vec3)
                {
                    ww.push((dir.to_string(), vec3_json(placed(pt, &tr))));
                }
            }
            if !ww.is_empty() {
                set_field(&mut row, "world_witnesses", PyJson::ObjOrd(ww));
            }
            Ok(())
        })();

        if let Err(exc) = step {
            let msg = exc.to_string();
            set_field(&mut row, "status", PyJson::Str("unmeasured".to_string()));
            set_field(&mut row, "error", PyJson::Str(msg.clone()));
            if msg.starts_with("invalid collision primitive dimensions") {
                if let Some(g) = row
                    .get("geometry")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                {
                    if let Some((_, coll)) = ref_scene.collisions.get(&g) {
                        if let Ok(tr) = parse_transform(&inst) {
                            let mut invalid = Vec::new();
                            for prim in coll.get("prims").and_then(|v| v.as_arr()).unwrap_or(&[]) {
                                let kind = prim.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                                let used: &[usize] = match kind {
                                    "box" => &[0, 1, 2],
                                    "sphere" => &[0],
                                    "cylinder" => &[0, 1],
                                    _ => &[],
                                };
                                let dims = prim.get("dims").and_then(|v| v.as_arr()).unwrap_or(&[]);
                                let is_bad = dims.len() != 3
                                    || used.iter().any(|&ui| {
                                        dims[ui].as_f64().is_none_or(|v| !v.is_finite() || v < 0.0)
                                    });
                                if is_bad {
                                    let ptr = prim
                                        .get("translation")
                                        .and_then(json_to_vec3)
                                        .unwrap_or([0.0; 3]);
                                    invalid.push(PyJson::obj_ord([
                                        ("name", prim.get("name").cloned().unwrap_or(PyJson::Null)),
                                        ("kind", prim.get("kind").cloned().unwrap_or(PyJson::Null)),
                                        ("dims", prim.get("dims").cloned().unwrap_or(PyJson::Null)),
                                        (
                                            "used_dimensions",
                                            PyJson::Arr(
                                                used.iter()
                                                    .map(|&u| PyJson::Int(u as i64))
                                                    .collect(),
                                            ),
                                        ),
                                        ("mask", prim.get("mask").cloned().unwrap_or(PyJson::Null)),
                                        ("world_location", vec3_json(placed(ptr, &tr))),
                                    ]));
                                }
                            }
                            set_field(
                                &mut row,
                                "invalid_collision_primitives",
                                PyJson::Arr(invalid),
                            );
                        }
                    }
                }
            }
            if let Some(base) =
                native_anomaly_identity(&mut ref_scene, &mut src_scene, identity, &msg)
            {
                merge_obj(&mut row, base);
                remove_field(&mut row, "error");
            }
            if msg.starts_with("unresolved placed class") {
                match unresolved_class_baseline(&mut ref_scene, &mut src_scene, identity) {
                    Ok(Some(base)) => {
                        merge_obj(&mut row, base);
                        remove_field(&mut row, "error");
                    }
                    Ok(None) => {}
                    Err(be) => set_field(&mut row, "baseline_error", PyJson::Str(be.to_string())),
                }
            }
        }
        rows.push(row);
    }

    let extra_count = src_scene
        .instances
        .iter()
        .filter(|(id, _)| !ref_scene.instance_index.contains_key(id))
        .count();
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for r in &rows {
        if let Some(st) = r.get("status").and_then(|v| v.as_str()) {
            *counts.entry(st.to_string()).or_insert(0) += 1;
        }
    }
    let counts_json = PyJson::Obj(
        counts
            .into_iter()
            .map(|(k, v)| (k, PyJson::Int(v)))
            .collect(),
    );
    let terrain = terrain_map(reference, other, key);
    let attachment = attachment_map(reference, other, key);
    Ok(PyJson::obj_ord([
        ("source", PyJson::Str(label.to_string())),
        ("map", PyJson::Str(key.to_string())),
        ("placements", PyJson::Int(rows.len() as i64)),
        ("extra_source_placements", PyJson::Int(extra_count as i64)),
        ("counts", counts_json),
        ("objects", PyJson::Arr(rows)),
        ("terrain", terrain),
        ("attachment", attachment),
    ]))
}

pub use crate::alignment::collision_cli::{certificate_problems, run_check, run_validate_report};
