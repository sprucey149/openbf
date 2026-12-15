//! Continuous alignment certificate validator, report validator, and CLI
//! (split from collision_check.rs).

use crate::alignment::attachment_check::attachment_problems;
use crate::alignment::collision_check::{
    compare_map, DEFAULT_MAX_CELLS, DEFAULT_TOLERANCE_M, MARGIN_REASON, MAX_TOLERANCE_M, METHOD,
    REQUIRED_MAPS, SCHEMA,
};
use crate::alignment::contact::contact_problems;
use crate::alignment::fingerprint::obj_entries;
use crate::alignment::gpu_identity::{bounds_problems, identity_problems, scene_bounds_problems};
use crate::alignment::input_stability::{capture, finish, problems as input_problems};
use crate::alignment::model_deps::dependency_problems as model_dep_problems;
use crate::alignment::pynum::py_resolve;
use crate::alignment::scene::camera_problems;
use crate::alignment::terrain_check::terrain_problems;
use crate::util;
use crate::version::py_json::PyJson;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub fn certificate_problems(cert: &PyJson, tolerance: f64) -> Vec<String> {
    if !matches!(cert, PyJson::Obj(_) | PyJson::ObjOrd(_))
        || cert.get("status").and_then(|v| v.as_str()) != Some("pass")
        || cert.get("complete").and_then(|v| v.as_bool()) != Some(true)
    {
        return vec!["missing complete continuous surface certificate".to_string()];
    }
    let method = cert.get("method").and_then(|v| v.as_str());
    if method == Some("absolute_active_contact_bound") {
        return contact_problems(cert, tolerance);
    }
    if method == Some("identical_indexed_surface") {
        return if cert.get("maximum_observed_m").and_then(|v| v.as_f64()) == Some(0.0) {
            Vec::new()
        } else {
            vec!["invalid exact-surface certificate".to_string()]
        };
    }
    if method == Some("visual_only_bidirectional_hausdorff") {
        let mut probs = Vec::new();
        for k in ["reference_to_source", "source_to_reference"] {
            probs.extend(certificate_problems(
                cert.get(k).unwrap_or(&PyJson::Null),
                tolerance,
            ));
        }
        return probs;
    }
    if matches!(
        method,
        Some("placed_object_bidirectional_hausdorff" | "whole_scene_bidirectional_hausdorff")
    ) {
        let stretch = cert
            .get("stretch_upper")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        if !stretch.is_finite() || stretch < 1.0 {
            return vec!["invalid placed-surface stretch bound".to_string()];
        }
        if method == Some("whole_scene_bidirectional_hausdorff") {
            let life_ok = cert.get("lifetime").and_then(obj_entries).is_some_and(|e| {
                let keys: BTreeSet<&str> = e.iter().map(|(k, _)| *k).collect();
                let exp: BTreeSet<&str> = ["reference", "source"].into_iter().collect();
                keys == exp
                    && e.iter().all(|(_, v)| {
                        v.get("eligible").and_then(|x| x.as_bool()) == Some(true)
                            && v.get("class_inputs_sha256")
                                .and_then(|x| x.as_str())
                                .is_some_and(|s| s.len() == 64)
                            && v.get("class_files")
                                .and_then(|x| x.as_i64())
                                .is_some_and(|n| n >= 1)
                    })
            });
            if !life_ok {
                return vec!["scene borrowing has no complete class lifetime proof".to_string()];
            }
        }
        let gpu = cert.get("world_gpu_bounds").unwrap_or(&PyJson::Null);
        let budgets: [f64; 2] = if method == Some("whole_scene_bidirectional_hausdorff") {
            let probs = scene_bounds_problems(gpu);
            if !probs.is_empty() {
                return probs;
            }
            [
                tolerance - gpu.get("forward_error_m").unwrap().as_f64().unwrap(),
                tolerance - gpu.get("reverse_error_m").unwrap().as_f64().unwrap(),
            ]
        } else {
            let probs = bounds_problems(gpu, tolerance);
            if !probs.is_empty() {
                return probs;
            }
            if stretch < gpu.get("stretch_upper").unwrap().as_f64().unwrap() {
                return vec!["placed certificate underreports world GPU stretch".to_string()];
            }
            if gpu.get("method").and_then(|v| v.as_str())
                == Some("identical_position_and_pose_inputs")
            {
                let bad = ["reference_to_source", "source_to_reference"]
                    .iter()
                    .any(|k| {
                        cert.get(k)
                            .and_then(|v| v.get("method"))
                            .and_then(|m| m.as_str())
                            != Some("identical_indexed_surface")
                    });
                if bad {
                    return vec!["exact GPU cancellation lacks exact geometry inputs".to_string()];
                }
                [tolerance, tolerance]
            } else {
                let g = gpu.get("reference_error_m").unwrap().as_f64().unwrap()
                    + gpu.get("source_error_m").unwrap().as_f64().unwrap();
                let b = (tolerance - g) / stretch;
                [b, b]
            }
        };
        if budgets[0].min(budgets[1]) < 0.0 {
            return vec!["world GPU envelope exceeds the alignment budget".to_string()];
        }
        let mut probs = Vec::new();
        for (k, b) in [
            ("reference_to_source", budgets[0]),
            ("source_to_reference", budgets[1]),
        ] {
            probs.extend(certificate_problems(
                cert.get(k).unwrap_or(&PyJson::Null),
                b,
            ));
        }
        return probs;
    }
    if cert.get("forward").is_some() && cert.get("reverse").is_some() {
        let mut probs = Vec::new();
        for k in ["forward", "reverse"] {
            probs.extend(certificate_problems(
                cert.get(k).unwrap_or(&PyJson::Null),
                tolerance,
            ));
        }
        return probs;
    }
    let allowed = [
        "continuous_directed_hausdorff",
        "reference_to_source_hausdorff_sufficient_bound",
        "source_to_reference_hausdorff_sufficient_bound",
        "pointwise_collision_residual_difference",
        "min_art_distance_and_collision_distance_sufficient_bound",
        "reference_art_distance_sufficient_bound",
    ];
    let upper = cert.get("certified_upper_m").and_then(|v| v.as_f64());
    if !method.is_some_and(|m| allowed.contains(&m))
        || upper.is_none_or(|u| !u.is_finite() || u > tolerance)
    {
        return vec!["invalid continuous residual upper bound".to_string()];
    }
    let u = upper.unwrap();
    let cells = cert.get("cells").and_then(|v| v.as_i64());
    let patches = cert.get("certified_patches").and_then(|v| v.as_i64());
    if (method != Some("pointwise_collision_residual_difference") && u < 0.0)
        || cells.is_none_or(|c| c <= 0)
        || patches.is_none_or(|p| p <= 0)
    {
        return vec!["continuous certificate has no covered patches".to_string()];
    }
    Vec::new()
}

