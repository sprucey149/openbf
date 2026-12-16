//! Attachment receipt validator and CLI runner (split from attachment_check.rs).

use crate::alignment::attachment_check::{
    attachment_map_typed, AttachRow, LOAD_CONSUMERS, METHOD, REQUIRED_CATEGORIES,
};
use crate::alignment::terrain_deps::to_value;
use crate::alignment::terrain_deps_validate::parse_align_map_args;
use crate::json::{self, Style, Value};
use crate::util;
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

pub fn attachment_problems_val(receipt: &Value) -> Vec<String> {
    if receipt.as_obj().is_none() {
        return vec!["attachment receipt missing or not an object".to_string()];
    }
    let mut errors = Vec::new();
    if receipt.get("method").and_then(Value::as_str) != Some(METHOD) {
        errors.push("attachment method missing or unsupported".to_string());
    }
    let status = receipt.get("status").and_then(Value::as_str);
    if !matches!(receipt.get("complete"), Some(Value::Bool(_)))
        || !matches!(status, Some("pass" | "offender" | "unmeasured"))
    {
        errors.push("attachment completeness or status invalid".to_string());
    }
    let categories = receipt.get("categories");
    let objects = receipt.get("objects");
    if !categories.is_some_and(|v| v.as_obj().is_some())
        || !objects.is_some_and(|v| v.as_arr().is_some())
    {
        errors.push("invalid attachment categories or objects".to_string());
        return errors;
    }
    let categories = categories.unwrap();
    let objects = objects.unwrap().as_arr().unwrap();
    let cat_keys: BTreeSet<&str> = categories
        .as_obj()
        .unwrap_or(&[])
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    let req_keys: BTreeSet<&str> = REQUIRED_CATEGORIES.iter().copied().collect();
    if cat_keys != req_keys {
        errors.push("attachment categories incomplete or unknown".to_string());
    }
    for &cat in REQUIRED_CATEGORIES {
        let rows: Vec<&Value> = objects
            .iter()
            .filter(|r| {
                r.as_obj().is_some() && r.get("category").and_then(Value::as_str) == Some(cat)
            })
            .collect();
        let value = categories.get(cat).unwrap_or(&Value::Null);
        let vst = value.get("status").and_then(Value::as_str);
        let vitems = value.get("items").and_then(Value::as_i64);
        if !matches!(vst, Some("pass" | "offender" | "unmeasured"))
            || vitems != Some(rows.len() as i64)
        {
            errors.push(format!("{cat}: incomplete or inconsistent inventory"));
        }
        let mut expected_counts: BTreeMap<String, Value> = BTreeMap::new();
        for r in &rows {
            if let Some(st) = r.get("status").and_then(Value::as_str) {
                let cur = expected_counts
                    .get(st)
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                expected_counts.insert(st.to_string(), Value::Int(cur + 1));
            }
        }
        let expected_obj = Value::Obj(expected_counts.into_iter().collect());
        if value.get("counts") != Some(&expected_obj) {
            errors.push(format!("{cat}: status counts differ from objects"));
        }
        if let Some(&(_, expected_consumer)) = LOAD_CONSUMERS.iter().find(|&&(c, _)| c == cat) {
            let loads: Vec<&&Value> = rows
                .iter()
                .filter(|r| {
                    r.get("name").and_then(Value::as_str) == Some("texture_load_candidates")
                })
                .collect();
            if loads.len() != 1
                || loads[0].get("consumer").and_then(Value::as_str) != Some(expected_consumer)
            {
                errors.push(format!(
                    "{cat}: required texture load candidates missing or invalid"
                ));
            }
        }
    }
    if receipt.get("errors").and_then(Value::as_arr).is_none() {
        errors.push("attachment errors must be a list".to_string());
    }
    for row in objects {
        let cat = row.get("category").and_then(Value::as_str);
        let rst = row.get("status").and_then(Value::as_str);
        if row.as_obj().is_none()
            || !cat.is_some_and(|c| REQUIRED_CATEGORIES.contains(&c))
            || !matches!(rst, Some("pass" | "offender" | "unmeasured"))
        {
            errors.push("invalid attachment object".to_string());
            continue;
        }
        let ev = row.get("evidence").and_then(Value::as_str);
        let reb = row.get("residual_excess_bound_m");
        match rst.unwrap() {
            "unmeasured" => {
                if ev != Some("different_shape_or_motion_requires_measurement")
                    || !matches!(reb, None | Some(Value::Null))
                {
                    errors.push("unmeasured attachment claims a bound".to_string());
                }
            }
            "offender" => {
                if cat != Some("water") || ev != Some("water_vertex_above_reference_plane_residual")
                {
                    errors.push("unsupported measured attachment offender".to_string());
                }
            }
            _ => {
                if ev == Some("exact_shape_and_motion") {
                    let same_sha = row.get("reference_sha256") == row.get("source_sha256");
                    let zero_bound = reb.and_then(Value::as_f64) == Some(0.0);
                    if !same_sha || !zero_bound {
                        errors.push("attachment identity proof inconsistent".to_string());
                    }
                } else if ev != Some("enumerated_for_placed_surface_gate") {
                    errors.push("attachment evidence missing or unsupported".to_string());
                }
            }
        }
    }
    errors
}

