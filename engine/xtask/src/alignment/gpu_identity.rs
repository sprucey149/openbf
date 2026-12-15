//! World draw GPU roundoff envelopes (scripts/render_gpu_bounds.py) and
//! native anomaly exact-input identity proofs (scripts/render_identity_baseline.py).

use crate::alignment::fingerprint::{digest, glb_geometry, obj_entries, safe_child, GlbDoc};
use crate::alignment::model_deps::{dependency_problems as model_dep_problems, model_dependencies};
use crate::alignment::pynum::py_sum;
use crate::alignment::query_frame::f32_checked;
use crate::alignment::scene::{
    load_surface_union, parse_transform, InstanceId, Scene, SceneSurface,
};
use crate::alignment::surface::{art_certificate, require_rigid, v_dot, Surface, Tri3};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

// ---- render_gpu_bounds.py ----

fn finite_ge(val: Option<&PyJson>, min: f64) -> bool {
    match val {
        Some(PyJson::Int(i)) => (*i as f64) >= min,
        Some(PyJson::Float(f)) => f.is_finite() && *f >= min,
        _ => false,
    }
}

pub fn valid_ids(val: Option<&PyJson>) -> bool {
    let Some(arr) = val.and_then(|v| v.as_arr()) else {
        return false;
    };
    if arr.is_empty() {
        return false;
    }
    let mut seen = BTreeSet::new();
    for row in arr {
        let Some(pair) = row.as_arr() else {
            return false;
        };
        if pair.len() != 2 {
            return false;
        }
        let (Some(a), Some(b)) = (pair[0].as_i64(), pair[1].as_i64()) else {
            return false;
        };
        if a < 0 || b < 0 || !seen.insert((a, b)) {
            return false;
        }
    }
    true
}

pub fn envelope_problems(data: &PyJson) -> Vec<String> {
    if !matches!(data, PyJson::Obj(_) | PyJson::ObjOrd(_)) {
        return vec!["invalid world GPU envelope".to_string()];
    }
    for k in [
        "error_m",
        "local_coordinate_extent_m",
        "translation_extent_m",
        "matrix_row_sum",
    ] {
        if !finite_ge(data.get(k), 0.0) {
            return vec!["invalid world GPU envelope".to_string()];
        }
    }
    let rows = data.get("matrix_row_sum").unwrap().as_f64().unwrap();
    let ext = data
        .get("local_coordinate_extent_m")
        .unwrap()
        .as_f64()
        .unwrap();
    let mov = data.get("translation_extent_m").unwrap().as_f64().unwrap();
    let err = data.get("error_m").unwrap().as_f64().unwrap();
    let magnitude = rows * ext + mov + 1.0;
    if !magnitude.is_finite() || magnitude >= 2.0_f64.powi(124) {
        return vec!["unsupported overflowing world GPU transform".to_string()];
    }
    let expected = 32.0 * 2.0_f64.powi(-23) * magnitude;
    if err < expected {
        vec!["underreported world GPU envelope".to_string()]
    } else {
        Vec::new()
    }
}

pub fn draw_envelope(paths: &[PathBuf], instance: &PyJson) -> Result<PyJson> {
    let local = load_surface_union(paths)?;
    let mut extent = 1.0_f64;
    for p in &local.vertices {
        for &v in p {
            let a = v.abs();
            if a > extent {
                extent = a;
            }
        }
    }
    let tr = parse_transform(instance)?;
    let mut rows = 0.0_f64;
    for r in 0..3 {
        let s = py_sum(tr.rotation.iter().map(|col| col[r].abs()));
        if s > rows {
            rows = s;
        }
    }
    let movement = tr.translation[0]
        .abs()
        .max(tr.translation[1].abs())
        .max(tr.translation[2].abs());
    for c in 0..3 {
        for &v in &tr.rotation[c] {
            f32_checked(v)?;
        }
        f32_checked(tr.translation[c])?;
    }
    let bound = (32.0 * 2.0_f64.powi(-23) * (rows * extent + movement + 1.0)).next_up();
    let result = PyJson::obj_ord([
        ("error_m", PyJson::Float(bound)),
        ("local_coordinate_extent_m", PyJson::Float(extent)),
        ("translation_extent_m", PyJson::Float(movement)),
        ("matrix_row_sum", PyJson::Float(rows)),
    ]);
    let probs = envelope_problems(&result);
    if !probs.is_empty() {
        bail!("{}", probs.join("; "));
    }
    Ok(result)
}

fn pose_partition(paths: &[PathBuf]) -> Result<Vec<Vec<Vec<Tri3>>>> {
    let mut result = Vec::with_capacity(paths.len());
    for path in paths {
        let glb = GlbDoc::read(path)?;
        let mut parts = Vec::new();
        for mesh in glb
            .doc
            .get("meshes")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            for p in mesh
                .get("primitives")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
            {
                let pos_i = p
                    .get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| anyhow::anyhow!("missing POSITION"))?
                    as usize;
                let idx_i = p
                    .get("indices")
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| anyhow::anyhow!("missing indices"))?
                    as usize;
                let positions = glb.accessor_vec3(pos_i)?;
                let indices = glb.accessor_u32(idx_i)?;
                parts.push(Surface::new(&positions, &indices)?.triangles);
            }
        }
        result.push(parts);
    }
    Ok(result)
}