fn discover_maps(roots: &[&Path]) -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = REQUIRED_MAPS.iter().map(|s| (*s).to_string()).collect();
    for root in roots {
        if let Ok(rd) = fs::read_dir(root) {
            // Python 3.14 Path.glob('*/manifest.ron'): hidden names too, lexists.
            for entry in rd.flatten() {
                let p = entry.path();
                let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if p.is_dir() && fs::symlink_metadata(p.join("manifest.ron")).is_ok() {
                    keys.insert(name.to_string());
                }
            }
        }
    }
    keys
}

/// The companion receipt validators report_problems calls (tests may stub them).
/// Input stability validator: receipt, reference root, requested cases.
pub(crate) type InputCheck = dyn Fn(&PyJson, &Path, &[(String, PathBuf)]) -> Vec<String>;

pub(crate) struct Companions<'a> {
    pub input: &'a InputCheck,
    pub terrain: &'a dyn Fn(&PyJson) -> Vec<String>,
    pub attachment: &'a dyn Fn(&PyJson) -> Vec<String>,
}

pub fn report_problems(
    report: &PyJson,
    reference: &Path,
    cases: &[String],
    expected_tolerance: f64,
) -> Vec<String> {
    let companions = Companions {
        input: &input_problems,
        terrain: &terrain_problems,
        attachment: &attachment_problems,
    };
    report_problems_with(report, reference, cases, expected_tolerance, &companions)
}