#[derive(Serialize)]
struct AttachmentSummary<'a> {
    map: &'a str,
    status: &'a str,
    categories: &'a Value,
    errors: &'a [String],
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let parsed = match parse_align_map_args(
        &args,
        "usage: cargo xtask alignment attachments --reference DIR --case DIR --map MAP --out FILE",
        true,
    ) {
        Ok(Some(p)) => p,
        Ok(None) => return Ok(0),
        Err(e) => return util::usage(e.to_string()),
    };
    let out_path = parsed.out.unwrap();
    let result = attachment_map_typed(&parsed.reference, &parsed.case, &parsed.map);
    if let Some(p) = out_path.parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p)?;
        }
    }
    fs::write(
        &out_path,
        format!("{}\n", json::to_string(&result, Style::indent(2))?),
    )?;
    let summary = AttachmentSummary {
        map: &parsed.map,
        status: &result.status,
        categories: &result.categories,
        errors: &result.errors,
    };
    println!("{}", json::to_string(&summary, Style::line())?);
    let ok = attachment_problems_val(&to_value(&result)).is_empty()
        && result.status == "pass"
        && result.complete;
    Ok(i32::from(!ok))
}

pub(crate) fn scalar_str_val(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => format!("{f}"),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Null => "None".to_string(),
        _ => String::new(),
    }
}

fn glob_match_seg(pat: &str, name: &str) -> bool {
    if pat == "*" {
        return true;
    }
    if let Some(suffix) = pat.strip_prefix('*') {
        return name.ends_with(suffix);
    }
    if let Some(prefix) = pat.strip_suffix('*') {
        return name.starts_with(prefix);
    }
    if let Some((pre, suf)) = pat.split_once('*') {
        return name.len() >= pre.len() + suf.len() && name.starts_with(pre) && name.ends_with(suf);
    }
    pat == name
}

pub(crate) fn glob_files(root: &std::path::Path, pattern: &str) -> Result<Vec<PathBuf>> {
    let segs: Vec<&str> = pattern.split('/').collect();
    let mut current = vec![root.to_path_buf()];
    for (idx, seg) in segs.iter().enumerate() {
        let last = idx + 1 == segs.len();
        let mut next = Vec::new();
        for dir in current {
            if !seg.contains('*') {
                let cand = dir.join(seg);
                if (last && cand.exists()) || (!last && cand.is_dir()) {
                    next.push(cand);
                }
            } else if dir.is_dir() {
                for entry in fs::read_dir(&dir)? {
                    let p = entry?.path();
                    let ok_type = if last { true } else { p.is_dir() };
                    if ok_type
                        && p.file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|n| glob_match_seg(seg, n))
                    {
                        next.push(p);
                    }
                }
            }
        }
        current = next;
    }
    current.sort();
    Ok(current)
}

pub(crate) fn make_row_typed(
    category: &str,
    name: &str,
    reference: Option<&str>,
    source: Option<&str>,
) -> AttachRow {
    let equal = reference == source;
    AttachRow {
        category: category.to_string(),
        name: name.to_string(),
        status: if equal { "pass" } else { "unmeasured" }.to_string(),
        evidence: if equal {
            "exact_shape_and_motion"
        } else {
            "different_shape_or_motion_requires_measurement"
        }
        .to_string(),
        reference_sha256: reference.map(str::to_string),
        source_sha256: source.map(str::to_string),
        residual_excess_bound_m: equal.then_some(0.0),
        consumer: None,
        reference_missing: None,
        source_missing: None,
        reference_lookup: None,
        source_lookup: None,
        reference_plane_residual_m: None,
        source_plane_residual_m: None,
    }
}
