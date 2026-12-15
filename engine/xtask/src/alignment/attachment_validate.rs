//! Attachment receipt validator and CLI runner (split from attachment_check.rs).

use crate::alignment::attachment_check::{
    attachment_map, LOAD_CONSUMERS, METHOD, REQUIRED_CATEGORIES,
};
use crate::alignment::fingerprint::obj_entries;
use crate::util;
use crate::version::py_json::PyJson;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

fn is_dict(v: &PyJson) -> bool {
    matches!(v, PyJson::Obj(_) | PyJson::ObjOrd(_))
}

pub fn attachment_problems(receipt: &PyJson) -> Vec<String> {
    if !is_dict(receipt) {
        return vec!["attachment receipt missing or not an object".to_string()];
    }
    let mut errors = Vec::new();
    if receipt.get("method").and_then(|v| v.as_str()) != Some(METHOD) {
        errors.push("attachment method missing or unsupported".to_string());
    }
    let status = receipt.get("status").and_then(|v| v.as_str());
    if !matches!(receipt.get("complete"), Some(PyJson::Bool(_)))
        || !matches!(status, Some("pass" | "offender" | "unmeasured"))
    {
        errors.push("attachment completeness or status invalid".to_string());
    }
    let categories = receipt.get("categories");
    let objects = receipt.get("objects");
    if !categories.is_some_and(is_dict) || !objects.is_some_and(|v| v.as_arr().is_some()) {
        errors.push("invalid attachment categories or objects".to_string());
        return errors;
    }
    let categories = categories.unwrap();
    let objects = objects.unwrap().as_arr().unwrap();
    let cat_keys: BTreeSet<&str> = obj_entries(categories)
        .unwrap_or_default()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    let req_keys: BTreeSet<&str> = REQUIRED_CATEGORIES.iter().copied().collect();
    if cat_keys != req_keys {
        errors.push("attachment categories incomplete or unknown".to_string());
    }
    for &cat in REQUIRED_CATEGORIES {
        let rows: Vec<&PyJson> = objects
            .iter()
            .filter(|r| is_dict(r) && r.get("category").and_then(|v| v.as_str()) == Some(cat))
            .collect();
        let value = categories.get(cat).unwrap_or(&PyJson::Null);
        let vst = value.get("status").and_then(|v| v.as_str());
        let vitems = value.get("items").and_then(|v| v.as_i64());
        if !matches!(vst, Some("pass" | "offender" | "unmeasured"))
            || vitems != Some(rows.len() as i64)
        {
            errors.push(format!("{cat}: incomplete or inconsistent inventory"));
        }
        let mut expected_counts: BTreeMap<String, PyJson> = BTreeMap::new();
        for r in &rows {
            if let Some(st) = r.get("status").and_then(|v| v.as_str()) {
                let cur = expected_counts
                    .get(st)
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                expected_counts.insert(st.to_string(), PyJson::Int(cur + 1));
            }
        }
        if value.get("counts") != Some(&PyJson::Obj(expected_counts)) {
            errors.push(format!("{cat}: status counts differ from objects"));
        }
        if let Some(&(_, expected_consumer)) = LOAD_CONSUMERS.iter().find(|&&(c, _)| c == cat) {
            let loads: Vec<&&PyJson> = rows
                .iter()
                .filter(|r| {
                    r.get("name").and_then(|v| v.as_str()) == Some("texture_load_candidates")
                })
                .collect();
            if loads.len() != 1
                || loads[0].get("consumer").and_then(|v| v.as_str()) != Some(expected_consumer)
            {
                errors.push(format!(
                    "{cat}: required texture load candidates missing or invalid"
                ));
            }
        }
    }
    if receipt.get("errors").and_then(|v| v.as_arr()).is_none() {
        errors.push("attachment errors must be a list".to_string());
    }
    for row in objects {
        let cat = row.get("category").and_then(|v| v.as_str());
        let rst = row.get("status").and_then(|v| v.as_str());
        if !is_dict(row)
            || !cat.is_some_and(|c| REQUIRED_CATEGORIES.contains(&c))
            || !matches!(rst, Some("pass" | "offender" | "unmeasured"))
        {
            errors.push("invalid attachment object".to_string());
            continue;
        }
        let ev = row.get("evidence").and_then(|v| v.as_str());
        let reb = row.get("residual_excess_bound_m");
        match rst.unwrap() {
            "unmeasured" => {
                if ev != Some("different_shape_or_motion_requires_measurement")
                    || !matches!(reb, None | Some(PyJson::Null))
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
                    let zero_bound = reb.and_then(|v| v.as_f64()) == Some(0.0);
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

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut reference: Option<PathBuf> = None;
    let mut case: Option<PathBuf> = None;
    let mut map: Option<String> = None;
    let mut out: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask alignment attachments --reference DIR --case DIR --map MAP --out FILE"
                );
                return Ok(0);
            }
            "--reference" if i + 1 < args.len() => {
                reference = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--case" if i + 1 < args.len() => {
                case = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--map" if i + 1 < args.len() => {
                map = Some(args[i + 1].clone());
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return util::usage(format!("unknown argument {other}")),
        }
    }
    let (Some(r), Some(c), Some(m), Some(out_path)) = (reference, case, map, out) else {
        return util::usage("--reference, --case, --map, and --out are required");
    };
    let result = attachment_map(&r, &c, &m);
    if let Some(p) = out_path.parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p)?;
        }
    }
    fs::write(&out_path, format!("{}\n", result.dumps_indent(2)?))?;
    let summary = PyJson::obj_ord([
        ("map", PyJson::Str(m)),
        (
            "status",
            result.get("status").cloned().unwrap_or(PyJson::Null),
        ),
        (
            "categories",
            result.get("categories").cloned().unwrap_or(PyJson::Null),
        ),
        (
            "errors",
            result.get("errors").cloned().unwrap_or(PyJson::Null),
        ),
    ]);
    println!("{}", summary.dumps_default()?);
    let ok = attachment_problems(&result).is_empty()
        && result.get("status").and_then(|v| v.as_str()) == Some("pass")
        && result.get("complete").and_then(|v| v.as_bool()) == Some(true);
    Ok(i32::from(!ok))
}

pub(crate) fn py_str(v: &PyJson) -> String {
    match v {
        PyJson::Str(s) => s.clone(),
        PyJson::Int(i) => i.to_string(),
        PyJson::Float(f) => format!("{f}"),
        PyJson::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        PyJson::Null => "None".to_string(),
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

pub(crate) fn make_row(
    category: &str,
    name: &str,
    reference: Option<&str>,
    source: Option<&str>,
) -> PyJson {
    let equal = reference == source;
    PyJson::obj_ord([
        ("category", PyJson::Str(category.to_string())),
        ("name", PyJson::Str(name.to_string())),
        (
            "status",
            PyJson::Str(if equal { "pass" } else { "unmeasured" }.to_string()),
        ),
        (
            "evidence",
            PyJson::Str(
                if equal {
                    "exact_shape_and_motion"
                } else {
                    "different_shape_or_motion_requires_measurement"
                }
                .to_string(),
            ),
        ),
        (
            "reference_sha256",
            reference.map_or(PyJson::Null, |s| PyJson::Str(s.to_string())),
        ),
        (
            "source_sha256",
            source.map_or(PyJson::Null, |s| PyJson::Str(s.to_string())),
        ),
        (
            "residual_excess_bound_m",
            if equal {
                PyJson::Float(0.0)
            } else {
                PyJson::Null
            },
        ),
    ])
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