pub fn exact_draw_inputs(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
) -> Result<bool> {
    let x = reference
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?;
    let y = source
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing source instance"))?;
    if x.get("rotation") != y.get("rotation") || x.get("translation") != y.get("translation") {
        return Ok(false);
    }
    if load_surface_union(a)?.triangles != load_surface_union(b)?.triangles {
        return Ok(false);
    }
    let rc = reference.resolve_class(x)?;
    let sc = source.resolve_class(y)?;
    if rc.get("door") != sc.get("door") || rc.get("turret_rig") != sc.get("turret_rig") {
        return Ok(false);
    }
    let has_rig = rc
        .get("door")
        .is_some_and(|v| !matches!(v, PyJson::Null | PyJson::Bool(false)))
        || rc
            .get("turret_rig")
            .is_some_and(|v| !matches!(v, PyJson::Null | PyJson::Bool(false)));
    if has_rig {
        return Ok(pose_partition(a)? == pose_partition(b)?);
    }
    Ok(true)
}

pub fn group_bounds(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
) -> Result<PyJson> {
    if exact_draw_inputs(reference, source, identity, a, b)? {
        return Ok(PyJson::obj_ord([
            ("schema", PyJson::Int(1)),
            ("status", PyJson::Str("pass".to_string())),
            ("complete", PyJson::Bool(true)),
            (
                "method",
                PyJson::Str("identical_position_and_pose_inputs".to_string()),
            ),
            ("reference_error_m", PyJson::Float(0.0)),
            ("source_error_m", PyJson::Float(0.0)),
            ("stretch_upper", PyJson::Float(1.0)),
            (
                "placement_ids",
                PyJson::Arr(vec![PyJson::Arr(vec![
                    PyJson::Int(identity.0 as i64),
                    PyJson::Int(identity.1 as i64),
                ])]),
            ),
        ]));
    }
    let target_class = reference
        .get_instance(identity)
        .and_then(|v| v.get("class"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cache_key = (
        target_class.clone(),
        a.iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        b.iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
    );
    if let Some(hit) = source.world_gpu_bounds_cache.get(&cache_key) {
        return Ok(hit.clone());
    }

    let ref_instances = reference.instances.clone();
    let mut records = Vec::new();
    let mut er = 0.0_f64;
    let mut es = 0.0_f64;
    let mut stretch = 1.0_f64;

    for (key_id, x) in ref_instances {
        if x.get("class").and_then(|v| v.as_str()) != Some(target_class.as_str()) {
            continue;
        }
        let Some(y) = source.get_instance(key_id).cloned() else {
            continue;
        };
        let step: Result<()> = (|| {
            let (rg_opt, _) = reference.resolve(&x)?;
            let (sg_opt, _) = source.resolve(&y)?;
            let (Some(rg), Some(sg)) = (rg_opt, sg_opt) else {
                return Ok(());
            };
            let rs = reference.render_states(&rg, Some(&x));
            let ss = source.render_states(&sg, Some(&y));
            let all_states: BTreeSet<&String> = rs.keys().chain(ss.keys()).collect();
            let a_opt: Vec<Option<PathBuf>> = a.iter().cloned().map(Some).collect();
            let b_opt: Vec<Option<PathBuf>> = b.iter().cloned().map(Some).collect();
            let matched = all_states.iter().any(|st| {
                let ra = rs.get(*st).unwrap_or(&rs["model"]);
                let sb = ss.get(*st).unwrap_or(&ss["model"]);
                ra == &a_opt && sb == &b_opt
            });
            if !matched {
                return Ok(());
            }
            let trx = parse_transform(&x)?;
            let try_ = parse_transform(&y)?;
            require_rigid(&trx)?;
            require_rigid(&try_)?;
            if x != y {
                bail!("world draw placement differs from corrected reference");
            }
            let lr = reference.borrow_lifetime(&x);
            let ls = source.borrow_lifetime(&y);
            if lr.get("eligible").and_then(|v| v.as_bool()) != Some(true)
                || ls.get("eligible").and_then(|v| v.as_bool()) != Some(true)
            {
                bail!("nonidentity moving/lifetime inputs lack an all-pose world draw bound");
            }
            let re = draw_envelope(a, &x)?;
            let se = draw_envelope(b, &y)?;
            let mut max_gram = 0.0_f64;
            for i in 0..3 {
                let row_sum = py_sum((0..3).map(|j| v_dot(trx.rotation[i], trx.rotation[j]).abs()));
                if row_sum > max_gram {
                    max_gram = row_sum;
                }
            }
            let scale = 1.0_f64.max(max_gram.sqrt() + 1e-12);
            er = er.max(re.get("error_m").and_then(|v| v.as_f64()).unwrap_or(0.0));
            es = es.max(se.get("error_m").and_then(|v| v.as_f64()).unwrap_or(0.0));
            stretch = stretch.max(scale);
            records.push(PyJson::obj_ord([
                (
                    "identity",
                    PyJson::Arr(vec![
                        PyJson::Int(key_id.0 as i64),
                        PyJson::Int(key_id.1 as i64),
                    ]),
                ),
                ("reference", re),
                ("source", se),
                ("stretch_upper", PyJson::Float(scale)),
            ]));
            Ok(())
        })();
        if let Err(exc) = step {
            let val = PyJson::obj_ord([
                ("schema", PyJson::Int(1)),
                ("status", PyJson::Str("unmeasured".to_string())),
                ("complete", PyJson::Bool(false)),
                ("reason", PyJson::Str(exc.to_string())),
                (
                    "placement_ids",
                    PyJson::Arr(vec![PyJson::Arr(vec![
                        PyJson::Int(identity.0 as i64),
                        PyJson::Int(identity.1 as i64),
                    ])]),
                ),
            ]);
            source.world_gpu_bounds_cache.insert(cache_key, val.clone());
            return Ok(val);
        }
    }
    if records.is_empty() {
        bail!("world GPU placement domain empty");
    }
    let placement_ids: Vec<PyJson> = records
        .iter()
        .map(|r| r.get("identity").cloned().unwrap_or(PyJson::Null))
        .collect();
    let inputs_sha = digest(&PyJson::Arr(records.clone()))?;
    let result = PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("status", PyJson::Str("pass".to_string())),
        ("complete", PyJson::Bool(true)),
        (
            "method",
            PyJson::Str("all_static_placement_roundoff_envelopes".to_string()),
        ),
        ("reference_error_m", PyJson::Float(er)),
        ("source_error_m", PyJson::Float(es)),
        ("stretch_upper", PyJson::Float(stretch)),
        ("placement_ids", PyJson::Arr(placement_ids)),
        ("placements", PyJson::Arr(records)),
        ("inputs_sha256", PyJson::Str(inputs_sha)),
    ]);
    source
        .world_gpu_bounds_cache
        .insert(cache_key, result.clone());
    Ok(result)
}

