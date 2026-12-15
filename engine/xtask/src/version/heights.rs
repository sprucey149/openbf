//! Compare decoded terrain height samples from two Battlefront installs or discs
//! (ported from scripts/version_heights.py).
//!
//!     cargo xtask version heights compare LEFT RIGHT --out heights.json

use super::census;
use super::geometry::{self, compare_height_samples, indexed_rows, key_to_json, py_sum, GeomKey};
use super::py_json::PyJson;
use crate::util::{usage, Args};
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn lua_version(body: &[u8]) -> Option<&'static str> {
    if body.len() >= 5 && &body[..4] == b"\x1bLua" {
        match body[4] {
            0x40 => Some("bf1"),
            0x50 => Some("bf2"),
            _ => None,
        }
    } else {
        None
    }
}

pub fn read_source(path: &Path) -> Result<(PyJson, Vec<PyJson>)> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    let mut platforms: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut games: BTreeSet<&'static str> = BTreeSet::new();
    let mut skipped = Vec::new();

    for (file, buf) in census::input_files(path, None)? {
        if !buf.starts_with(b"ucfb") {
            skipped.push(PyJson::Str(file));
            continue;
        }
        let mut has_terrain = false;
        for res in census::walk_resources(&buf)? {
            if &res.tag == b"tex_" {
                let mut has_fmt = false;
                let mut has_body = false;
                let mut info_len = 0usize;
                for (t, p) in geometry::chunks(res.payload, false)? {
                    if &t == b"FMT_" {
                        has_fmt = true;
                    } else if &t == b"BODY" {
                        has_body = true;
                    } else if &t == b"INFO" {
                        info_len = p.len();
                    }
                }
                let platform = if has_fmt {
                    "pc"
                } else if has_body && info_len == 20 {
                    "xbox"
                } else {
                    "ps2"
                };
                *platforms.entry(platform).or_insert(0) += 1;
            } else if &res.tag == b"scr_" && file == "mission.lvl" {
                let body = geometry::child(res.payload, b"BODY")?.unwrap_or(b"");
                if let Some(g) = lua_version(body) {
                    games.insert(g);
                }
            } else if &res.tag == b"tern" {
                has_terrain = true;
                let scope_json = PyJson::Arr(
                    res.scope
                        .iter()
                        .map(|&s| PyJson::Int(i64::from(s)))
                        .collect(),
                );
                for mut row in geometry::terrain(res.payload, true)? {
                    row.insert("file".into(), PyJson::Str(file.clone()));
                    row.insert("scope".into(), scope_json.clone());
                    rows.push(PyJson::Obj(row));
                }
            }
        }
        if has_terrain {
            files.push(PyJson::obj([
                ("name", PyJson::Str(file)),
                ("sha256", PyJson::Str(geometry::fingerprint(&buf))),
            ]));
        }
    }

    if games.len() != 1 || platforms.len() != 1 || rows.is_empty() {
        bail!("unknown/mixed source or no terrain records");
    }
    let game = *games.iter().next().unwrap();
    let platform = *platforms.keys().next().unwrap();
    let source = PyJson::obj([
        ("game", PyJson::Str(game.to_owned())),
        ("platform", PyJson::Str(platform.to_owned())),
        ("terrain_files", PyJson::Arr(files)),
        ("skipped_non_ucfb", PyJson::Arr(skipped)),
    ]);
    Ok((source, rows))
}

