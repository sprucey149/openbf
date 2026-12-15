//! Validation for terrain render dependency receipts (split from terrain_deps.rs).

use crate::alignment::terrain_check::MARGIN_M;
use crate::alignment::terrain_deps::KINDS;
use crate::version::py_json::PyJson;

fn is_finite_num(val: &PyJson) -> bool {
    match val {
        PyJson::Int(_) => true,
        PyJson::Float(f) => f.is_finite(),
        _ => false,
    }
}

fn is_dict(v: &PyJson) -> bool {
    matches!(v, PyJson::Obj(_) | PyJson::ObjOrd(_))
}

pub fn dependency_problems(receipt: &PyJson) -> Vec<String> {
    if !is_dict(receipt)
        || receipt.get("schema").and_then(|v| v.as_i64()) != Some(1)
        || !matches!(receipt.get("complete"), Some(PyJson::Bool(_)))
    {
        return vec!["invalid terrain dependency receipt schema".to_string()];
    }
    let mut errors = Vec::new();
    let status = receipt.get("status").and_then(|v| v.as_str());
    if !matches!(status, Some("pass" | "offender" | "unmeasured")) {
        errors.push("invalid terrain dependency status".to_string());
    }
    let tiers_ok = receipt
        .get("tiers")
        .and_then(|v| v.as_arr())
        .is_some_and(|a| {
            a.len() == 2 && a[0].as_str() == Some("ps2") && a[1].as_str() == Some("pc")
        });
    if !tiers_ok {
        errors.push("terrain dependencies omit a texture tier".to_string());
    }
    let Some(records) = receipt.get("records").and_then(|v| v.as_arr()) else {
        errors.push("missing terrain dependency records".to_string());
        return errors;
    };
    if records.is_empty() {
        errors.push("missing terrain dependency records".to_string());
        return errors;
    }
    let mut policies: Vec<(bool, bool)> = Vec::new();
    for row in records {
        if is_dict(row)
            && row.get("kind").and_then(|v| v.as_str()) == Some("policy")
            && row.get("reference").is_some_and(is_dict)
        {
            for side in ["reference", "source"] {
                let Some(pol) = row.get(side).filter(|v| is_dict(v)) else {
                    errors.push("invalid typed terrain draw policy".to_string());
                    continue;
                };
                if ["enabled", "base", "far_cull_flag", "lowres_flag"]
                    .iter()
                    .any(|f| !matches!(pol.get(f), Some(PyJson::Bool(_))))
                {
                    errors.push("invalid typed terrain draw policy".to_string());
                    continue;
                }
                let near = pol.get("near_cull").filter(|v| !matches!(v, PyJson::Null));
                let far = pol.get("far_range").filter(|v| !matches!(v, PyJson::Null));
                let bad_near =
                    near.is_some_and(|v| !is_finite_num(v) || v.as_f64().unwrap() <= 0.0);
                let bad_far = far.is_some_and(|v| {
                    let Some(arr) = v.as_arr() else {
                        return true;
                    };
                    if arr.len() != 2 || !arr.iter().all(is_finite_num) {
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
                rref.get("far_cull_flag").and_then(|v| v.as_bool()),
                rref.get("lowres_flag").and_then(|v| v.as_bool()),
            ) {
                (Some(a), Some(b)) => policies.push((a, b)),
                _ => errors.push("invalid terrain cull/LOWR flag".to_string()),
            }
        }
        let kind_ok = row
            .get("kind")
            .and_then(|v| v.as_str())
            .is_some_and(|k| KINDS.contains(&k));
        let st_val = row.get("status").and_then(|v| v.as_str());
        let st_ok = matches!(st_val, Some("pass" | "offender" | "unmeasured"));
        let comp_val = row.get("complete").and_then(|v| v.as_bool());
        let reason_ok = row.get("reason").and_then(|v| v.as_str()).is_some();
        let tier_ok = matches!(
            row.get("tier"),
            None | Some(PyJson::Null) | Some(PyJson::Str(_))
        ) && row
            .get("tier")
            .and_then(|v| v.as_str())
            .is_none_or(|t| t == "ps2" || t == "pc");
        if let Some(cv) = comp_val {
            if !is_dict(row) || !kind_ok || !st_ok || !reason_ok || !tier_ok {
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
                .filter(|r| is_dict(r))
                .any(|r| r.get("status").and_then(|v| v.as_str()) != Some("pass")))
    {
        errors.push("passing terrain dependencies contain an unproven record".to_string());
    }
    let all_complete = records
        .iter()
        .filter(|r| is_dict(r))
        .all(|r| r.get("complete").and_then(|v| v.as_bool()) == Some(true));
    if complete != all_complete {
        errors.push("terrain dependency completion disagrees with records".to_string());
    }
    if status == Some("pass") {
        let Some(req) = receipt.get("requirements").filter(|v| is_dict(v)) else {
            errors.push("missing terrain dependency requirements".to_string());
            return errors;
        };
        let bp = req.get("base_primitives").and_then(|v| v.as_i64());
        let br = req.get("base_records_per_tier").and_then(|v| v.as_i64());
        let fr = req.get("far_records_per_tier").and_then(|v| v.as_i64());
        let dfr = req.get("direct_far_required").and_then(|v| v.as_bool());
        let (Some(bp), Some(br), Some(fr), Some(dfr)) = (bp, br, fr, dfr) else {
            errors.push("missing terrain dependency requirements".to_string());
            return errors;
        };
        if bp < 0 || br < 0 || (fr != 0 && fr != 1) {
            errors.push("missing terrain dependency requirements".to_string());
            return errors;
        }
        let policy_rows: Vec<&PyJson> = records
            .iter()
            .filter(|r| {
                is_dict(r)
                    && r.get("kind").and_then(|v| v.as_str()) == Some("policy")
                    && r.get("reference").is_some_and(is_dict)
                    && r.get("source").is_some_and(is_dict)
            })
            .collect();
        let base_active = policy_rows.iter().any(|r| {
            ["reference", "source"]
                .iter()
                .any(|s| r.get(s).unwrap().get("base").and_then(|v| v.as_bool()) == Some(true))
        });
        let source_base = policy_rows.iter().any(|r| {
            r.get("source")
                .unwrap()
                .get("base")
                .and_then(|v| v.as_bool())
                == Some(true)
        });
        let far_active = policy_rows.iter().any(|r| {
            ["reference", "source"].iter().any(|s| {
                !matches!(
                    r.get(s).unwrap().get("far_range"),
                    None | Some(PyJson::Null)
                )
            })
        });
        let extra_far = policy_rows.iter().any(|r| {
            matches!(
                r.get("reference").unwrap().get("far_range"),
                None | Some(PyJson::Null)
            ) && !matches!(
                r.get("source").unwrap().get("far_range"),
                None | Some(PyJson::Null)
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
                        is_dict(r)
                            && r.get("kind").and_then(|v| v.as_str()) == Some(kind)
                            && r.get("tier").and_then(|v| v.as_str()) == Some(tier)
                    })
                    .count() as i64;
                if actual != count {
                    errors.push(format!("missing or duplicate {tier} {kind} proof"));
                }
            }
        }
        let direct: Vec<&PyJson> = records
            .iter()
            .filter(|r| {
                is_dict(r) && r.get("kind").and_then(|v| v.as_str()) == Some("far_geometry")
            })
            .collect();
        if direct.len() != usize::from(extra_far) {
            errors.push("missing or duplicate direct far geometry proof".to_string());
        }
        for row in direct {
            let src = row.get("source").filter(|v| is_dict(v));
            let rref = row.get("reference").filter(|v| is_dict(v));
            let margin_ok = rref
                .and_then(|r| r.get("absolute_margin_m"))
                .and_then(|v| v.as_f64())
                == Some(MARGIN_M);
            let cov_ok = src
                .and_then(|s| s.get("coverage_complete"))
                .and_then(|v| v.as_bool())
                == Some(true);
            let fields_ok = ["height_worst_m", "coverage_upper_bound_m"]
                .iter()
                .all(|f| {
                    src.and_then(|s| s.get(f)).is_some_and(|v| {
                        is_finite_num(v) && (0.0..=MARGIN_M).contains(&v.as_f64().unwrap())
                    })
                });
            if !margin_ok || !cov_ok || !fields_ok {
                errors.push("invalid direct far geometry bound".to_string());
            }
        }
    }
    errors
}