pub fn bounds_problems(receipt: &PyJson, _tolerance: f64) -> Vec<String> {
    if !matches!(receipt, PyJson::Obj(_) | PyJson::ObjOrd(_))
        || receipt.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || receipt.get("status").and_then(|v| v.as_str()) != Some("pass")
        || receipt.get("complete").and_then(|v| v.as_bool()) != Some(true)
    {
        return vec!["missing complete world GPU transform bound".to_string()];
    }
    if !valid_ids(receipt.get("placement_ids"))
        || !finite_ge(receipt.get("stretch_upper"), 1.0)
        || !finite_ge(receipt.get("reference_error_m"), 0.0)
        || !finite_ge(receipt.get("source_error_m"), 0.0)
    {
        return vec!["invalid world GPU placement bounds".to_string()];
    }
    let method = receipt.get("method").and_then(|v| v.as_str());
    let ref_err = receipt.get("reference_error_m").unwrap().as_f64().unwrap();
    let src_err = receipt.get("source_error_m").unwrap().as_f64().unwrap();
    let stretch = receipt.get("stretch_upper").unwrap().as_f64().unwrap();
    if method == Some("identical_position_and_pose_inputs") {
        return if ref_err == 0.0 && src_err == 0.0 && stretch == 1.0 {
            Vec::new()
        } else {
            vec!["invalid exact draw cancellation".to_string()]
        };
    }
    if method != Some("all_static_placement_roundoff_envelopes") {
        return vec!["unknown world GPU bound method".to_string()];
    }
    let Some(rows) = receipt.get("placements").and_then(|v| v.as_arr()) else {
        return vec!["incomplete world GPU placement catalog".to_string()];
    };
    let ids = receipt.get("placement_ids").unwrap().as_arr().unwrap();
    if rows.is_empty()
        || rows
            .iter()
            .any(|r| !matches!(r, PyJson::Obj(_) | PyJson::ObjOrd(_)))
    {
        return vec!["incomplete world GPU placement catalog".to_string()];
    }
    let row_ids: Vec<PyJson> = rows
        .iter()
        .map(|r| r.get("identity").cloned().unwrap_or(PyJson::Null))
        .collect();
    if row_ids != ids
        || digest(&PyJson::Arr(rows.to_vec())).ok().as_deref()
            != receipt.get("inputs_sha256").and_then(|v| v.as_str())
    {
        return vec!["incomplete world GPU placement catalog".to_string()];
    }
    for row in rows {
        if !finite_ge(row.get("stretch_upper"), 1.0)
            || row.get("stretch_upper").unwrap().as_f64().unwrap() > stretch
        {
            return vec!["world GPU stretch maximum omits a placement".to_string()];
        }
        for (side, max_err) in [("reference", ref_err), ("source", src_err)] {
            let data = row.get(side).unwrap_or(&PyJson::Null);
            let probs = envelope_problems(data);
            if !probs.is_empty() {
                return probs;
            }
            if data.get("error_m").unwrap().as_f64().unwrap() > max_err {
                return vec!["world GPU maximum omits a placement".to_string()];
            }
        }
    }
    Vec::new()
}

