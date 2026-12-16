//! Validation for terrain render dependency receipts (split from terrain_deps.rs).

use crate::alignment::terrain_check::MARGIN_M;
use crate::alignment::terrain_deps::{val_is_finite_num, val_is_nonneg_finite, KINDS};
use crate::json::Value;
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::path::PathBuf;

pub fn dependency_problems_val(receipt: &Value) -> Vec<String> {
    if receipt.as_obj().is_none()
        || receipt.get("schema").and_then(Value::as_i64) != Some(1)
        || !matches!(receipt.get("complete"), Some(Value::Bool(_)))
    {
        return vec!["invalid terrain dependency receipt schema".to_string()];
    }
    let mut errors = Vec::new();
    let status = receipt.get("status").and_then(Value::as_str);
    if !matches!(status, Some("pass" | "offender" | "unmeasured")) {
        errors.push("invalid terrain dependency status".to_string());
    }
    let tiers_ok = receipt
        .get("tiers")
        .and_then(Value::as_arr)
        .is_some_and(|a| {
            a.len() == 2 && a[0].as_str() == Some("ps2") && a[1].as_str() == Some("pc")
        });
    if !tiers_ok {
        errors.push("terrain dependencies omit a texture tier".to_string());
    }
    let Some(records) = receipt.get("records").and_then(Value::as_arr) else {
        errors.push("missing terrain dependency records".to_string());
        return errors;
    };
    if records.is_empty() {
        errors.push("missing terrain dependency records".to_string());
        return errors;
    }
    let mut policies: Vec<(bool, bool)> = Vec::new();
    for row in records {
        if row.as_obj().is_some()
            && row.get("kind").and_then(Value::as_str) == Some("policy")
            && row.get("reference").is_some_and(|v| v.as_obj().is_some())
        {
            for side in ["reference", "source"] {
                let Some(pol) = row.get(side).filter(|v| v.as_obj().is_some()) else {
                    errors.push("invalid typed terrain draw policy".to_string());
                    continue;
                };
                if ["enabled", "base", "far_cull_flag", "lowres_flag"]
                    .iter()
                    .any(|f| !matches!(pol.get(f), Some(Value::Bool(_))))
                {
                    errors.push("invalid typed terrain draw policy".to_string());
                    continue;
                }
                let near = pol.get("near_cull").filter(|v| !matches!(v, Value::Null));
                let far = pol.get("far_range").filter(|v| !matches!(v, Value::Null));
                let bad_near =
                    near.is_some_and(|v| !val_is_finite_num(v) || v.as_f64().unwrap() <= 0.0);
                let bad_far = far.is_some_and(|v| {
                    let Some(arr) = v.as_arr() else {
                        return true;
                    };
                    if arr.len() != 2 || !arr.iter().all(val_is_finite_num) {
                        return true;
                    }
                    let a = arr[0].as_f64().unwrap();
                    let b = arr[1].as_f64().unwrap();
                    !(0.0 < a && a < b)
                });
                let enabled = pol.get("enabled").unwrap().as_bool().unwrap();
                let base = pol.get("base").unwrap().as_bool().unwrap();
                let fc = pol.get("far_cull_flag").unwrap().as_bool().unwrap();
                let lr = pol.get("lowres_flag").unwrap().as_bool().unwrap();
                if bad_near
                    || bad_far
                    || (base && !enabled)
                    || (!fc && (near.is_some() || far.is_some()))
                    || (!lr && far.is_some())
                {
                    errors.push("invalid terrain draw range policy".to_string());
                }
            }
            let rref = row.get("reference").unwrap();
            match (
                rref.get("far_cull_flag").and_then(Value::as_bool),
                rref.get("lowres_flag").and_then(Value::as_bool),
            ) {
                (Some(a), Some(b)) => policies.push((a, b)),
                _ => errors.push("invalid terrain cull/LOWR flag".to_string()),
            }
        }
        let kind_ok = row
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| KINDS.contains(&k));
        let st_val = row.get("status").and_then(Value::as_str);
        let st_ok = matches!(st_val, Some("pass" | "offender" | "unmeasured"));
        let comp_val = row.get("complete").and_then(Value::as_bool);
        let reason_ok = row.get("reason").and_then(Value::as_str).is_some();
        let tier_ok = matches!(
            row.get("tier"),
            None | Some(Value::Null) | Some(Value::Str(_))
        ) && row
            .get("tier")
            .and_then(Value::as_str)
            .is_none_or(|t| t == "ps2" || t == "pc");
        if let Some(cv) = comp_val {
            if row.as_obj().is_none() || !kind_ok || !st_ok || !reason_ok || !tier_ok {
                errors.push("invalid terrain dependency record".to_string());
            } else if cv != (st_val != Some("unmeasured")) {
                errors
                    .push("terrain dependency record completion disagrees with status".to_string());
            }
        } else {
            errors.push("invalid terrain dependency record".to_string());
        }
    }
    policies.sort();
    let complete = receipt.get("complete").unwrap().as_bool().unwrap();
    if status == Some("pass")
        && policies != vec![(false, false), (false, true), (true, false), (true, true)]
    {
        errors.push("passing terrain dependencies omit a cull/LOWR variant".to_string());
    }
    if status == Some("pass")
        && (!complete
            || records
                .iter()
                .filter(|r| r.as_obj().is_some())
                .any(|r| r.get("status").and_then(Value::as_str) != Some("pass")))
    {
        errors.push("passing terrain dependencies contain an unproven record".to_string());
    }
    let all_complete = records
        .iter()
        .filter(|r| r.as_obj().is_some())
        .all(|r| r.get("complete").and_then(Value::as_bool) == Some(true));
    if complete != all_complete {
        errors.push("terrain dependency completion disagrees with records".to_string());
    }
    if status == Some("pass") {
        let Some(req) = receipt.get("requirements").filter(|v| v.as_obj().is_some()) else {
            errors.push("missing terrain dependency requirements".to_string());
            return errors;
        };
        let bp = req.get("base_primitives").and_then(Value::as_i64);
        let br = req.get("base_records_per_tier").and_then(Value::as_i64);
        let fr = req.get("far_records_per_tier").and_then(Value::as_i64);
        let dfr = req.get("direct_far_required").and_then(Value::as_bool);
        let (Some(bp), Some(br), Some(fr), Some(dfr)) = (bp, br, fr, dfr) else {
            errors.push("missing terrain dependency requirements".to_string());
            return errors;
        };
        if bp < 0 || br < 0 || (fr != 0 && fr != 1) {
            errors.push("missing terrain dependency requirements".to_string());
            return errors;
        }
        let policy_rows: Vec<&Value> = records
            .iter()
            .filter(|r| {
                r.as_obj().is_some()
                    && r.get("kind").and_then(Value::as_str) == Some("policy")
                    && r.get("reference").is_some_and(|v| v.as_obj().is_some())
                    && r.get("source").is_some_and(|v| v.as_obj().is_some())
            })
            .collect();
        let base_active = policy_rows.iter().any(|r| {
            ["reference", "source"]
                .iter()
                .any(|s| r.get(s).unwrap().get("base").and_then(Value::as_bool) == Some(true))
        });
        let source_base = policy_rows.iter().any(|r| {
            r.get("source")
                .unwrap()
                .get("base")
                .and_then(Value::as_bool)
                == Some(true)
        });
        let far_active = policy_rows.iter().any(|r| {
            ["reference", "source"]
                .iter()
                .any(|s| !matches!(r.get(s).unwrap().get("far_range"), None | Some(Value::Null)))
        });
        let extra_far = policy_rows.iter().any(|r| {
            matches!(
                r.get("reference").unwrap().get("far_range"),
                None | Some(Value::Null)
            ) && !matches!(
                r.get("source").unwrap().get("far_range"),
                None | Some(Value::Null)
            )
        });
        let expected_br = if base_active { bp.max(1) } else { 0 };
        if (source_base && bp < 1)
            || (!source_base && bp != 0)
            || br != expected_br
            || fr != i64::from(far_active)
            || dfr != extra_far
        {
            errors.push("terrain dependency requirements disagree with draw policy".to_string());
        }
        for tier in ["ps2", "pc"] {
            for (kind, count) in [("base_texture", br), ("far_texture", fr), ("far_alpha", fr)] {
                let actual = records
                    .iter()
                    .filter(|r| {
                        r.as_obj().is_some()
                            && r.get("kind").and_then(Value::as_str) == Some(kind)
                            && r.get("tier").and_then(Value::as_str) == Some(tier)
                    })
                    .count() as i64;
                if actual != count {
                    errors.push(format!("missing or duplicate {tier} {kind} proof"));
                }
            }
        }
        let direct: Vec<&Value> = records
            .iter()
            .filter(|r| {
                r.as_obj().is_some()
                    && r.get("kind").and_then(Value::as_str) == Some("far_geometry")
            })
            .collect();
        if direct.len() != usize::from(extra_far) {
            errors.push("missing or duplicate direct far geometry proof".to_string());
        }
        for row in direct {
            let src = row.get("source").filter(|v| v.as_obj().is_some());
            let rref = row.get("reference").filter(|v| v.as_obj().is_some());
            let margin_ok = rref
                .and_then(|r| r.get("absolute_margin_m"))
                .and_then(Value::as_f64)
                == Some(MARGIN_M);
            let cov_ok = src
                .and_then(|s| s.get("coverage_complete"))
                .and_then(Value::as_bool)
                == Some(true);
            let fields_ok = ["height_worst_m", "coverage_upper_bound_m"]
                .iter()
                .all(|f| {
                    src.and_then(|s| s.get(f)).is_some_and(|v| {
                        val_is_finite_num(v) && (0.0..=MARGIN_M).contains(&v.as_f64().unwrap())
                    })
                });
            if !margin_ok || !cov_ok || !fields_ok {
                errors.push("invalid direct far geometry bound".to_string());
            }
        }
    }
    errors
}

