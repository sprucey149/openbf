//! World draw GPU roundoff envelopes (scripts/render_gpu_bounds.py) and
//! native anomaly exact-input identity proofs (scripts/render_identity_baseline.py).

use crate::alignment::fingerprint::{digest_any, digest_val, glb_geometry, safe_child, GlbFile};
use crate::alignment::model_deps::{
    dependency_problems_val as model_dep_problems_val, model_dependencies_typed, ModelDepReceipt,
};
use crate::alignment::query_frame::f32_checked;
use crate::alignment::scene::{
    load_surface_union, parse_transform_val, InstanceId, Scene, SceneSurface,
};
use crate::alignment::surface::{art_certificate_typed, require_rigid, v_dot, Surface, Tri3};
use crate::alignment::terrain_deps::{sha256_bytes, to_value};
use crate::json::num::fsum;
use crate::json::Value;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

// ---- render_gpu_bounds.py ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrawEnvelope {
    pub error_m: f64,
    pub local_coordinate_extent_m: f64,
    pub translation_extent_m: f64,
    pub matrix_row_sum: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacementEnvelope {
    pub identity: [usize; 2],
    pub reference: DrawEnvelope,
    pub source: DrawEnvelope,
    pub stretch_upper: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroupBoundsReceipt {
    pub schema: i64,
    pub status: String,
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_error_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_error_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stretch_upper: Option<f64>,
    pub placement_ids: Vec<[usize; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placements: Option<Vec<PlacementEnvelope>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_sha256: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExactSurfacePass {
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub maximum_observed_m: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlacedGpuFail {
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub reason: Option<String>,
    pub world_gpu_bounds: GroupBoundsReceipt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlacedBudgetFail {
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub world_gpu_bounds: GroupBoundsReceipt,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlacedMeasured {
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub world_gpu_bounds: GroupBoundsReceipt,
    pub reference_to_source: Value,
    pub source_to_reference: Value,
    pub stretch_upper: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PlacedCert {
    GpuFail(PlacedGpuFail),
    BudgetFail(PlacedBudgetFail),
    Measured(PlacedMeasured),
}

impl PlacedCert {
    pub fn status(&self) -> &str {
        match self {
            PlacedCert::GpuFail(x) => &x.status,
            PlacedCert::BudgetFail(x) => &x.status,
            PlacedCert::Measured(x) => &x.status,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneBoundsReceipt {
    pub schema: i64,
    pub status: String,
    pub complete: bool,
    pub method: String,
    pub reference_own: DrawEnvelope,
    pub source_own: DrawEnvelope,
    pub reference_targets: Vec<DrawEnvelope>,
    pub source_targets: Vec<DrawEnvelope>,
    pub forward_error_m: f64,
    pub reverse_error_m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControlFingerprints {
    pub manifest_sha256: String,
    pub merged_classes_sha256: String,
    pub merged_geometries_sha256: String,
    pub placements_sha256: String,
    pub raw_class_chains_sha256: String,
    pub resolved_policy_sha256: String,
    pub collision_semantic_sha256: String,
    pub collision_record_sha256: String,
    pub collision_glb_sha256: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IdentityEvidenceSides {
    pub reference: ControlFingerprints,
    pub source: ControlFingerprints,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelFilePair {
    pub reference_sha256: String,
    pub source_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClassInvRef {
    pub sha256: String,
    pub files: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawClassInventories {
    pub reference: ClassInvRef,
    pub source: ClassInvRef,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NativeAnomalyReceipt {
    pub status: String,
    pub baseline: String,
    pub layer_ordinal: usize,
    pub index: usize,
    pub name: String,
    pub class_name: Value,
    pub translation: Value,
    pub geometry: String,
    pub placement_identity: [usize; 2],
    pub placement_input: Value,
    pub placement_input_sha256: String,
    pub anomaly_kind: String,
    pub native_anomaly: String,
    pub reference_identical_input_root: bool,
    pub physics_and_visible_inputs_identical: bool,
    pub input_identity_evidence: IdentityEvidenceSides,
    pub model_files: BTreeMap<String, Vec<ModelFilePair>>,
    pub raw_class_inventories: RawClassInventories,
    pub actual_draw_coverage_identical: bool,
    pub world_draw_dependencies: BTreeMap<String, ModelDepReceipt>,
    pub manifest_class_geometry_identity: bool,
    pub render_program_inputs_sha256: String,
    pub residual_increase_certified_upper_m: f64,
    pub absolute_visible_residual_measured: bool,
    pub class_collision_identical: bool,
    pub collision_identical: bool,
}

fn finite_ge(val: Option<&Value>, min: f64) -> bool {
    match val {
        Some(Value::Int(i)) => (*i as f64) >= min,
        Some(Value::Float(f)) => f.is_finite() && *f >= min,
        _ => false,
    }
}

pub fn valid_ids_val(val: Option<&Value>) -> bool {
    let Some(arr) = val.and_then(Value::as_arr) else {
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

pub fn envelope_problems_val(data: &Value) -> Vec<String> {
    if data.as_obj().is_none() {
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

pub fn draw_envelope_typed(paths: &[PathBuf], instance: &Value) -> Result<DrawEnvelope> {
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
    let tr = parse_transform_val(instance)?;
    let mut rows = 0.0_f64;
    for r in 0..3 {
        let s = fsum(tr.rotation.iter().map(|col| col[r].abs()));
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
    let result = DrawEnvelope {
        error_m: bound,
        local_coordinate_extent_m: extent,
        translation_extent_m: movement,
        matrix_row_sum: rows,
    };
    let probs = envelope_problems_val(&to_value(&result));
    if !probs.is_empty() {
        bail!("{}", probs.join("; "));
    }
    Ok(result)
}

fn pose_partition(paths: &[PathBuf]) -> Result<Vec<Vec<Vec<Tri3>>>> {
    let mut result = Vec::with_capacity(paths.len());
    for path in paths {
        let glb = GlbFile::read(path)?;
        let mut parts = Vec::new();
        for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
            for p in mesh
                .get("primitives")
                .and_then(Value::as_arr)
                .unwrap_or(&[])
            {
                let pos_i = p
                    .get("attributes")
                    .and_then(|a| a.get("POSITION"))
                    .and_then(Value::as_i64)
                    .ok_or_else(|| anyhow::anyhow!("missing POSITION"))?
                    as usize;
                let idx_i = p
                    .get("indices")
                    .and_then(Value::as_i64)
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
        .is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)))
        || rc
            .get("turret_rig")
            .is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)));
    if has_rig {
        return Ok(pose_partition(a)? == pose_partition(b)?);
    }
    Ok(true)
}

pub fn group_bounds_typed(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
) -> Result<GroupBoundsReceipt> {
    if exact_draw_inputs(reference, source, identity, a, b)? {
        return Ok(GroupBoundsReceipt {
            schema: 1,
            status: "pass".to_string(),
            complete: true,
            method: Some("identical_position_and_pose_inputs".to_string()),
            reason: None,
            reference_error_m: Some(0.0),
            source_error_m: Some(0.0),
            stretch_upper: Some(1.0),
            placement_ids: vec![[identity.0, identity.1]],
            placements: None,
            inputs_sha256: None,
        });
    }
    let target_class = reference
        .get_instance(identity)
        .and_then(|v| v.get("class"))
        .and_then(Value::as_str)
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
    let mut records: Vec<PlacementEnvelope> = Vec::new();
    let mut er = 0.0_f64;
    let mut es = 0.0_f64;
    let mut stretch = 1.0_f64;

    for (key_id, x) in ref_instances {
        if x.get("class").and_then(Value::as_str) != Some(target_class.as_str()) {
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
            let trx = parse_transform_val(&x)?;
            let try_ = parse_transform_val(&y)?;
            require_rigid(&trx)?;
            require_rigid(&try_)?;
            if x != y {
                bail!("world draw placement differs from corrected reference");
            }
            let lr = reference.borrow_lifetime_typed(&x);
            let ls = source.borrow_lifetime_typed(&y);
            if !lr.eligible || !ls.eligible {
                bail!("nonidentity moving/lifetime inputs lack an all-pose world draw bound");
            }
            let re = draw_envelope_typed(a, &x)?;
            let se = draw_envelope_typed(b, &y)?;
            let mut max_gram = 0.0_f64;
            for i in 0..3 {
                let row_sum = fsum((0..3).map(|j| v_dot(trx.rotation[i], trx.rotation[j]).abs()));
                if row_sum > max_gram {
                    max_gram = row_sum;
                }
            }
            let scale = 1.0_f64.max(max_gram.sqrt() + 1e-12);
            er = er.max(re.error_m);
            es = es.max(se.error_m);
            stretch = stretch.max(scale);
            records.push(PlacementEnvelope {
                identity: [key_id.0, key_id.1],
                reference: re,
                source: se,
                stretch_upper: scale,
            });
            Ok(())
        })();
        if let Err(exc) = step {
            let val = GroupBoundsReceipt {
                schema: 1,
                status: "unmeasured".to_string(),
                complete: false,
                method: None,
                reason: Some(exc.to_string()),
                reference_error_m: None,
                source_error_m: None,
                stretch_upper: None,
                placement_ids: vec![[identity.0, identity.1]],
                placements: None,
                inputs_sha256: None,
            };
            source.world_gpu_bounds_cache.insert(cache_key, val.clone());
            return Ok(val);
        }
    }
    if records.is_empty() {
        bail!("world GPU placement domain empty");
    }
    let placement_ids: Vec<[usize; 2]> = records.iter().map(|r| r.identity).collect();
    let inputs_sha = digest_any(&records)?;
    let result = GroupBoundsReceipt {
        schema: 1,
        status: "pass".to_string(),
        complete: true,
        method: Some("all_static_placement_roundoff_envelopes".to_string()),
        reason: None,
        reference_error_m: Some(er),
        source_error_m: Some(es),
        stretch_upper: Some(stretch),
        placement_ids,
        placements: Some(records),
        inputs_sha256: Some(inputs_sha),
    };
    source
        .world_gpu_bounds_cache
        .insert(cache_key, result.clone());
    Ok(result)
}

pub fn bounds_problems_val(receipt: &Value, _tolerance: f64) -> Vec<String> {
    if receipt.as_obj().is_none()
        || receipt.get("schema").and_then(Value::as_i64) != Some(1)
        || receipt.get("status").and_then(Value::as_str) != Some("pass")
        || receipt.get("complete").and_then(Value::as_bool) != Some(true)
    {
        return vec!["missing complete world GPU transform bound".to_string()];
    }
    if !valid_ids_val(receipt.get("placement_ids"))
        || !finite_ge(receipt.get("stretch_upper"), 1.0)
        || !finite_ge(receipt.get("reference_error_m"), 0.0)
        || !finite_ge(receipt.get("source_error_m"), 0.0)
    {
        return vec!["invalid world GPU placement bounds".to_string()];
    }
    let method = receipt.get("method").and_then(Value::as_str);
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
    let Some(rows) = receipt.get("placements").and_then(Value::as_arr) else {
        return vec!["incomplete world GPU placement catalog".to_string()];
    };
    let ids = receipt.get("placement_ids").unwrap().as_arr().unwrap();
    if rows.is_empty() || rows.iter().any(|r| r.as_obj().is_none()) {
        return vec!["incomplete world GPU placement catalog".to_string()];
    }
    let row_ids: Vec<Value> = rows
        .iter()
        .map(|r| r.get("identity").cloned().unwrap_or(Value::Null))
        .collect();
    if row_ids != ids
        || digest_val(&Value::Arr(rows.to_vec())).ok().as_deref()
            != receipt.get("inputs_sha256").and_then(Value::as_str)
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
            let data = row.get(side).unwrap_or(&Value::Null);
            let probs = envelope_problems_val(data);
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
pub fn placed_certificate_typed(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
    forward_in: &Value,
    reverse_in: &Value,
    tolerance: f64,
    max_cells: usize,
) -> Result<PlacedCert> {
    let gpu = group_bounds_typed(reference, source, identity, a, b)?;
    if gpu.status != "pass" {
        let reason = gpu.reason.clone();
        return Ok(PlacedCert::GpuFail(PlacedGpuFail {
            status: "unmeasured".to_string(),
            complete: false,
            method: "placed_object_bidirectional_hausdorff".to_string(),
            reason,
            world_gpu_bounds: gpu,
        }));
    }
    let scale = gpu.stretch_upper.unwrap_or(1.0);
    let guard = gpu.reference_error_m.unwrap_or(0.0) + gpu.source_error_m.unwrap_or(0.0);
    let budget = (tolerance - guard) / scale;
    let (forward, reverse) =
        if gpu.method.as_deref() == Some("identical_position_and_pose_inputs") {
            let exact = to_value(&ExactSurfacePass {
                status: "pass".to_string(),
                complete: true,
                method: "identical_indexed_surface".to_string(),
                maximum_observed_m: 0.0,
            });
            (exact.clone(), exact)
        } else if budget <= 0.0 {
            return Ok(PlacedCert::BudgetFail(PlacedBudgetFail {
                status: "unmeasured".to_string(),
                complete: false,
                method: "placed_object_bidirectional_hausdorff".to_string(),
                world_gpu_bounds: gpu,
                reason: "world GPU draw envelopes consume the added-gap budget".to_string(),
            }));
        } else {
            let enough = |val: &Value| -> bool {
                let upper = val
                    .get("certified_upper_m")
                    .or_else(|| val.get("maximum_observed_m"))
                    .and_then(Value::as_f64);
                val.get("status").and_then(Value::as_str) == Some("pass")
                    && upper.is_some_and(|u| u <= budget)
            };
            if enough(forward_in) && enough(reverse_in) {
                (forward_in.clone(), reverse_in.clone())
            } else {
                let r = load_surface_union(a)?;
                let s = load_surface_union(b)?;
                (
                    to_value(&art_certificate_typed(&r, &*s, budget, max_cells)?),
                    to_value(&art_certificate_typed(&s, &*r, budget, max_cells)?),
                )
            }
        };
    let passed = forward.get("status").and_then(Value::as_str) == Some("pass")
        && reverse.get("status").and_then(Value::as_str) == Some("pass");
    Ok(PlacedCert::Measured(PlacedMeasured {
        status: if passed { "pass" } else { "unmeasured" }.to_string(),
        complete: passed,
        method: "placed_object_bidirectional_hausdorff".to_string(),
        world_gpu_bounds: gpu,
        reference_to_source: forward,
        source_to_reference: reverse,
        stretch_upper: scale,
    }))
}

pub fn scene_bounds_typed(
    reference: &Scene,
    source: &Scene,
    identity: InstanceId,
    a: &[PathBuf],
    b: &[PathBuf],
    target_a: &SceneSurface,
    target_b: &SceneSurface,
) -> Result<SceneBoundsReceipt> {
    let own_a = draw_envelope_typed(
        a,
        reference
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing reference instance"))?,
    )?;
    let own_b = draw_envelope_typed(
        b,
        source
            .get_instance(identity)
            .ok_or_else(|| anyhow::anyhow!("missing source instance"))?,
    )?;
    let mut refs = Vec::with_capacity(target_a.entries.len());
    for e in &target_a.entries {
        refs.push(draw_envelope_typed(&e.paths, &e.instance)?);
    }
    let mut srcs = Vec::with_capacity(target_b.entries.len());
    for e in &target_b.entries {
        srcs.push(draw_envelope_typed(&e.paths, &e.instance)?);
    }
    let max_s = srcs.iter().map(|v| v.error_m).fold(0.0_f64, f64::max);
    let max_r = refs.iter().map(|v| v.error_m).fold(0.0_f64, f64::max);
    let fwd_err = own_a.error_m + max_s;
    let rev_err = own_b.error_m + max_r;
    Ok(SceneBoundsReceipt {
        schema: 1,
        status: "pass".to_string(),
        complete: true,
        method: "eligible_scene_candidate_envelopes".to_string(),
        reference_own: own_a,
        source_own: own_b,
        reference_targets: refs,
        source_targets: srcs,
        forward_error_m: fwd_err,
        reverse_error_m: rev_err,
    })
}

pub fn scene_bounds_problems_val(receipt: &Value) -> Vec<String> {
    if receipt.as_obj().is_none()
        || receipt.get("schema").and_then(Value::as_i64) != Some(1)
        || receipt.get("status").and_then(Value::as_str) != Some("pass")
        || receipt.get("complete").and_then(Value::as_bool) != Some(true)
        || receipt.get("method").and_then(Value::as_str)
            != Some("eligible_scene_candidate_envelopes")
    {
        return vec!["missing scene GPU envelope".to_string()];
    }
    let (Some(refs), Some(srcs)) = (
        receipt.get("reference_targets").and_then(Value::as_arr),
        receipt.get("source_targets").and_then(Value::as_arr),
    ) else {
        return vec!["missing scene GPU candidates".to_string()];
    };
    if refs.is_empty() || srcs.is_empty() {
        return vec!["missing scene GPU candidates".to_string()];
    }
    let own_a = receipt.get("reference_own").unwrap_or(&Value::Null);
    let own_b = receipt.get("source_own").unwrap_or(&Value::Null);
    for row in [own_a, own_b]
        .into_iter()
        .chain(refs.iter())
        .chain(srcs.iter())
    {
        let probs = envelope_problems_val(row);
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

pub fn control_fingerprints_typed(
    scene: &mut Scene,
    identity: InstanceId,
    geometry: &str,
) -> Result<ControlFingerprints> {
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
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cls_name = cls
        .get("name")
        .and_then(Value::as_str)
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
            let (rows, base) = ci.chain_val(n)?;
            chains.push(Value::Arr(vec![
                Value::Str(n.to_ascii_lowercase()),
                Value::Arr(vec![Value::Arr(rows), Value::Str(base)]),
            ]));
        }
    }
    let mut controls_entries = Vec::new();
    if let Some(entries) = scene.doc.as_obj() {
        for (k, v) in entries {
            if k != "texture_tier2" && k != "texture_tiers" {
                controls_entries.push((k.clone(), v.clone()));
            }
        }
    }
    let classes_val = Value::Obj(
        scene
            .classes
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let geoms_val = Value::Obj(
        scene
            .geometries
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let placements_arr: Vec<Value> = scene
        .instances
        .iter()
        .map(|&(id, ref v)| {
            Value::Arr(vec![
                Value::Arr(vec![Value::Int(id.0 as i64), Value::Int(id.1 as i64)]),
                v.clone(),
            ])
        })
        .collect();
    let pol = scene.collision_policy_typed(&inst)?;
    let coll_sem = scene
        .collision_identity(geometry)?
        .ok_or_else(|| anyhow::anyhow!("missing collision semantic identity"))?;
    let coll_glb_sha = match collision
        .get("glb")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(rel) => Some(sha256_bytes(&fs::read(safe_child(&folder, rel)?)?)),
        None => None,
    };
    Ok(ControlFingerprints {
        manifest_sha256: digest_val(&Value::Obj(controls_entries))?,
        merged_classes_sha256: digest_val(&classes_val)?,
        merged_geometries_sha256: digest_val(&geoms_val)?,
        placements_sha256: digest_val(&Value::Arr(placements_arr))?,
        raw_class_chains_sha256: digest_val(&Value::Arr(chains))?,
        resolved_policy_sha256: digest_any(&pol)?,
        collision_semantic_sha256: coll_sem,
        collision_record_sha256: digest_val(&collision)?,
        collision_glb_sha256: coll_glb_sha,
    })
}

pub fn native_anomaly_identity_typed(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    error: &str,
) -> Option<NativeAnomalyReceipt> {
    native_identity(reference, source, identity, error)
        .ok()
        .flatten()
}

fn native_identity(
    reference: &mut Scene,
    source: &mut Scene,
    identity: InstanceId,
    text: &str,
) -> Result<Option<NativeAnomalyReceipt>> {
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
    let a = control_fingerprints_typed(reference, identity, &geometry)?;
    let b = control_fingerprints_typed(source, identity, &src_geom)?;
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
            .and_then(Value::as_arr)
            .unwrap_or(&[])
            .iter()
            .any(|p| {
                p.get("kind").and_then(Value::as_str) == Some("box")
                    && p.get("dims").and_then(Value::as_arr).is_some_and(|d| {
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
    let mut dependencies: BTreeMap<String, ModelDepReceipt> = BTreeMap::new();
    let mut model_files: BTreeMap<String, Vec<ModelFilePair>> = BTreeMap::new();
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
            let glb = GlbFile::read(rp)?;
            let ver_ok = glb
                .doc
                .get("asset")
                .and_then(|a| a.get("version"))
                .and_then(Value::as_str)
                == Some("2.0");
            let has_req = glb
                .doc
                .get("extensionsRequired")
                .and_then(Value::as_arr)
                .is_some_and(|a| !a.is_empty());
            if !ver_ok || has_req {
                return Ok(None);
            }
            let (positions, indices) = glb_geometry(rp)?;
            if positions.is_empty()
                || indices.is_empty()
                || !indices.len().is_multiple_of(3)
                || positions.iter().any(|p| !p.iter().all(|v| v.is_finite()))
                || indices.iter().any(|&i| (i as usize) >= positions.len())
            {
                return Ok(None);
            }
            let bad_mat = glb
                .doc
                .get("materials")
                .and_then(Value::as_arr)
                .unwrap_or(&[])
                .iter()
                .any(|m| {
                    !matches!(
                        m.get("alphaMode")
                            .and_then(Value::as_str)
                            .unwrap_or("OPAQUE"),
                        "OPAQUE" | "MASK" | "BLEND"
                    )
                });
            if bad_mat {
                return Ok(None);
            }
            pairs.push(ModelFilePair {
                reference_sha256: sha.clone(),
                source_sha256: sha,
            });
        }
        let receipt = model_dependencies_typed(reference, source, &r_paths, &s_paths)?;
        if receipt.status != "pass" || !model_dep_problems_val(&to_value(&receipt)).is_empty() {
            return Ok(None);
        }
        dependencies.insert(state.clone(), receipt);
        model_files.insert(state.clone(), pairs);
    }

    let ref_ci = {
        let ci = reference.class_inputs()?;
        ClassInvRef {
            sha256: ci.sha256.clone(),
            files: ci.files as i64,
        }
    };
    let src_ci = {
        let ci = source.class_inputs()?;
        ClassInvRef {
            sha256: ci.sha256.clone(),
            files: ci.files as i64,
        }
    };
    let same_root =
        fs::canonicalize(&reference.assets).ok() == fs::canonicalize(&source.assets).ok();
    let mf_sha = digest_any(&model_files)?;
    let placement_sha = digest_val(&inst)?;
    Ok(Some(NativeAnomalyReceipt {
        status: "baseline_input_identity".to_string(),
        baseline: "Exact physics, control, model and effective draw identity proves zero increase; the native anomaly is retained and no absolute surface interpretation is inferred".to_string(),
        layer_ordinal: identity.0,
        index: identity.1,
        name: inst.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
        class_name: inst.get("class").cloned().unwrap_or(Value::Null),
        translation: inst.get("translation").cloned().unwrap_or(Value::Null),
        geometry,
        placement_identity: [identity.0, identity.1],
        placement_input: inst,
        placement_input_sha256: placement_sha,
        anomaly_kind: if signed_box {
            "signed_box_dimensions"
        } else {
            "missing_texture_resolution"
        }
        .to_string(),
        native_anomaly: text.to_string(),
        reference_identical_input_root: same_root,
        physics_and_visible_inputs_identical: true,
        input_identity_evidence: IdentityEvidenceSides {
            reference: a,
            source: b,
        },
        model_files,
        raw_class_inventories: RawClassInventories {
            reference: ref_ci,
            source: src_ci,
        },
        actual_draw_coverage_identical: true,
        world_draw_dependencies: dependencies,
        manifest_class_geometry_identity: true,
        render_program_inputs_sha256: mf_sha,
        residual_increase_certified_upper_m: 0.0,
        absolute_visible_residual_measured: false,
        class_collision_identical: true,
        collision_identical: true,
    }))
}

pub fn identity_problems_val(row: &Value) -> Vec<String> {
    let basic_ok = matches!(
        row.get("reference_identical_input_root"),
        Some(Value::Bool(_))
    ) && row
        .get("physics_and_visible_inputs_identical")
        .and_then(Value::as_bool)
        == Some(true)
        && row
            .get("actual_draw_coverage_identical")
            .and_then(Value::as_bool)
            == Some(true)
        && row
            .get("manifest_class_geometry_identity")
            .and_then(Value::as_bool)
            == Some(true)
        && row
            .get("residual_increase_certified_upper_m")
            .and_then(Value::as_f64)
            == Some(0.0)
        && row
            .get("absolute_visible_residual_measured")
            .and_then(Value::as_bool)
            == Some(false)
        && row
            .get("class_collision_identical")
            .and_then(Value::as_bool)
            == Some(true)
        && row.get("collision_identical").and_then(Value::as_bool) == Some(true)
        && matches!(
            row.get("anomaly_kind").and_then(Value::as_str),
            Some("signed_box_dimensions" | "missing_texture_resolution")
        )
        && row
            .get("render_program_inputs_sha256")
            .and_then(Value::as_str)
            .is_some_and(|s| s.len() == 64)
        && row
            .get("native_anomaly")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        && row
            .get("baseline")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
    if !basic_ok {
        return vec!["missing exact-input evidence for native anomaly baseline".to_string()];
    }
    let inst = row.get("placement_input");
    let identity = row.get("placement_identity").and_then(Value::as_arr);
    let inst_ok = inst.is_some_and(|i| i.as_obj().is_some())
        && inst.and_then(|i| digest_val(i).ok()).as_deref()
            == row.get("placement_input_sha256").and_then(Value::as_str)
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
            .and_then(Value::as_str)
            .unwrap_or("")
            == row.get("name").and_then(Value::as_str).unwrap_or("__bad__")
        && digest_val(inst.unwrap().get("translation").unwrap_or(&Value::Null)).ok()
            == digest_val(row.get("translation").unwrap_or(&Value::Null)).ok()
        && row.get("geometry").and_then(Value::as_str).is_some();
    if !inst_ok {
        return vec!["native identity proof omits or changes this placed object".to_string()];
    }
    let evidence = row.get("input_identity_evidence");
    let ev_keys: Option<BTreeSet<&str>> = evidence
        .and_then(Value::as_obj)
        .map(|e| e.iter().map(|(k, _)| k.as_str()).collect());
    let expected_sides: BTreeSet<&str> = ["reference", "source"].into_iter().collect();
    if ev_keys != Some(expected_sides.clone()) {
        return vec!["missing path-independent native physics/control identity".to_string()];
    }
    let ev_ref = evidence.unwrap().get("reference").unwrap();
    let ev_src = evidence.unwrap().get("source").unwrap();
    if ev_ref.as_obj().is_none() || ev_ref != ev_src {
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
    let actual_fields: BTreeSet<&str> = ev_ref
        .as_obj()
        .unwrap_or(&[])
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    let fp_ok = actual_fields == expected_fields
        && expected_fields.iter().all(|&k| {
            if k == "collision_glb_sha256" {
                matches!(ev_ref.get(k), Some(Value::Null))
                    || ev_ref
                        .get(k)
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.len() == 64)
            } else {
                ev_ref
                    .get(k)
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.len() == 64)
            }
        });
    if !fp_ok {
        return vec!["invalid native physics/control input fingerprints".to_string()];
    }
    let raw = row.get("raw_class_inventories");
    let raw_ok = raw.and_then(Value::as_obj).is_some_and(|e| {
        let keys: BTreeSet<&str> = e.iter().map(|(k, _)| k.as_str()).collect();
        keys == expected_sides
            && e.iter().all(|(_, v)| {
                v.get("sha256")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.len() == 64)
                    && v.get("files")
                        .and_then(Value::as_i64)
                        .is_some_and(|n| n >= 1)
            })
    });
    if !raw_ok {
        return vec!["missing complete raw class inventory fingerprints".to_string()];
    }
    let models = row.get("model_files");
    let models_entries = models.and_then(Value::as_obj);
    let models_ok = models_entries.is_some_and(|e| {
        !e.is_empty()
            && digest_val(models.unwrap()).ok().as_deref()
                == row
                    .get("render_program_inputs_sha256")
                    .and_then(Value::as_str)
            && e.iter().all(|(_, v)| {
                v.as_arr().is_some_and(|pairs| {
                    !pairs.is_empty()
                        && pairs.iter().all(|p| {
                            let r = p.get("reference_sha256").and_then(Value::as_str);
                            let s = p.get("source_sha256").and_then(Value::as_str);
                            r.is_some_and(|h| h.len() == 64 && s == Some(h))
                        })
                })
            })
    });
    if !models_ok {
        return vec!["missing exact model/pose bytes for native anomaly".to_string()];
    }
    let deps = row.get("world_draw_dependencies");
    let deps_entries = deps.and_then(Value::as_obj);
    let m_keys: BTreeSet<&str> = models_entries
        .unwrap()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    let d_keys: Option<BTreeSet<&str>> =
        deps_entries.map(|e| e.iter().map(|(k, _)| k.as_str()).collect());
    if d_keys != Some(m_keys) {
        return vec!["missing actual native anomaly draw dependency proof".to_string()];
    }
    let mut problems = Vec::new();
    for (_, val) in deps_entries.unwrap() {
        problems.extend(model_dep_problems_val(val));
        if val.get("status").and_then(Value::as_str) != Some("pass") {
            problems.push("different native anomaly draw coverage".to_string());
        }
    }
    problems
}