#[allow(clippy::too_many_arguments)]
pub fn placed_certificate(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
    forward_in: &PyJson,
    reverse_in: &PyJson,
    tolerance: f64,
    max_cells: usize,
) -> Result<PyJson> {
    let gpu = group_bounds(reference, source, identity, a, b)?;
    if gpu.get("status").and_then(|v| v.as_str()) != Some("pass") {
        return Ok(PyJson::obj_ord([
            ("status", PyJson::Str("unmeasured".to_string())),
            ("complete", PyJson::Bool(false)),
            (
                "method",
                PyJson::Str("placed_object_bidirectional_hausdorff".to_string()),
            ),
            ("reason", gpu.get("reason").cloned().unwrap_or(PyJson::Null)),
            ("world_gpu_bounds", gpu),
        ]));
    }
    let scale = gpu
        .get("stretch_upper")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);
    let guard = gpu
        .get("reference_error_m")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        + gpu
            .get("source_error_m")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
    let budget = (tolerance - guard) / scale;
    let (forward, reverse) = if gpu.get("method").and_then(|v| v.as_str())
        == Some("identical_position_and_pose_inputs")
    {
        let exact = PyJson::obj_ord([
            ("status", PyJson::Str("pass".to_string())),
            ("complete", PyJson::Bool(true)),
            (
                "method",
                PyJson::Str("identical_indexed_surface".to_string()),
            ),
            ("maximum_observed_m", PyJson::Float(0.0)),
        ]);
        (exact.clone(), exact)
    } else if budget <= 0.0 {
        return Ok(PyJson::obj_ord([
            ("status", PyJson::Str("unmeasured".to_string())),
            ("complete", PyJson::Bool(false)),
            (
                "method",
                PyJson::Str("placed_object_bidirectional_hausdorff".to_string()),
            ),
            ("world_gpu_bounds", gpu),
            (
                "reason",
                PyJson::Str("world GPU draw envelopes consume the added-gap budget".to_string()),
            ),
        ]));
    } else {
        let enough = |val: &PyJson| -> bool {
            let upper = val
                .get("certified_upper_m")
                .or_else(|| val.get("maximum_observed_m"))
                .and_then(|v| v.as_f64());
            val.get("status").and_then(|v| v.as_str()) == Some("pass")
                && upper.is_some_and(|u| u <= budget)
        };
        if enough(forward_in) && enough(reverse_in) {
            (forward_in.clone(), reverse_in.clone())
        } else {
            let r = load_surface_union(a)?;
            let s = load_surface_union(b)?;
            (
                art_certificate(&r, &*s, budget, max_cells)?,
                art_certificate(&s, &*r, budget, max_cells)?,
            )
        }
    };
    let passed = forward.get("status").and_then(|v| v.as_str()) == Some("pass")
        && reverse.get("status").and_then(|v| v.as_str()) == Some("pass");
    Ok(PyJson::obj_ord([
        (
            "status",
            PyJson::Str(if passed { "pass" } else { "unmeasured" }.to_string()),
        ),
        ("complete", PyJson::Bool(passed)),
        (
            "method",
            PyJson::Str("placed_object_bidirectional_hausdorff".to_string()),
        ),
        ("world_gpu_bounds", gpu),
        ("reference_to_source", forward),
        ("source_to_reference", reverse),
        ("stretch_upper", PyJson::Float(scale)),
    ]))
}

pub fn scene_bounds(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
    target_a: &SceneSurface,
    target_b: &SceneSurface,
) -> Result<PyJson> {
    let own_a = draw_envelope(
        a,
        reference
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?,
    )?;
    let own_b = draw_envelope(
        b,
        source
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing source instance"))?,
    )?;
    let mut refs = Vec::with_capacity(target_a.entries.len());
    for e in &target_a.entries {
        refs.push(draw_envelope(&e.paths, &e.instance)?);
    }
    let mut srcs = Vec::with_capacity(target_b.entries.len());
    for e in &target_b.entries {
        srcs.push(draw_envelope(&e.paths, &e.instance)?);
    }
    let max_s = srcs
        .iter()
        .filter_map(|v| v.get("error_m").and_then(|x| x.as_f64()))
        .fold(0.0_f64, f64::max);
    let max_r = refs
        .iter()
        .filter_map(|v| v.get("error_m").and_then(|x| x.as_f64()))
        .fold(0.0_f64, f64::max);
    let fwd_err = own_a.get("error_m").unwrap().as_f64().unwrap() + max_s;
    let rev_err = own_b.get("error_m").unwrap().as_f64().unwrap() + max_r;
    Ok(PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("status", PyJson::Str("pass".to_string())),
        ("complete", PyJson::Bool(true)),
        (
            "method",
            PyJson::Str("eligible_scene_candidate_envelopes".to_string()),
        ),
        ("reference_own", own_a),
        ("source_own", own_b),
        ("reference_targets", PyJson::Arr(refs)),
        ("source_targets", PyJson::Arr(srcs)),
        ("forward_error_m", PyJson::Float(fwd_err)),
        ("reverse_error_m", PyJson::Float(rev_err)),
    ]))
}