pub(crate) fn report_problems_with(
    report: &PyJson,
    reference: &Path,
    cases: &[String],
    expected_tolerance: f64,
    companions: &Companions,
) -> Vec<String> {
    if !matches!(report, PyJson::Obj(_) | PyJson::ObjOrd(_))
        || report.get("schema").and_then(|v| v.as_i64()) != Some(SCHEMA)
        || report.get("complete").and_then(|v| v.as_bool()) != Some(true)
    {
        return vec!["missing complete schema-2 report".to_string()];
    }
    let tolerance = report.get("tolerance_m").and_then(|v| v.as_f64());
    let margin_ok = report
        .get("margin_reason")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty());
    if report.get("method").and_then(|v| v.as_str()) != Some(METHOD)
        || tolerance.is_none_or(|t| !t.is_finite() || !(0.0..=expected_tolerance).contains(&t))
        || !margin_ok
    {
        return vec!["invalid continuous method or alignment margin".to_string()];
    }
    let tolerance = tolerance.unwrap();
    let mut errors = Vec::new();
    let ref_ok = report
        .get("reference")
        .and_then(|v| v.as_str())
        .is_some_and(|r| py_resolve(Path::new(r)) == py_resolve(reference));
    if !ref_ok {
        errors.push("reference assets do not match requested input".to_string());
    }
    let mut parsed_cases: Vec<(String, PathBuf)> = Vec::new();
    for c in cases {
        let Some((name, folder)) = c.split_once('=') else {
            errors.push("invalid or duplicate requested source names".to_string());
            return errors;
        };
        parsed_cases.push((name.to_string(), PathBuf::from(folder)));
    }
    errors.extend((companions.input)(
        report.get("input_stability").unwrap_or(&PyJson::Null),
        reference,
        &parsed_cases,
    ));
    let Some(rows) = report.get("maps").and_then(|v| v.as_arr()) else {
        errors.push("report has no source/map rows".to_string());
        return errors;
    };
    if rows.is_empty() {
        errors.push("report has no source/map rows".to_string());
        return errors;
    }
    let name_set: BTreeSet<&str> = parsed_cases.iter().map(|(n, _)| n.as_str()).collect();
    if name_set.len() != parsed_cases.len() || parsed_cases.iter().any(|(n, _)| n.is_empty()) {
        errors.push("invalid or duplicate requested source names".to_string());
        return errors;
    }
    let mut req_paths = BTreeMap::new();
    let mut all_roots: Vec<&Path> = vec![reference];
    for (n, p) in &parsed_cases {
        all_roots.push(p.as_path());
        let resolved = py_resolve(p).to_string_lossy().into_owned();
        req_paths.insert(n.clone(), PyJson::Str(resolved));
    }
    let keys = discover_maps(&all_roots);
    let mut expected: BTreeSet<(String, String)> = BTreeSet::new();
    for (n, _) in &parsed_cases {
        for k in &keys {
            expected.insert((n.clone(), k.clone()));
        }
    }
    if report.get("source_paths") != Some(&PyJson::Obj(req_paths)) {
        errors.push("source asset paths do not match requested inputs".to_string());
    }

    let statuses: BTreeSet<&str> = [
        "pass",
        "offender",
        "unmeasured",
        "baseline_visual_only",
        "baseline_no_render_geometry",
        "baseline_collision_only",
        "baseline_runtime_skip",
        "baseline_input_identity",
    ]
    .into_iter()
    .collect();
    let mut actual: Vec<(String, String)> = Vec::new();

    for row in rows {
        let Some(src_name) = row.get("source").and_then(|v| v.as_str()) else {
            errors.push("invalid source/map row".to_string());
            continue;
        };
        let Some(map_name) = row.get("map").and_then(|v| v.as_str()) else {
            errors.push("invalid source/map row".to_string());
            continue;
        };
        actual.push((src_name.to_string(), map_name.to_string()));
        let counts_entries = row.get("counts").and_then(obj_entries);
        let counts_ok = counts_entries.as_ref().is_some_and(|e| {
            !e.is_empty()
                && e.iter()
                    .all(|(k, v)| statuses.contains(k) && v.as_i64().is_some_and(|n| n >= 0))
        });
        if !counts_ok {
            errors.push(format!("invalid counts for {src_name} {map_name}"));
            continue;
        }
        let counts_map: BTreeMap<&str, i64> = counts_entries
            .unwrap()
            .into_iter()
            .map(|(k, v)| (k, v.as_i64().unwrap()))
            .collect();
        if row
            .get("extra_source_placements")
            .and_then(|v| v.as_i64())
            .is_none_or(|n| n < 0)
        {
            errors.push("missing/invalid extra-placement count".to_string());
        }
        if row
            .get("error")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
        {
            if counts_map.get("unmeasured").copied().unwrap_or(0) == 0 {
                errors.push("map error was not counted as unmeasured".to_string());
            }
            continue;
        }
        for p in (companions.terrain)(row.get("terrain").unwrap_or(&PyJson::Null)) {
            errors.push(format!("{src_name} {map_name} terrain: {p}"));
        }
        for p in (companions.attachment)(row.get("attachment").unwrap_or(&PyJson::Null)) {
            errors.push(format!("{src_name} {map_name} attachment: {p}"));
        }
        let placements = row.get("placements").and_then(|v| v.as_i64());
        let objects = row.get("objects").and_then(|v| v.as_arr());
        if placements.is_none_or(|n| n <= 0)
            || objects.is_none_or(|o| o.len() as i64 != placements.unwrap())
        {
            errors.push("missing/empty/inconsistent placed-object results".to_string());
            continue;
        }
        let mut measured: BTreeMap<&str, i64> = BTreeMap::new();
        let mut identities: Vec<(i64, i64)> = Vec::new();
        for obj in objects.unwrap() {
            let lo = obj.get("layer_ordinal").and_then(|v| v.as_i64());
            let ix = obj.get("index").and_then(|v| v.as_i64());
            match (lo, ix) {
                (Some(a), Some(b)) if a >= 0 && b >= 0 => identities.push((a, b)),
                _ => errors.push("invalid placed-object identity".to_string()),
            }
            let Some(st) = obj.get("status").and_then(|v| v.as_str()) else {
                errors.push("unknown placed-object status".to_string());
                continue;
            };
            if !statuses.contains(st) {
                errors.push("unknown placed-object status".to_string());
                continue;
            }
            *measured.entry(st).or_insert(0) += 1;
            if st == "baseline_input_identity" {
                errors.extend(identity_problems(obj));
            }
            if st == "pass" || st == "baseline_visual_only" {
                if obj.get("collision_identical").and_then(|v| v.as_bool()) != Some(true) {
                    errors.push("corrected collision identity was not verified".to_string());
                }
                if obj
                    .get("class_collision_identical")
                    .and_then(|v| v.as_bool())
                    != Some(true)
                {
                    errors.push(
                        "resolved class collision-layer/motion policy identity was not verified"
                            .to_string(),
                    );
                }
                let variants = obj.get("scene_surface_certificates");
                let var_entries = variants.and_then(obj_entries);
                let var_keys: BTreeSet<&str> = var_entries
                    .as_ref()
                    .map(|e| e.iter().map(|(k, _)| *k).collect())
                    .unwrap_or_default();
                match var_entries.as_ref() {
                    Some(ve) if var_keys.contains("model") && var_keys.contains("lowd") => {
                        let obj_id = PyJson::Arr(vec![
                            obj.get("layer_ordinal").cloned().unwrap_or(PyJson::Null),
                            obj.get("index").cloned().unwrap_or(PyJson::Null),
                        ]);
                        for (_, cert) in ve {
                            errors.extend(certificate_problems(cert, tolerance));
                            let m = cert.get("method").and_then(|v| v.as_str());
                            if m == Some("absolute_active_contact_bound")
                                && !cert
                                    .get("placement_ids")
                                    .and_then(|v| v.as_arr())
                                    .unwrap_or(&[])
                                    .contains(&obj_id)
                            {
                                errors.push(
                                    "absolute contact proof omits this placement".to_string(),
                                );
                            }
                            if m == Some("placed_object_bidirectional_hausdorff")
                                && !cert
                                    .get("world_gpu_bounds")
                                    .and_then(|g| g.get("placement_ids"))
                                    .and_then(|v| v.as_arr())
                                    .unwrap_or(&[])
                                    .contains(&obj_id)
                            {
                                errors.push("world GPU proof omits this placement".to_string());
                            }
                        }
                    }
                    _ => {
                        errors.push("missing model/LOWD scene-surface certificates".to_string());
                    }
                }
                let draw_entries = obj.get("world_draw_dependencies").and_then(obj_entries);
                let draw_keys: Option<BTreeSet<&str>> = draw_entries
                    .as_ref()
                    .map(|e| e.iter().map(|(k, _)| *k).collect());
                if var_entries.is_none() || draw_keys != Some(var_keys.clone()) {
                    errors.push("missing complete world draw dependencies".to_string());
                } else {
                    for (state, dep) in draw_entries.unwrap() {
                        errors.extend(model_dep_problems(dep));
                        let vc = variants.unwrap().get(state).unwrap_or(&PyJson::Null);
                        let physical = vc.get("method").and_then(|v| v.as_str())
                            == Some("absolute_active_contact_bound")
                            && vc.get("status").and_then(|v| v.as_str()) == Some("pass");
                        if !physical
                            && (dep.get("status").and_then(|v| v.as_str()) != Some("pass")
                                || dep.get("complete").and_then(|v| v.as_bool()) != Some(true))
                        {
                            errors.push("unmeasured world draw coverage".to_string());
                        }
                    }
                }
                let op_entries = obj.get("opacity_certificates").and_then(obj_entries);
                let op_keys: Option<BTreeSet<&str>> = op_entries
                    .as_ref()
                    .map(|e| e.iter().map(|(k, _)| *k).collect());
                let op_bad = var_entries.is_none()
                    || op_keys != Some(var_keys)
                    || op_entries.unwrap().iter().any(|(state, v)| {
                        let vc = variants.unwrap().get(state).unwrap_or(&PyJson::Null);
                        let is_abs = vc.get("method").and_then(|m| m.as_str())
                            == Some("absolute_active_contact_bound");
                        !matches!(v, PyJson::Obj(_) | PyJson::ObjOrd(_))
                            || (!is_abs
                                && (v.get("status").and_then(|s| s.as_str()) != Some("pass")
                                    || v.get("reference_sha256") != v.get("source_sha256")))
                    });
                if op_bad {
                    errors.push("missing/unmeasured opacity dependency certificates".to_string());
                }
                if obj.get("lod_switch_identical").and_then(|v| v.as_bool()) != Some(true) {
                    errors.push("unmeasured LOD switch geometry/range correspondence".to_string());
                }
                if obj
                    .get("camera_visibility_identical")
                    .and_then(|v| v.as_bool())
                    != Some(true)
                {
                    errors.push("unmeasured camera-fade geometry correspondence".to_string());
                }
                errors.extend(camera_problems(
                    obj.get("camera_visibility_certificate")
                        .unwrap_or(&PyJson::Null),
                ));
            } else if matches!(
                st,
                "baseline_no_render_geometry" | "baseline_collision_only" | "baseline_runtime_skip"
            ) && obj
                .get("baseline")
                .and_then(|v| v.as_str())
                .is_none_or(|s| s.is_empty())
            {
                errors.push("no-render baseline was not identified".to_string());
            }
            if matches!(
                st,
                "baseline_no_render_geometry" | "baseline_collision_only" | "baseline_runtime_skip"
            ) {
                if obj
                    .get("class_collision_identical")
                    .and_then(|v| v.as_bool())
                    != Some(true)
                {
                    errors.push("no-render baseline lacks resolved policy identity".to_string());
                }
                if st == "baseline_runtime_skip" {
                    let proof = obj.get("raw_consumer_proof");
                    let p_entries = proof.and_then(obj_entries);
                    let p_keys: Option<BTreeSet<&str>> = p_entries
                        .as_ref()
                        .map(|e| e.iter().map(|(k, _)| *k).collect());
                    let exp: BTreeSet<&str> = ["reference", "source"].into_iter().collect();
                    if obj
                        .get("resolved_class_absent_both")
                        .and_then(|v| v.as_bool())
                        != Some(true)
                        || obj
                            .get("runtime_consumer_skip_proven")
                            .and_then(|v| v.as_bool())
                            != Some(true)
                        || obj.get("layout_inputs_identical").and_then(|v| v.as_bool())
                            != Some(true)
                        || p_keys != Some(exp)
                    {
                        errors.push("unproved runtime skip".to_string());
                    } else {
                        for (_, side) in p_entries.unwrap() {
                            let eb = side.get("engine_base");
                            let eb_ok = matches!(eb, None | Some(PyJson::Null))
                                || matches!(
                                    eb.and_then(|v| v.as_str()),
                                    Some("prop" | "building" | "commandpost")
                                );
                            if side.get("skip").and_then(|v| v.as_bool()) != Some(true)
                                || !eb_ok
                                || side
                                    .get("class_files")
                                    .and_then(|v| v.as_i64())
                                    .is_none_or(|n| n <= 0)
                                || side
                                    .get("class_inputs_sha256")
                                    .and_then(|v| v.as_str())
                                    .is_none_or(|s| s.len() != 64)
                            {
                                errors
                                    .push("invalid raw runtime-consumer skip evidence".to_string());
                            }
                        }
                    }
                } else if obj.get("render_absent_both").and_then(|v| v.as_bool()) == Some(true)
                    && (obj
                        .get("raw_class_inputs_identical")
                        .and_then(|v| v.as_bool())
                        != Some(true)
                        || obj
                            .get("raw_class_inputs_sha256")
                            .and_then(|v| v.as_str())
                            .is_none_or(|s| s.len() != 64)
                        || obj
                            .get("raw_class_files")
                            .and_then(|v| v.as_i64())
                            .is_none_or(|n| n <= 0))
                {
                    errors.push(
                        "missing raw runtime-consumer inputs for absent direct art/class"
                            .to_string(),
                    );
                }
                if st == "baseline_collision_only"
                    && (obj.get("render_absent_both").and_then(|v| v.as_bool()) != Some(true)
                        || obj.get("collision_identical").and_then(|v| v.as_bool()) != Some(true))
                {
                    errors.push("invisible collision baseline was not proved".to_string());
                }
            }
        }
        let uniq_ids: BTreeSet<(i64, i64)> = identities.iter().copied().collect();
        if uniq_ids.len() != identities.len() {
            errors.push("duplicate placed-object identity".to_string());
        }
        let nonzero_counts: BTreeMap<&str, i64> = counts_map
            .iter()
            .filter(|&(_, &v)| v != 0)
            .map(|(&k, &v)| (k, v))
            .collect();
        if measured != nonzero_counts {
            errors.push("placed-object counts do not match results".to_string());
        }
        if counts_map.get("pass").copied().unwrap_or(0) == 0
            && counts_map.get("offender").copied().unwrap_or(0) == 0
        {
            errors.push("map has no measured collision-surface results".to_string());
        }
    }
    let actual_set: BTreeSet<(String, String)> = actual.iter().cloned().collect();
    if actual.len() != actual_set.len() {
        errors.push("duplicate source/map rows".to_string());
    }
    if actual_set != expected {
        let missing = expected.difference(&actual_set).count();
        let extra = actual_set.difference(&expected).count();
        errors.push(format!(
            "source/map coverage differs: {missing} missing, {extra} extra"
        ));
    }
    errors
}

