//! Reader for engine/xtask/data/alignment_known.toml (replaces scripts/alignment_known.py).

use crate::json::{self, Style, Value};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KnownLocation {
    Point(Vec<f64>),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_extra_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_extra_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic_margin_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_scene_extra_m: Option<f64>,
    pub geometry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<KnownLocation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location_space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lowd_after_extra_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lowd_before_extra_m: Option<f64>,
    pub map: String,
    // TOML has no null: absent -> None (omitted), "none" -> Some(None) (null), float -> Some(Some(f)).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prior_extra_m: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_ps2_art_difference_m: Option<f64>,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_ridge_after_extra_m: Option<BTreeMap<String, f64>>,
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water_level_m: Option<f64>,
    // Preserves TOML file key order for probe.rs known_candidates output.
    #[serde(skip)]
    pub file_order_entries: Vec<(String, Value)>,
}

fn parse_toml_val(raw: &str) -> Result<Value> {
    let s = raw.trim();
    if s == "true" {
        return Ok(Value::Bool(true));
    }
    if s == "false" {
        return Ok(Value::Bool(false));
    }
    if s == "\"none\"" {
        return Ok(Value::Null); // TOML has no null; see the data file header.
    }
    if s.starts_with('"') {
        return Value::parse(s);
    }
    if s.starts_with('[') && s.ends_with(']') {
        let inner = s[1..s.len() - 1].trim();
        if inner.is_empty() {
            return Ok(Value::Arr(Vec::new()));
        }
        let mut items = Vec::new();
        for part in split_top_level(inner, ',') {
            items.push(parse_toml_val(part)?);
        }
        return Ok(Value::Arr(items));
    }
    if s.starts_with('{') && s.ends_with('}') {
        let inner = s[1..s.len() - 1].trim();
        let mut map = Vec::new();
        if !inner.is_empty() {
            for part in split_top_level(inner, ',') {
                let Some((k, v)) = part.split_once('=') else {
                    bail!("invalid inline table entry: {part}");
                };
                map.push((k.trim().to_string(), parse_toml_val(v)?));
            }
        }
        return Ok(Value::Obj(map));
    }
    if let Ok(i) = s.parse::<i64>() {
        return Ok(Value::Int(i));
    }
    if let Ok(f) = s.parse::<f64>() {
        return Ok(Value::Float(f));
    }
    bail!("unsupported TOML value: {s}");
}

fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escape = false;
    for (idx, ch) in s.char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            c if c == sep && depth == 0 => {
                out.push(s[start..idx].trim());
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

pub fn load_known_rows(path: &Path) -> Result<Vec<KnownRow>> {
    let text = fs::read_to_string(path)?;
    let mut rows: Vec<Vec<(String, Value)>> = Vec::new();
    let mut current: Option<Vec<(String, Value)>> = None;
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[known]]" {
            if let Some(prev) = current.take() {
                rows.push(prev);
            }
            current = Some(Vec::new());
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            bail!(
                "{}:{}: invalid TOML line: {line}",
                path.display(),
                lineno + 1
            );
        };
        let Some(ref mut map) = current else {
            bail!("{}:{}: key before [[known]]", path.display(), lineno + 1);
        };
        let key = k.trim().to_string();
        if map.iter().any(|(name, _)| *name == key) {
            bail!("{}:{}: duplicate key {key}", path.display(), lineno + 1);
        }
        map.push((key, parse_toml_val(v)?));
    }
    if let Some(prev) = current {
        rows.push(prev);
    }
    let mut out = Vec::with_capacity(rows.len());
    for entries in rows {
        let has_prior_null = entries
            .iter()
            .any(|(k, v)| k == "prior_extra_m" && matches!(v, Value::Null));
        let mut row: KnownRow = json::from_value(Value::Obj(entries.clone()))?;
        if has_prior_null {
            row.prior_extra_m = Some(None);
        }
        row.file_order_entries = entries;
        out.push(row);
    }
    Ok(out)
}

pub fn default_known_path() -> std::path::PathBuf {
    crate::util::repo_root().join("engine/xtask/data/alignment_known.toml")
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let as_json = args.iter().any(|a| a == "--json");
    let rows = load_known_rows(&default_known_path())?;
    if as_json {
        let out = json::to_string(&rows, Style::indent(2).sorted())?;
        println!("{out}");
    } else {
        println!("{} open alignment candidate entries", rows.len());
    }
    Ok(0)
}
