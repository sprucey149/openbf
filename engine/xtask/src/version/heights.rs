//! Compare decoded terrain height samples from two Battlefront installs or discs
//! (ported from scripts/version_heights.py).
//!
//!     cargo xtask version heights compare LEFT RIGHT --out heights.json

use super::census;
use super::geometry::{
    self, compare_height_rows, index_terrain, key_to_value, CountOrNm, GeomKey,
    HeightSampleCompare, NumVal, TerrainRow,
};
use crate::json::num::fsum_unguarded;
use crate::json::{self, Style, Value};
use crate::util::{usage, Args};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainFileEntry {
    pub name: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightsSource {
    pub game: String,
    pub platform: String,
    pub skipped_non_ucfb: Vec<String>,
    pub terrain_files: Vec<TerrainFileEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FloatOrNm {
    Float(f64),
    Nm(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightsSummary {
    pub changed: i64,
    pub compared: i64,
    pub left_only_samples_on_shared_terrains: i64,
    pub max_abs_metres: NumVal,
    pub right_only_samples_on_shared_terrains: i64,
    pub rms_metres: FloatOrNm,
    pub unmeasured_terrain_pairs: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OnlyTerrain {
    pub identity: Value,
    pub samples: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightsDoc {
    pub left: HeightsSource,
    pub left_only_terrains: Vec<OnlyTerrain>,
    pub right: HeightsSource,
    pub right_only_terrains: Vec<OnlyTerrain>,
    pub schema: i64,
    pub summary: HeightsSummary,
    pub terrains: Vec<HeightSampleCompare>,
}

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

pub fn read_source(path: &Path) -> Result<(HeightsSource, Vec<TerrainRow>)> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    let mut platforms: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut games: BTreeSet<&'static str> = BTreeSet::new();
    let mut skipped = Vec::new();

    for (file, buf) in census::input_files(path, None)? {
        if !buf.starts_with(b"ucfb") {
            skipped.push(file);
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
                let scope: Vec<i64> = res.scope.iter().map(|&s| i64::from(s)).collect();
                for mut row in geometry::parse_terrain(res.payload, true)? {
                    row.file = Some(file.clone());
                    row.scope = Some(scope.clone());
                    rows.push(row);
                }
            }
        }
        if has_terrain {
            files.push(TerrainFileEntry {
                name: file,
                sha256: geometry::fingerprint(&buf),
            });
        }
    }

    if games.len() != 1 || platforms.len() != 1 || rows.is_empty() {
        bail!("unknown/mixed source or no terrain records");
    }
    let game = (*games.iter().next().unwrap()).to_owned();
    let platform = (*platforms.keys().next().unwrap()).to_owned();
    Ok((
        HeightsSource {
            game,
            platform,
            skipped_non_ucfb: skipped,
            terrain_files: files,
        },
        rows,
    ))
}

/// Totals over the per-terrain rows.
fn summarize(rows: &[HeightSampleCompare]) -> HeightsSummary {
    let mut count: i64 = 0;
    let mut changed: i64 = 0;
    // Python max() keeps the first of equal values, so an int 0 can win over 0.0.
    let mut max_abs: Option<NumVal> = None;
    let mut sum_sq_terms: Vec<f64> = Vec::new();
    let mut left_only_samples: i64 = 0;
    let mut right_only_samples: i64 = 0;
    let mut unmeasured: i64 = 0;

    for row in rows {
        let CountOrNm::Count(comp) = row.compared else {
            unmeasured += 1;
            continue;
        };
        count += comp;
        if let CountOrNm::Count(ch) = row.changed {
            changed += ch;
        }
        let row_max = row.max_abs_metres.unwrap_or(NumVal::Int(0));
        let bigger = match max_abs {
            Some(cur) => row_max.as_f64() > cur.as_f64(),
            None => true,
        };
        if bigger {
            max_abs = Some(row_max);
        }
        let rms = row.rms_metres.map_or(0.0, NumVal::as_f64);
        sum_sq_terms.push(rms * rms * (comp as f64));
        left_only_samples += row.left_only.unwrap_or(0);
        right_only_samples += row.right_only.unwrap_or(0);
    }

    HeightsSummary {
        changed,
        compared: count,
        left_only_samples_on_shared_terrains: left_only_samples,
        max_abs_metres: max_abs.unwrap_or(NumVal::Int(0)),
        right_only_samples_on_shared_terrains: right_only_samples,
        rms_metres: if count > 0 {
            FloatOrNm::Float((fsum_unguarded(sum_sq_terms) / (count as f64)).sqrt())
        } else {
            FloatOrNm::Nm("NM".into())
        },
        unmeasured_terrain_pairs: unmeasured,
    }
}

pub fn compare(left_source: &Path, right_source: &Path) -> Result<HeightsDoc> {
    let (a_source, a) = read_source(left_source)?;
    let (b_source, b) = read_source(right_source)?;
    if a_source.game != b_source.game {
        bail!("compare editions of the same game");
    }
    let rows = compare_height_rows(&a, &b);
    let ai = index_terrain(&a);
    let bi = index_terrain(&b);
    let summary = summarize(&rows);

    let a_keys: BTreeSet<&GeomKey> = ai.keys().collect();
    let b_keys: BTreeSet<&GeomKey> = bi.keys().collect();
    let left_only_terrains = a_keys
        .difference(&b_keys)
        .map(|k| OnlyTerrain {
            identity: key_to_value(k),
            samples: ai[*k].samples.unwrap_or(0),
        })
        .collect();
    let right_only_terrains = b_keys
        .difference(&a_keys)
        .map(|k| OnlyTerrain {
            identity: key_to_value(k),
            samples: bi[*k].samples.unwrap_or(0),
        })
        .collect();

    Ok(HeightsDoc {
        left: a_source,
        left_only_terrains,
        right: b_source,
        right_only_terrains,
        schema: 1,
        summary,
        terrains: rows,
    })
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
    let mut text = json::to_string(&result, Style::indent(2).sorted())?;
    text.push('\n');
    std::fs::write(&out, text)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_rms_with_inf_row_is_nan_like_old_sum() {
        let row = HeightSampleCompare {
            above_10cm: None,
            above_1cm: None,
            above_1m: None,
            above_1mm: None,
            changed: CountOrNm::Count(1),
            compared: CountOrNm::Count(1),
            identity: Value::Null,
            left_grid_size: None,
            left_only: None,
            max_abs_metres: None,
            mean_abs_metres: None,
            reason: None,
            right_grid_size: None,
            right_only: None,
            rms_metres: Some(NumVal::Float(f64::INFINITY)),
        };
        // Plain sum gives inf here; the old compensated sum gave NaN.
        match summarize(&[row]).rms_metres {
            FloatOrNm::Float(v) => assert!(v.is_nan(), "rms {v}"),
            other => panic!("rms {other:?}"),
        }
    }
}