pub fn scene_bounds_problems(receipt: &PyJson) -> Vec<String> {
    if !matches!(receipt, PyJson::Obj(_) | PyJson::ObjOrd(_))
        || receipt.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || receipt.get("status").and_then(|v| v.as_str()) != Some("pass")
        || receipt.get("complete").and_then(|v| v.as_bool()) != Some(true)
        || receipt.get("method").and_then(|v| v.as_str())
            != Some("eligible_scene_candidate_envelopes")
    {
        return vec!["missing scene GPU envelope".to_string()];
    }
    let (Some(refs), Some(srcs)) = (
        receipt.get("reference_targets").and_then(|v| v.as_arr()),
        receipt.get("source_targets").and_then(|v| v.as_arr()),
    ) else {
        return vec!["missing scene GPU candidates".to_string()];
    };
    if refs.is_empty() || srcs.is_empty() {
        return vec!["missing scene GPU candidates".to_string()];
    }
    let own_a = receipt.get("reference_own").unwrap_or(&PyJson::Null);
    let own_b = receipt.get("source_own").unwrap_or(&PyJson::Null);
    for row in [own_a, own_b]
        .into_iter()
        .chain(refs.iter())
        .chain(srcs.iter())
    {
        let probs = envelope_problems(row);
        if !probs.is_empty() {
            return probs;
        }
    }
    let max_s = srcs
        .iter()
        .map(|v| v.get("error_m").unwrap().as_f64().unwrap())
        .fold(0.0_f64, f64::max);
    let max_r = refs
        .iter()
        .map(|v| v.get("error_m").unwrap().as_f64().unwrap())
        .fold(0.0_f64, f64::max);
    let fwd = own_a.get("error_m").unwrap().as_f64().unwrap() + max_s;
    let rev = own_b.get("error_m").unwrap().as_f64().unwrap() + max_r;
    if !finite_ge(receipt.get("forward_error_m"), 0.0)
        || !finite_ge(receipt.get("reverse_error_m"), 0.0)
        || receipt.get("forward_error_m").unwrap().as_f64().unwrap() != fwd
        || receipt.get("reverse_error_m").unwrap().as_f64().unwrap() != rev
    {
        return vec!["scene GPU sums omit a candidate".to_string()];
    }
    Vec::new()
}

// ---- render_identity_baseline.py ----

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

pub fn control_fingerprints(
    scene: &mut Scene,
    identity: InstanceId,
    geometry: &str,
) -> Result<PyJson> {
    let inst = scene
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing instance"))?
        .clone();
    let (folder, collision) = scene
        .collisions
        .get(geometry)
        .ok_or_else(|| anyhow::anyhow!("missing collision"))?
        .clone();
    let cls = scene.resolve_class(&inst)?.clone();
    let inst_cls = inst
        .get("class")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cls_name = cls
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut names = vec![inst_cls];
    if !names.contains(&cls_name) {
        names.push(cls_name);
    }
    let mut chains = Vec::new();
    {
        let ci = scene.class_inputs()?;
        for n in &names {
            let (rows, sha) = ci.chain(n)?;
            chains.push(PyJson::Arr(vec![
                PyJson::Str(n.to_ascii_lowercase()),
                PyJson::Arr(vec![PyJson::Arr(rows), PyJson::Str(sha)]),
            ]));
        }
    }
    let mut controls_entries = Vec::new();
    if let Some(entries) = obj_entries(&scene.doc) {
        for (k, v) in entries {
            if k != "texture_tier2" && k != "texture_tiers" {
                controls_entries.push((k.to_string(), v.clone()));
            }
        }
    }
    let classes_obj = PyJson::Obj(scene.classes.clone());
    let geoms_obj = PyJson::Obj(scene.geometries.clone());
    let placements_arr: Vec<PyJson> = scene
        .instances
        .iter()
        .map(|&(id, ref v)| {
            PyJson::Arr(vec![
                PyJson::Arr(vec![PyJson::Int(id.0 as i64), PyJson::Int(id.1 as i64)]),
                v.clone(),
            ])
        })
        .collect();
    let pol = scene.collision_policy(&inst)?;
    let coll_sem = scene
        .collision_identity(geometry)?
        .ok_or_else(|| anyhow::anyhow!("missing collision semantic identity"))?;
    let coll_glb_sha = match collision
        .get("glb")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        Some(rel) => PyJson::Str(sha256_bytes(&fs::read(safe_child(&folder, rel)?)?)),
        None => PyJson::Null,
    };
    Ok(PyJson::obj_ord([
        (
            "manifest_sha256",
            PyJson::Str(digest(&PyJson::ObjOrd(controls_entries))?),
        ),
        ("merged_classes_sha256", PyJson::Str(digest(&classes_obj)?)),
        ("merged_geometries_sha256", PyJson::Str(digest(&geoms_obj)?)),
        (
            "placements_sha256",
            PyJson::Str(digest(&PyJson::Arr(placements_arr))?),
        ),
        (
            "raw_class_chains_sha256",
            PyJson::Str(digest(&PyJson::Arr(chains))?),
        ),
        ("resolved_policy_sha256", PyJson::Str(digest(&pol)?)),
        ("collision_semantic_sha256", PyJson::Str(coll_sem)),
        ("collision_record_sha256", PyJson::Str(digest(&collision)?)),
        ("collision_glb_sha256", coll_glb_sha),
    ]))
}