pub fn terrain_problems_val(receipt: &Value) -> Vec<String> {
    if receipt.as_obj().is_none()
        || receipt.get("schema").and_then(Value::as_i64) != Some(1)
        || !matches!(receipt.get("complete"), Some(Value::Bool(_)))
    {
        return vec!["invalid terrain receipt schema".to_string()];
    }
    let mut errors = Vec::new();
    let status = receipt.get("status").and_then(Value::as_str);
    let ref_obj = receipt.get("reference").filter(|v| v.as_obj().is_some());
    if !matches!(status, Some("pass" | "offender" | "unmeasured")) || ref_obj.is_none() {
        errors.push("invalid terrain receipt status/reference".to_string());
    }
    let complete = receipt.get("complete").unwrap().as_bool().unwrap();
    if status == Some("pass") && !complete {
        errors.push("passing terrain receipt is incomplete".to_string());
    }
    let deps = receipt.get("dependencies").unwrap_or(&Value::Null);
    for p in dependency_problems_val(deps) {
        errors.push(format!("terrain render dependencies: {p}"));
    }
    if status == Some("pass")
        && (deps.as_obj().is_none()
            || deps.get("status").and_then(Value::as_str) != Some("pass")
            || deps.get("complete").and_then(Value::as_bool) != Some(true))
    {
        errors.push("passing terrain receipt has unproven render dependencies".to_string());
    }
    if receipt.get("margin_m").and_then(Value::as_f64) != Some(MARGIN_M) {
        errors.push("unexpected terrain margin".to_string());
    }
    if !val_is_nonneg_finite(receipt.get("worst_excess_m")) {
        errors.push("invalid terrain worst excess".to_string());
    }
    let Some(surfaces) = receipt.get("surfaces").and_then(Value::as_arr) else {
        errors.push("missing terrain surfaces".to_string());
        return errors;
    };
    let mut names = HashSet::new();
    for row in surfaces {
        let name = row.get("name").and_then(Value::as_str);
        let name_ok = matches!(
            name,
            Some("terrain_base" | "terrain_layers" | "terrain_far")
        );
        let row_comp = row.get("complete").and_then(Value::as_bool);
        let row_st = row.get("status").and_then(Value::as_str);
        let tris = row.get("triangles").and_then(Value::as_i64);
        if row.as_obj().is_none()
            || !name_ok
            || row_comp.is_none()
            || !matches!(row_st, Some("pass" | "offender" | "unmeasured"))
            || tris.is_none_or(|t| t < 1)
        {
            errors.push("invalid terrain surface record".to_string());
            continue;
        }
        let n = name.unwrap();
        if !names.insert(n.to_string()) {
            errors.push("duplicate terrain surface".to_string());
        }
        for key in [
            "worst_m",
            "baseline_m",
            "excess_m",
            "missing_area_m2",
            "overcut_area_m2",
        ] {
            if !val_is_nonneg_finite(row.get(key)) {
                errors.push(format!("invalid terrain {key}"));
            }
        }
        let ident = row
            .get("reference_bytes_identical")
            .and_then(Value::as_bool);
        if ident.is_none() {
            errors.push("invalid terrain byte-identity flag".to_string());
        }
        if row_st == Some("pass") {
            if !row_comp.unwrap() {
                errors.push("passing terrain surface is incomplete".to_string());
            }
            if ident != Some(true) {
                let wm = row
                    .get("worst_m")
                    .and_then(Value::as_f64)
                    .unwrap_or(f64::INFINITY);
                if wm > MARGIN_M {
                    errors.push("passing donor terrain exceeds height margin".to_string());
                }
                let bound = row.get("coverage_upper_bound_m");
                let cov_ok = row.get("coverage_complete").and_then(Value::as_bool) == Some(true)
                    && val_is_nonneg_finite(bound)
                    && bound.and_then(Value::as_f64).is_some_and(|b| b <= MARGIN_M);
                if !cov_ok {
                    errors.push(
                        "passing donor terrain lacks a continuous coverage bound".to_string(),
                    );
                }
            }
        }
    }
    let kind = ref_obj.and_then(|r| r.get("kind")).and_then(Value::as_str);
    if !matches!(kind, Some("absent" | "heightfield")) {
        errors.push("unknown reference terrain kind".to_string());
    }
    if kind == Some("absent") && !surfaces.is_empty() {
        errors.push("surface without reference terrain".to_string());
    }
    if kind == Some("heightfield") && status == Some("pass") && !names.contains("terrain_base") {
        errors.push("heightfield has no measured base surface".to_string());
    }
    errors
}

pub(crate) struct AlignMapArgs {
    pub reference: PathBuf,
    pub case: PathBuf,
    pub map: String,
    pub out: Option<PathBuf>,
}

pub(crate) fn parse_align_map_args(
    args: &[String],
    usage: &str,
    require_out: bool,
) -> Result<Option<AlignMapArgs>> {
    let mut a = crate::util::Args::new(args.to_vec());
    if a.flag("-h") || a.flag("--help") {
        println!("{usage}");
        return Ok(None);
    }
    let reference = a.value("--reference")?.map(PathBuf::from);
    let case = a.value("--case")?.map(PathBuf::from);
    let map = a.value("--map")?;
    let out = a.value("--out")?.map(PathBuf::from);
    let extra = a.rest()?;
    if let Some(other) = extra.first() {
        bail!("unknown argument {other}");
    }
    let (Some(reference), Some(case), Some(map)) = (reference, case, map) else {
        if require_out {
            bail!("--reference, --case, --map, and --out are required");
        }
        bail!("--reference, --case, and --map are required");
    };
    if require_out && out.is_none() {
        bail!("--reference, --case, --map, and --out are required");
    }
    Ok(Some(AlignMapArgs {
        reference,
        case,
        map,
        out,
    }))
}