pub fn run_check(args: Vec<String>) -> Result<i32> {
    run_check_with(args, &mut |reference,
                               folder,
                               key,
                               name,
                               tolerance,
                               samples,
                               max_cells| {
        let mut cb = |msg: &str| println!("{msg}");
        compare_map(
            reference,
            folder,
            key,
            name,
            tolerance,
            samples,
            max_cells,
            Some(&mut cb),
        )
    })
}

/// compare_map stand-in: (reference, folder, key, name, tolerance, samples, max_cells).
pub(crate) type CompareFn<'a> =
    dyn FnMut(&Path, &Path, &str, &str, f64, usize, usize) -> Result<PyJson> + 'a;

/// run_check with an injectable per-map measurement (tests isolate the CLI scope rules).
pub(crate) fn run_check_with(args: Vec<String>, compare: &mut CompareFn) -> Result<i32> {
    let mut reference: Option<PathBuf> = None;
    let mut raw_cases: Vec<String> = Vec::new();
    let mut maps: Vec<String> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut table: Option<PathBuf> = None;
    let mut tolerance = DEFAULT_TOLERANCE_M;
    let mut samples = 256usize;
    let mut max_cells = DEFAULT_MAX_CELLS;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask alignment check --reference DIR --case NAME=ASSETS [--map MAP] --out FILE [--table CSV] [--tolerance M] [--samples N] [--max-cells N]"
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
            "--out" if i + 1 < args.len() => {
                out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--table" if i + 1 < args.len() => {
                table = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--tolerance" if i + 1 < args.len() => {
                tolerance = args[i + 1].parse::<f64>()?;
                i += 2;
            }
            "--samples" if i + 1 < args.len() => {
                samples = args[i + 1].parse::<usize>()?;
                i += 2;
            }
            "--max-cells" if i + 1 < args.len() => {
                max_cells = args[i + 1].parse::<usize>()?;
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
    if !tolerance.is_finite()
        || !(0.0..=MAX_TOLERANCE_M).contains(&tolerance)
        || samples < 4
        || max_cells < 1
    {
        return util::usage(
            "tolerance must be finite and between 0 and .1; samples must be >=4; max-cells must be >=1",
        );
    }
    let mut cases: Vec<(String, PathBuf)> = Vec::new();
    let mut seen_names = BTreeSet::new();
    for raw in &raw_cases {
        let Some((name, folder)) = raw.split_once('=') else {
            return util::usage("each --case must be NAME=ASSETS");
        };
        if name.is_empty() || !seen_names.insert(name.to_string()) {
            return util::usage("case names must be nonempty and unique");
        }
        cases.push((name.to_string(), PathBuf::from(folder)));
    }
    let mut all_roots: Vec<&Path> = vec![ref_dir.as_path()];
    for (_, p) in &cases {
        all_roots.push(p.as_path());
    }
    let full_keys = discover_maps(&all_roots);
    let keys: Vec<String> = if maps.is_empty() {
        full_keys.iter().cloned().collect()
    } else {
        maps.clone()
    };
    let out_abs = py_resolve(&out_path);
    for root in &all_roots {
        if out_abs.starts_with(py_resolve(root)) {
            return util::usage("alignment output must be outside the baked input roots");
        }
    }
    let inputs_before = capture(&ref_dir, &cases);
    if keys.is_empty() {
        return util::usage("reference has no maps");
    }
    let key_set: BTreeSet<String> = keys.iter().cloned().collect();
    let acceptance_eligible =
        maps.is_empty() && key_set == full_keys && tolerance <= DEFAULT_TOLERANCE_M;

    let mut source_paths = BTreeMap::new();
    for (name, folder) in &cases {
        let resolved = py_resolve(folder).to_string_lossy().into_owned();
        source_paths.insert(name.clone(), PyJson::Str(resolved));
    }

    let mut rows = Vec::new();
    for (name, folder) in &cases {
        for key in &keys {
            let row = match compare(&ref_dir, folder, key, name, tolerance, samples, max_cells) {
                Ok(r) => r,
                Err(exc) => PyJson::obj_ord([
                    ("source", PyJson::Str(name.clone())),
                    ("map", PyJson::Str(key.clone())),
                    ("error", PyJson::Str(exc.to_string())),
                    ("counts", PyJson::obj_ord([("unmeasured", PyJson::Int(1))])),
                    ("placements", PyJson::Int(0)),
                    ("extra_source_placements", PyJson::Int(0)),
                ]),
            };
            let counts_str = row
                .get("counts")
                .map(crate::alignment::pynum::py_repr)
                .unwrap_or_else(|| "None".to_string());
            println!("{name} {key} {counts_str}");
            rows.push(row);
            if let Some(p) = out_path.parent() {
                if !p.as_os_str().is_empty() {
                    fs::create_dir_all(p)?;
                }
            }
            let partial = PyJson::obj_ord([
                ("schema", PyJson::Int(SCHEMA)),
                ("complete", PyJson::Bool(false)),
                (
                    "reference",
                    PyJson::Str(ref_dir.to_string_lossy().into_owned()),
                ),
                ("source_paths", PyJson::Obj(source_paths.clone())),
                ("acceptance_eligible", PyJson::Bool(acceptance_eligible)),
                ("tolerance_m", PyJson::Float(tolerance)),
                ("margin_reason", PyJson::Str(MARGIN_REASON.to_string())),
                ("diagnostic_samples_per_mesh", PyJson::Int(samples as i64)),
                ("method", PyJson::Str(METHOD.to_string())),
                ("maps", PyJson::Arr(rows.clone())),
            ]);
            fs::write(&out_path, format!("{}\n", partial.dumps_indent(2)?))?;
        }
    }

    let input_stability = finish(&inputs_before, &ref_dir, &cases);
    let final_report = PyJson::obj_ord([
        ("schema", PyJson::Int(SCHEMA)),
        ("complete", PyJson::Bool(true)),
        (
            "reference",
            PyJson::Str(ref_dir.to_string_lossy().into_owned()),
        ),
        ("tolerance_m", PyJson::Float(tolerance)),
        ("source_paths", PyJson::Obj(source_paths)),
        ("acceptance_eligible", PyJson::Bool(acceptance_eligible)),
        ("margin_reason", PyJson::Str(MARGIN_REASON.to_string())),
        ("diagnostic_samples_per_mesh", PyJson::Int(samples as i64)),
        ("method", PyJson::Str(METHOD.to_string())),
        ("maps", PyJson::Arr(rows.clone())),
        ("input_stability", input_stability.clone()),
    ]);
    if let Some(p) = out_path.parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p)?;
        }
    }
    fs::write(&out_path, format!("{}\n", final_report.dumps_indent(2)?))?;

    if let Some(table_path) = table {
        let mut lines = vec![
            "source,map,placements,pass,offender,unmeasured,baseline_visual_only,baseline_no_render_geometry,baseline_collision_only,baseline_runtime_skip,terrain,attachment".to_string(),
        ];
        for r in &rows {
            let c = r.get("counts");
            let cv = |k: &str| {
                c.and_then(|m| m.get(k))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
            };
            let t_st = r
                .get("terrain")
                .and_then(|t| t.get("status"))
                .and_then(|s| s.as_str())
                .unwrap_or("unmeasured");
            let a_st = r
                .get("attachment")
                .and_then(|t| t.get("status"))
                .and_then(|s| s.as_str())
                .unwrap_or("unmeasured");
            lines.push(format!(
                "{},{},{},{},{},{},{},{},{},{},{},{}",
                r.get("source").and_then(|v| v.as_str()).unwrap_or(""),
                r.get("map").and_then(|v| v.as_str()).unwrap_or(""),
                r.get("placements").and_then(|v| v.as_i64()).unwrap_or(0),
                cv("pass"),
                cv("offender"),
                cv("unmeasured"),
                cv("baseline_visual_only"),
                cv("baseline_no_render_geometry"),
                cv("baseline_collision_only"),
                cv("baseline_runtime_skip"),
                t_st,
                a_st
            ));
        }
        if let Some(p) = table_path.parent() {
            if !p.as_os_str().is_empty() {
                fs::create_dir_all(p)?;
            }
        }
        fs::write(&table_path, format!("{}\n", lines.join("\n")))?;
    }

    let any_fail = input_stability.get("status").and_then(|v| v.as_str()) != Some("pass")
        || !acceptance_eligible
        || rows.iter().any(|r| {
            let c = r.get("counts");
            r.get("error").is_some()
                || r.get("extra_source_placements")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    != 0
                || c.and_then(|m| m.get("offender"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    != 0
                || c.and_then(|m| m.get("unmeasured"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    != 0
                || ["terrain", "attachment"].iter().any(|name| {
                    let sub = r.get(name);
                    sub.and_then(|v| v.get("complete"))
                        .and_then(|b| b.as_bool())
                        != Some(true)
                        || sub.and_then(|v| v.get("status")).and_then(|s| s.as_str())
                            != Some("pass")
                })
        });
    Ok(i32::from(any_fail))
}

pub fn run_validate_report(args: Vec<String>) -> Result<i32> {
    let mut report_path: Option<PathBuf> = None;
    let mut reference: Option<PathBuf> = None;
    let mut raw_cases: Vec<String> = Vec::new();
    let mut expected_tolerance = DEFAULT_TOLERANCE_M;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask alignment validate-report --report FILE --reference DIR --case NAME=ASSETS [--tolerance M]"
                );
                return Ok(0);
            }
            "--report" if i + 1 < args.len() => {
                report_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--reference" if i + 1 < args.len() => {
                reference = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--case" if i + 1 < args.len() => {
                raw_cases.push(args[i + 1].clone());
                i += 2;
            }
            "--tolerance" if i + 1 < args.len() => {
                expected_tolerance = args[i + 1].parse::<f64>()?;
                i += 2;
            }
            other => return util::usage(format!("unknown argument {other}")),
        }
    }
    let (Some(rp), Some(ref_dir)) = (report_path, reference) else {
        return util::usage("--report and --reference are required");
    };
    let text = fs::read_to_string(&rp)?;
    let report = PyJson::parse_ordered(&text)?;
    let probs = report_problems(&report, &ref_dir, &raw_cases, expected_tolerance);
    for p in &probs {
        println!("{p}");
    }
    Ok(i32::from(!probs.is_empty()))
}