pub fn native_anomaly_identity(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    error: &str,
) -> Option<PyJson> {
    native_identity(reference, source, identity, error)
        .ok()
        .flatten()
}

fn native_identity(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    text: &str,
) -> Result<Option<PyJson>> {
    let missing_texture = text.starts_with("nonopaque material has no measured texture:");
    let signed_box = text.starts_with("invalid collision primitive dimensions: box");
    if !missing_texture && !signed_box {
        return Ok(None);
    }
    let inst = reference
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?
        .clone();
    let other = source
        .get_instance(identity)
        .ok_or_else(|| anyhow::anyhow!("missing source instance"))?
        .clone();
    let (Some(geometry), Some(_)) = reference.resolve(&inst)? else {
        return Ok(None);
    };
    let (Some(src_geom), Some(_)) = source.resolve(&other)? else {
        return Ok(None);
    };
    let a = control_fingerprints(reference, identity, &geometry)?;
    let b = control_fingerprints(source, identity, &src_geom)?;
    if a != b {
        return Ok(None);
    }
    if signed_box {
        let (_, entry) = reference
            .collisions
            .get(&geometry)
            .ok_or_else(|| anyhow::anyhow!("missing collision"))?;
        let has_bad = entry
            .get("prims")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .any(|p| {
                p.get("kind").and_then(|v| v.as_str()) == Some("box")
                    && p.get("dims").and_then(|v| v.as_arr()).is_some_and(|d| {
                        d.len() == 3
                            && d.iter().all(|v| v.as_f64().is_some_and(f64::is_finite))
                            && d.iter().any(|v| v.as_f64().unwrap() < 0.0)
                    })
            });
        if !has_bad {
            return Ok(None);
        }
    }
    let ref_states = reference.render_states(&geometry, Some(&inst));
    let src_states = source.render_states(&src_geom, Some(&other));
    if ref_states.keys().collect::<BTreeSet<_>>() != src_states.keys().collect::<BTreeSet<_>>() {
        return Ok(None);
    }
    let mut dependencies: BTreeMap<String, PyJson> = BTreeMap::new();
    let mut model_files: BTreeMap<String, PyJson> = BTreeMap::new();
    for (state, r_opt) in &ref_states {
        let s_opt = &src_states[state];
        if r_opt.len() != s_opt.len()
            || r_opt.iter().any(|p| p.is_none())
            || s_opt.iter().any(|p| p.is_none())
        {
            return Ok(None);
        }
        let r_paths: Vec<PathBuf> = r_opt.iter().map(|p| p.clone().unwrap()).collect();
        let s_paths: Vec<PathBuf> = s_opt.iter().map(|p| p.clone().unwrap()).collect();
        let mut pairs = Vec::new();
        for (rp, sp) in r_paths.iter().zip(s_paths.iter()) {
            let sha = sha256_bytes(&fs::read(rp)?);
            if sha256_bytes(&fs::read(sp)?) != sha {
                return Ok(None);
            }
            let glb = GlbDoc::read(rp)?;
            let ver_ok = glb
                .doc
                .get("asset")
                .and_then(|a| a.get("version"))
                .and_then(|v| v.as_str())
                == Some("2.0");
            let has_req = glb
                .doc
                .get("extensionsRequired")
                .and_then(|v| v.as_arr())
                .is_some_and(|a| !a.is_empty());
            if !ver_ok || has_req {
                return Ok(None);
            }
            let (positions, indices) = glb_geometry(rp)?;
            if positions.is_empty()
                || indices.is_empty()
                || indices.len() % 3 != 0
                || positions.iter().any(|p| !p.iter().all(|v| v.is_finite()))
                || indices.iter().any(|&i| (i as usize) >= positions.len())
            {
                return Ok(None);
            }
            let bad_mat = glb
                .doc
                .get("materials")
                .and_then(|v| v.as_arr())
                .unwrap_or(&[])
                .iter()
                .any(|m| {
                    !matches!(
                        m.get("alphaMode")
                            .and_then(|v| v.as_str())
                            .unwrap_or("OPAQUE"),
                        "OPAQUE" | "MASK" | "BLEND"
                    )
                });
            if bad_mat {
                return Ok(None);
            }
            pairs.push(PyJson::obj_ord([
                ("reference_sha256", PyJson::Str(sha.clone())),
                ("source_sha256", PyJson::Str(sha)),
            ]));
        }
        let receipt = model_dependencies(reference, source, &r_paths, &s_paths)?;
        if receipt.get("status").and_then(|v| v.as_str()) != Some("pass")
            || !model_dep_problems(&receipt).is_empty()
        {
            return Ok(None);
        }
        dependencies.insert(state.clone(), receipt);
        model_files.insert(state.clone(), PyJson::Arr(pairs));
    }

    let ref_ci = {
        let ci = reference.class_inputs()?;
        PyJson::obj_ord([
            ("sha256", PyJson::Str(ci.sha256.clone())),
            ("files", PyJson::Int(ci.files as i64)),
        ])
    };
    let src_ci = {
        let ci = source.class_inputs()?;
        PyJson::obj_ord([
            ("sha256", PyJson::Str(ci.sha256.clone())),
            ("files", PyJson::Int(ci.files as i64)),
        ])
    };
    let same_root =
        fs::canonicalize(&reference.assets).ok() == fs::canonicalize(&source.assets).ok();
    let mf_json = PyJson::Obj(model_files);
    let mf_sha = digest(&mf_json)?;
    Ok(Some(PyJson::obj_ord([
        ("status", PyJson::Str("baseline_input_identity".to_string())),
        (
            "baseline",
            PyJson::Str(
                "Exact physics, control, model and effective draw identity proves zero increase; the native anomaly is retained and no absolute surface interpretation is inferred"
                    .to_string(),
            ),
        ),
        ("layer_ordinal", PyJson::Int(identity.0 as i64)),
        ("index", PyJson::Int(identity.1 as i64)),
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
        ("geometry", PyJson::Str(geometry)),
        (
            "placement_identity",
            PyJson::Arr(vec![
                PyJson::Int(identity.0 as i64),
                PyJson::Int(identity.1 as i64),
            ]),
        ),
        ("placement_input", inst.clone()),
        ("placement_input_sha256", PyJson::Str(digest(&inst)?)),
        (
            "anomaly_kind",
            PyJson::Str(
                if signed_box {
                    "signed_box_dimensions"
                } else {
                    "missing_texture_resolution"
                }
                .to_string(),
            ),
        ),
        ("native_anomaly", PyJson::Str(text.to_string())),
        ("reference_identical_input_root", PyJson::Bool(same_root)),
        ("physics_and_visible_inputs_identical", PyJson::Bool(true)),
        (
            "input_identity_evidence",
            PyJson::obj_ord([("reference", a), ("source", b)]),
        ),
        ("model_files", mf_json),
        (
            "raw_class_inventories",
            PyJson::obj_ord([("reference", ref_ci), ("source", src_ci)]),
        ),
        ("actual_draw_coverage_identical", PyJson::Bool(true)),
        ("world_draw_dependencies", PyJson::Obj(dependencies)),
        ("manifest_class_geometry_identity", PyJson::Bool(true)),
        ("render_program_inputs_sha256", PyJson::Str(mf_sha)),
        ("residual_increase_certified_upper_m", PyJson::Float(0.0)),
        ("absolute_visible_residual_measured", PyJson::Bool(false)),
        ("class_collision_identical", PyJson::Bool(true)),
        ("collision_identical", PyJson::Bool(true)),
    ])))
}