pub fn compare(left_source: &Path, right_source: &Path) -> Result<PyJson> {
    let (a_source, a) = read_source(left_source)?;
    let (b_source, b) = read_source(right_source)?;
    if a_source.get("game") != b_source.get("game") {
        bail!("compare editions of the same game");
    }
    let rows = compare_height_samples(&a, &b);
    let ai = indexed_rows(&a, "terrain");
    let bi = indexed_rows(&b, "terrain");

    let mut count: i64 = 0;
    let mut changed: i64 = 0;
    // Python max() keeps the first of equal values, so an int 0 can win over 0.0.
    let mut max_abs: Option<PyJson> = None;
    let mut sum_sq_terms: Vec<f64> = Vec::new();
    let mut left_only_samples: i64 = 0;
    let mut right_only_samples: i64 = 0;
    let mut unmeasured: i64 = 0;

    for row in &rows {
        let Some(comp) = row.get("compared").and_then(PyJson::as_i64) else {
            unmeasured += 1;
            continue;
        };
        count += comp;
        changed += row.get("changed").and_then(PyJson::as_i64).unwrap_or(0);
        let row_max = row.get("max_abs_metres").cloned().unwrap_or(PyJson::Int(0));
        let bigger = match &max_abs {
            Some(cur) => row_max.as_f64().unwrap_or(0.0) > cur.as_f64().unwrap_or(0.0),
            None => true,
        };
        if bigger {
            max_abs = Some(row_max);
        }
        let rms = row
            .get("rms_metres")
            .and_then(PyJson::as_f64)
            .unwrap_or(0.0);
        sum_sq_terms.push(rms * rms * (comp as f64));
        left_only_samples += row.get("left_only").and_then(PyJson::as_i64).unwrap_or(0);
        right_only_samples += row.get("right_only").and_then(PyJson::as_i64).unwrap_or(0);
    }

    let max_abs_json = max_abs.unwrap_or(PyJson::Int(0));
    let rms_json = if count > 0 {
        PyJson::Float((py_sum(sum_sq_terms) / (count as f64)).sqrt())
    } else {
        PyJson::Str("NM".into())
    };

    let summary = PyJson::obj([
        ("compared", PyJson::Int(count)),
        ("changed", PyJson::Int(changed)),
        ("max_abs_metres", max_abs_json),
        ("rms_metres", rms_json),
        (
            "left_only_samples_on_shared_terrains",
            PyJson::Int(left_only_samples),
        ),
        (
            "right_only_samples_on_shared_terrains",
            PyJson::Int(right_only_samples),
        ),
        ("unmeasured_terrain_pairs", PyJson::Int(unmeasured)),
    ]);

    let a_keys: BTreeSet<&GeomKey> = ai.keys().collect();
    let b_keys: BTreeSet<&GeomKey> = bi.keys().collect();
    let left_only_terrains: Vec<PyJson> = a_keys
        .difference(&b_keys)
        .map(|k| {
            let samples = ai[*k].get("samples").and_then(PyJson::as_i64).unwrap_or(0);
            PyJson::obj([
                ("identity", key_to_json(k)),
                ("samples", PyJson::Int(samples)),
            ])
        })
        .collect();
    let right_only_terrains: Vec<PyJson> = b_keys
        .difference(&a_keys)
        .map(|k| {
            let samples = bi[*k].get("samples").and_then(PyJson::as_i64).unwrap_or(0);
            PyJson::obj([
                ("identity", key_to_json(k)),
                ("samples", PyJson::Int(samples)),
            ])
        })
        .collect();

    Ok(PyJson::obj([
        ("schema", PyJson::Int(1)),
        ("left", a_source),
        ("right", b_source),
        ("summary", summary),
        ("terrains", PyJson::Arr(rows)),
        ("left_only_terrains", PyJson::Arr(left_only_terrains)),
        ("right_only_terrains", PyJson::Arr(right_only_terrains)),
    ]))
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("usage: cargo xtask version heights compare LEFT RIGHT --out OUT");
        return Ok(0);
    }
    let sub = args.remove(0);
    if sub != "compare" {
        return usage(format!("unknown heights command {sub} (expected compare)"));
    }
    let mut p = Args::new(args);
    if p.flag("-h") || p.flag("--help") {
        println!("usage: cargo xtask version heights compare LEFT RIGHT --out OUT");
        return Ok(0);
    }
    let Some(out) = p.value("--out")?.map(PathBuf::from) else {
        return usage("usage: cargo xtask version heights compare LEFT RIGHT --out OUT");
    };
    let pos = p.positional(2, "LEFT RIGHT")?;
    let left = PathBuf::from(&pos[0]);
    let right = PathBuf::from(&pos[1]);
    let result = compare(&left, &right)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut text = result.dumps_sorted_indent2()?;
    text.push('\n');
    std::fs::write(&out, text)?;
    Ok(0)
}
