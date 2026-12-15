//! Reader for engine/xtask/data/alignment_known.toml (replaces scripts/alignment_known.py).

use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::fs;
use std::path::Path;

fn parse_toml_val(raw: &str) -> Result<PyJson> {
    let s = raw.trim();
    if s == "true" {
        return Ok(PyJson::Bool(true));
    }
    if s == "false" {
        return Ok(PyJson::Bool(false));
    }
    if s == "\"none\"" {
        return Ok(PyJson::Null); // TOML has no null; see the data file header.
    }
    if s.starts_with('"') {
        return PyJson::parse(s);
    }
    if s.starts_with('[') && s.ends_with(']') {
        let inner = s[1..s.len() - 1].trim();
        if inner.is_empty() {
            return Ok(PyJson::Arr(Vec::new()));
        }
        let mut items = Vec::new();
        for part in split_top_level(inner, ',') {
            items.push(parse_toml_val(part)?);
        }
        return Ok(PyJson::Arr(items));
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
        return Ok(PyJson::ObjOrd(map));
    }
    if let Ok(i) = s.parse::<i64>() {
        return Ok(PyJson::Int(i));
    }
    if let Ok(f) = s.parse::<f64>() {
        return Ok(PyJson::Float(f));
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

pub fn load_known(path: &Path) -> Result<Vec<PyJson>> {
    let text = fs::read_to_string(path)?;
    // Rows keep file order, as the Python dict literals did.
    let mut rows: Vec<Vec<(String, PyJson)>> = Vec::new();
    let mut current: Option<Vec<(String, PyJson)>> = None;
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
    Ok(rows.into_iter().map(PyJson::ObjOrd).collect())
}

pub fn default_known_path() -> std::path::PathBuf {
    crate::util::repo_root().join("engine/xtask/data/alignment_known.toml")
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let as_json = args.iter().any(|a| a == "--json");
    let rows = load_known(&default_known_path())?;
    if as_json {
        let out = PyJson::Arr(rows).dumps_sorted_indent2()?;
        println!("{out}");
    } else {
        println!("{} open alignment candidate entries", rows.len());
    }
    Ok(0)
}