pub fn identity_problems(row: &PyJson) -> Vec<String> {
    let basic_ok = matches!(
        row.get("reference_identical_input_root"),
        Some(PyJson::Bool(_))
    ) && row
        .get("physics_and_visible_inputs_identical")
        .and_then(|v| v.as_bool())
        == Some(true)
        && row
            .get("actual_draw_coverage_identical")
            .and_then(|v| v.as_bool())
            == Some(true)
        && row
            .get("manifest_class_geometry_identity")
            .and_then(|v| v.as_bool())
            == Some(true)
        && row
            .get("residual_increase_certified_upper_m")
            .and_then(|v| v.as_f64())
            == Some(0.0)
        && row
            .get("absolute_visible_residual_measured")
            .and_then(|v| v.as_bool())
            == Some(false)
        && row
            .get("class_collision_identical")
            .and_then(|v| v.as_bool())
            == Some(true)
        && row.get("collision_identical").and_then(|v| v.as_bool()) == Some(true)
        && matches!(
            row.get("anomaly_kind").and_then(|v| v.as_str()),
            Some("signed_box_dimensions" | "missing_texture_resolution")
        )
        && row
            .get("render_program_inputs_sha256")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.len() == 64)
        && row
            .get("native_anomaly")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
        && row
            .get("baseline")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty());
    if !basic_ok {
        return vec!["missing exact-input evidence for native anomaly baseline".to_string()];
    }
    let inst = row.get("placement_input");
    let identity = row.get("placement_identity").and_then(|v| v.as_arr());
    let inst_ok = inst.is_some_and(|i| matches!(i, PyJson::Obj(_) | PyJson::ObjOrd(_)))
        && inst.and_then(|i| digest(i).ok()).as_deref()
            == row.get("placement_input_sha256").and_then(|v| v.as_str())
        && identity.is_some_and(|id| {
            id.len() == 2
                && id[0].as_i64().is_some_and(|v| v >= 0)
                && id[1].as_i64().is_some_and(|v| v >= 0)
                && Some(id[0].clone()) == row.get("layer_ordinal").cloned()
                && Some(id[1].clone()) == row.get("index").cloned()
        })
        && inst.unwrap().get("class") == row.get("class_name")
        && inst
            .unwrap()
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            == row
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("__bad__")
        && digest(inst.unwrap().get("translation").unwrap_or(&PyJson::Null)).ok()
            == digest(row.get("translation").unwrap_or(&PyJson::Null)).ok()
        && row.get("geometry").and_then(|v| v.as_str()).is_some();
    if !inst_ok {
        return vec!["native identity proof omits or changes this placed object".to_string()];
    }
    let evidence = row.get("input_identity_evidence");
    let ev_keys: Option<BTreeSet<&str>> = evidence
        .and_then(obj_entries)
        .map(|e| e.into_iter().map(|(k, _)| k).collect());
    let expected_sides: BTreeSet<&str> = ["reference", "source"].into_iter().collect();
    if ev_keys != Some(expected_sides.clone()) {
        return vec!["missing path-independent native physics/control identity".to_string()];
    }
    let ev_ref = evidence.unwrap().get("reference").unwrap();
    let ev_src = evidence.unwrap().get("source").unwrap();
    if !matches!(ev_ref, PyJson::Obj(_) | PyJson::ObjOrd(_)) || ev_ref != ev_src {
        return vec!["missing path-independent native physics/control identity".to_string()];
    }
    let expected_fields: BTreeSet<&str> = [
        "manifest_sha256",
        "merged_classes_sha256",
        "merged_geometries_sha256",
        "placements_sha256",
        "raw_class_chains_sha256",
        "resolved_policy_sha256",
        "collision_semantic_sha256",
        "collision_record_sha256",
        "collision_glb_sha256",
    ]
    .into_iter()
    .collect();
    let actual_fields: BTreeSet<&str> = obj_entries(ev_ref)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let fp_ok = actual_fields == expected_fields
        && expected_fields.iter().all(|&k| {
            if k == "collision_glb_sha256" {
                matches!(ev_ref.get(k), Some(PyJson::Null))
                    || ev_ref
                        .get(k)
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s.len() == 64)
            } else {
                ev_ref
                    .get(k)
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.len() == 64)
            }
        });
    if !fp_ok {
        return vec!["invalid native physics/control input fingerprints".to_string()];
    }
    let raw = row.get("raw_class_inventories");
    let raw_ok = raw.and_then(obj_entries).is_some_and(|e| {
        let keys: BTreeSet<&str> = e.iter().map(|(k, _)| *k).collect();
        keys == expected_sides
            && e.iter().all(|(_, v)| {
                v.get("sha256")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.len() == 64)
                    && v.get("files")
                        .and_then(|f| f.as_i64())
                        .is_some_and(|n| n >= 1)
            })
    });
    if !raw_ok {
        return vec!["missing complete raw class inventory fingerprints".to_string()];
    }
    let models = row.get("model_files");
    let models_entries = models.and_then(obj_entries);
    let models_ok = models_entries.as_ref().is_some_and(|e| {
        !e.is_empty()
            && digest(models.unwrap()).ok().as_deref()
                == row
                    .get("render_program_inputs_sha256")
                    .and_then(|v| v.as_str())
            && e.iter().all(|(_, v)| {
                v.as_arr().is_some_and(|pairs| {
                    !pairs.is_empty()
                        && pairs.iter().all(|p| {
                            let r = p.get("reference_sha256").and_then(|s| s.as_str());
                            let s = p.get("source_sha256").and_then(|s| s.as_str());
                            r.is_some_and(|h| h.len() == 64 && s == Some(h))
                        })
                })
            })
    });
    if !models_ok {
        return vec!["missing exact model/pose bytes for native anomaly".to_string()];
    }
    let deps = row.get("world_draw_dependencies");
    let deps_entries = deps.and_then(obj_entries);
    let m_keys: BTreeSet<&str> = models_entries.unwrap().iter().map(|(k, _)| *k).collect();
    let d_keys: Option<BTreeSet<&str>> = deps_entries
        .as_ref()
        .map(|e| e.iter().map(|(k, _)| *k).collect());
    if d_keys != Some(m_keys) {
        return vec!["missing actual native anomaly draw dependency proof".to_string()];
    }
    let mut problems = Vec::new();
    for (_, val) in deps_entries.unwrap() {
        problems.extend(model_dep_problems(val));
        if val.get("status").and_then(|v| v.as_str()) != Some("pass") {
            problems.push("different native anomaly draw coverage".to_string());
        }
    }
    problems
}
