//! Generated markdown table blocks for analysis/version-diff.md
//! (split from version/report.rs).

use super::{py_str, PAIRS, PROPERTY_NAMES};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

// ---- doc table generation ----

fn fmt_commas(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if neg {
        out.push('-');
    }
    out.chars().rev().collect()
}

/// Format a number matching Python f"{value:g}" (6 significant digits).
pub fn py_fmt_g(value: f64) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let neg = value < 0.0;
    let abs = value.abs();
    let exp_str = format!("{abs:.5e}");
    let (mant, exp_part) = exp_str.split_once('e').unwrap();
    let exp: i32 = exp_part.parse().unwrap();
    let sign = if neg { "-" } else { "" };
    if (-4..6).contains(&exp) {
        let digits: String = mant.chars().filter(|&c| c != '.').collect();
        let trimmed = digits.trim_end_matches('0');
        let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
        let k = trimmed.len() as i32;
        if exp + 1 >= k {
            let mut s = format!("{sign}{trimmed}");
            for _ in 0..(exp + 1 - k) {
                s.push('0');
            }
            s
        } else if exp >= 0 {
            let split = (exp + 1) as usize;
            format!("{sign}{}.{}", &trimmed[..split], &trimmed[split..])
        } else {
            let zeros = (-exp - 1) as usize;
            let mut s = format!("{sign}0.");
            for _ in 0..zeros {
                s.push('0');
            }
            s.push_str(trimmed);
            s
        }
    } else {
        let m_trim = mant.trim_end_matches('0').trim_end_matches('.');
        if exp < 0 {
            format!("{sign}{m_trim}e-{:02}", -exp)
        } else {
            format!("{sign}{m_trim}e+{exp:02}")
        }
    }
}

fn fmt_json_g(v: &PyJson) -> String {
    match v {
        PyJson::Arr(items) => items.iter().map(fmt_json_g).collect::<Vec<_>>().join(","),
        PyJson::Int(n) => py_fmt_g(*n as f64),
        PyJson::Float(f) => py_fmt_g(*f),
        _ => "0".into(),
    }
}

fn ratio(row: &PyJson) -> String {
    let ch = row.get("changed").and_then(PyJson::as_i64).unwrap_or(0);
    let co = row.get("compared").and_then(PyJson::as_i64).unwrap_or(0);
    format!("{} / {}", fmt_commas(ch), fmt_commas(co))
}

fn sky_table(m: &PyJson) -> Vec<String> {
    let cell = |row: &PyJson| -> String {
        let info = row.get("sky_info");
        let low = row.get("low_res_terrain");
        let mut out = Vec::new();
        for (key, label) in [
            ("near_scene_range", "N"),
            ("far_scene_range", "F"),
            ("fog_range", "fog"),
            ("fog_color", "RGB"),
        ] {
            if let Some(v) = info.and_then(|i| i.get(key)) {
                out.push(format!("{label} {}", fmt_json_g(v)));
            }
        }
        if let Some(low_obj) = low.and_then(PyJson::as_obj) {
            if !low_obj.is_empty() {
                let near = low_obj
                    .get("fog_near")
                    .and_then(PyJson::as_f64)
                    .unwrap_or(0.0);
                let far = low_obj
                    .get("fog_far")
                    .and_then(PyJson::as_f64)
                    .unwrap_or(0.0);
                out.push(format!("low {}..{}", py_fmt_g(near), py_fmt_g(far)));
            }
        }
        if out.is_empty() {
            "absent".into()
        } else {
            out.join("; ")
        }
    };

    let mut rows = vec![
        "| Game, map LVL | PS2 authored values | Xbox | PC |".into(),
        "|---|---|---|---|".into(),
    ];
    if let Some(sr) = m.get("sky_ranges").and_then(PyJson::as_obj) {
        for (game, group) in sr {
            let pool = group.get("pool").and_then(PyJson::as_arr).unwrap_or(&[]);
            for row in group.get("maps").and_then(PyJson::as_arr).unwrap_or(&[]) {
                let file = row.get("file").and_then(PyJson::as_str).unwrap_or("");
                let indexes = row.get("sources");
                let ps2_idx = indexes.and_then(|s| s.get("ps2")).and_then(PyJson::as_i64);
                let mut cells = Vec::new();
                for platform in ["ps2", "xbox", "pc"] {
                    match indexes
                        .and_then(|s| s.get(platform))
                        .and_then(PyJson::as_i64)
                    {
                        None => cells.push("absent".to_owned()),
                        Some(idx) if platform != "ps2" && Some(idx) == ps2_idx => {
                            cells.push("identical to PS2".to_owned());
                        }
                        Some(idx) => cells.push(cell(&pool[idx as usize])),
                    }
                }
                rows.push(format!(
                    "| {} `{file}` | {} |",
                    game.to_ascii_uppercase(),
                    cells.join(" | ")
                ));
            }
        }
    }
    rows
}

fn corpus_table(m: &PyJson) -> Vec<String> {
    let mut rows = vec![
        "| Corpus | UCFB LVLs | Class records | Mission records | Collision meshes | Skeletal clips | Candidate clip names |".into(),
        "|---|---:|---:|---:|---:|---:|---:|".into(),
    ];
    let sources = m.get("sources").unwrap();
    for key in [
        "bf1_ps2", "bf1_xbox", "bf1_pc", "bf2_ps2", "bf2_xbox", "bf2_pc",
    ] {
        let s = sources.get(key).unwrap();
        let errors = s.get("errors").and_then(PyJson::as_arr).map_or(0, |a| {
            a.iter()
                .filter(|e| e.get("error").and_then(PyJson::as_str) == Some("not_ucfb"))
                .count() as i64
        });
        let lvls = s.get("lvl_files").and_then(PyJson::as_i64).unwrap_or(0) - errors;
        let ents = s.get("entities").and_then(PyJson::as_i64).unwrap_or(0);
        let miss = s.get("missions").and_then(PyJson::as_i64).unwrap_or(0);
        let coll = s
            .get("geometry")
            .and_then(|g| g.get("collision"))
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        let anims = s
            .get("geometry")
            .and_then(|g| g.get("animations"))
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        let res = s
            .get("animation_names_resolved")
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        rows.push(format!(
            "| {} | {lvls} | {ents} | {miss} | {coll} | {anims} | {res} |",
            key.replace('_', " ").to_ascii_uppercase()
        ));
    }
    rows
}

fn counts_table(m: &PyJson, game: &str) -> Vec<String> {
    let pairs = [
        format!("{game}_ps2_vs_{game}_xbox"),
        format!("{game}_ps2_vs_{game}_pc"),
        format!("{game}_xbox_vs_{game}_pc"),
    ];
    let comps = m.get("comparisons").unwrap();
    let geom = |pair: &str, cat: &str, field: Option<&str>| -> String {
        let x = comps
            .get(pair)
            .unwrap()
            .get("geometry")
            .unwrap()
            .get(cat)
            .unwrap();
        match field {
            None => ratio(x),
            Some(f) => {
                let ch = x
                    .get("field_changes")
                    .and_then(|fc| fc.get(f))
                    .and_then(PyJson::as_i64)
                    .unwrap_or(0);
                let co = x.get("compared").and_then(PyJson::as_i64).unwrap_or(0);
                format!("{} / {}", fmt_commas(ch), fmt_commas(co))
            }
        }
    };
    let heights = |pair: &str| -> String {
        let h = m
            .get("height_samples")
            .unwrap()
            .get(pair)
            .unwrap()
            .get("summary")
            .unwrap();
        ratio(h)
    };
    let names = |pair: &str| -> String {
        let n = comps.get(pair).unwrap().get("content_name_sets").unwrap();
        let lo = n
            .get("left_only_count")
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        let ro = n
            .get("right_only_count")
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        let co = n.get("compared").and_then(PyJson::as_i64).unwrap_or(0);
        let only = lo + ro;
        format!("{} / {}", fmt_commas(only), fmt_commas(co + only))
    };
    let surfaces = |pair: &str, field: &str| -> String {
        let c = comps
            .get(pair)
            .unwrap()
            .get("geometry")
            .unwrap()
            .get("collision")
            .unwrap();
        let ch = c
            .get("surface_changes")
            .and_then(|s| s.get(field))
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        let co = c.get("compared").and_then(PyJson::as_i64).unwrap_or(0);
        format!("{} / {}", fmt_commas(ch), fmt_commas(co))
    };
    let root = |pair: &str| -> String {
        let a = comps
            .get(pair)
            .unwrap()
            .get("geometry")
            .unwrap()
            .get("animations")
            .unwrap();
        let ch = a
            .get("root_motion_changed")
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        let co = a
            .get("root_motion_compared")
            .and_then(PyJson::as_i64)
            .unwrap_or(0);
        format!("{} / {}", fmt_commas(ch), fmt_commas(co))
    };

    type CountSpec<'a> = (&'a str, Box<dyn Fn(&str) -> String + 'a>);
    let specs: Vec<CountSpec<'_>> = vec![
        (
            "Class records (all four kinds)",
            Box::new(|p| ratio(comps.get(p).unwrap().get("entities").unwrap())),
        ),
        (
            "Entity ODF records (`entc`)",
            Box::new(|p| {
                ratio(
                    comps
                        .get(p)
                        .unwrap()
                        .get("entity_kinds")
                        .unwrap()
                        .get("entc")
                        .unwrap(),
                )
            }),
        ),
        (
            "Weapon ODF records (`wpnc`)",
            Box::new(|p| {
                ratio(
                    comps
                        .get(p)
                        .unwrap()
                        .get("entity_kinds")
                        .unwrap()
                        .get("wpnc")
                        .unwrap(),
                )
            }),
        ),
        (
            "Ordnance ODF records (`ordc`)",
            Box::new(|p| {
                ratio(
                    comps
                        .get(p)
                        .unwrap()
                        .get("entity_kinds")
                        .unwrap()
                        .get("ordc")
                        .unwrap(),
                )
            }),
        ),
        (
            "Explosion ODF records (`expc`)",
            Box::new(|p| {
                ratio(
                    comps
                        .get(p)
                        .unwrap()
                        .get("entity_kinds")
                        .unwrap()
                        .get("expc")
                        .unwrap(),
                )
            }),
        ),
        (
            "Ordered property occurrence values",
            Box::new(|p| ratio(comps.get(p).unwrap().get("properties").unwrap())),
        ),
        (
            "Direct mission declaration values",
            Box::new(|p| ratio(comps.get(p).unwrap().get("mission_values").unwrap())),
        ),
        ("Effective mission execution", Box::new(|_| "NM".into())),
        (
            "Authored fog and sky ranges",
            Box::new(|p| ratio(comps.get(p).unwrap().get("skies").unwrap())),
        ),
        (
            "Collision mesh records",
            Box::new(|p| geom(p, "collision", None)),
        ),
        (
            "Collision meshes, same polygons in another order",
            Box::new(|p| surfaces(p, "order_only")),
        ),
        (
            "Collision meshes, same vertices, other polygons",
            Box::new(|p| surfaces(p, "same_vertices_other_polygons")),
        ),
        (
            "Collision meshes, different vertices",
            Box::new(|p| surfaces(p, "different_vertices")),
        ),
        (
            "Collision bounds",
            Box::new(|p| geom(p, "collision", Some("bounds"))),
        ),
        (
            "Collision primitives",
            Box::new(|p| geom(p, "primitives", None)),
        ),
        (
            "Path and planning resources",
            Box::new(|p| geom(p, "routes", None)),
        ),
        (
            "Terrain records (heights/cutters/grid)",
            Box::new(|p| geom(p, "terrain", None)),
        ),
        (
            "Terrain height fingerprints",
            Box::new(|p| geom(p, "terrain", Some("heights_sha256"))),
        ),
        (
            "Terrain cutter fingerprints",
            Box::new(|p| geom(p, "terrain", Some("cutters_sha256"))),
        ),
        (
            "Terrain height samples at shared coordinates",
            Box::new(heights),
        ),
        (
            "Placed objects (`inst`)",
            Box::new(|p| {
                ratio(
                    comps
                        .get(p)
                        .unwrap()
                        .get("geometry")
                        .unwrap()
                        .get("world")
                        .unwrap()
                        .get("by_kind")
                        .unwrap()
                        .get("inst")
                        .unwrap(),
                )
            }),
        ),
        ("All world records", Box::new(|p| geom(p, "world", None))),
        (
            "Skeletal clip directory/root records",
            Box::new(|p| geom(p, "animations", None)),
        ),
        (
            "Clip frame counts",
            Box::new(|p| geom(p, "animations", Some("frames"))),
        ),
        ("Gameplay root-motion trajectories", Box::new(root)),
        ("Corpus-only content names / union names", Box::new(names)),
    ];

    let mut rows = vec![
        "| Category | PS2\u{2013}Xbox | PS2\u{2013}PC | Xbox\u{2013}PC |".into(),
        "|---|---:|---:|---:|".into(),
    ];
    for (title, cell) in specs {
        let cells: Vec<String> = pairs
            .iter()
            .map(|p| {
                if comps.get(p).is_some() {
                    cell(p)
                } else {
                    "NM".into()
                }
            })
            .collect();
        rows.push(format!("| {title} | {} |", cells.join(" | ")));
    }
    rows
}

fn unmatched_table(m: &PyJson) -> Vec<String> {
    let i = |v: &PyJson, k: &str| v.get(k).and_then(PyJson::as_i64).unwrap_or(0);
    type UnmatchedSpec<'a> = (&'a str, Box<dyn Fn(&PyJson) -> String + 'a>);
    let specs: Vec<UnmatchedSpec<'_>> = vec![
        (
            "Classes L/R",
            Box::new(|v| {
                let e = v.get("entities").unwrap();
                format!("{}/{}", i(e, "left_only_count"), i(e, "right_only_count"))
            }),
        ),
        (
            "Properties L/R; NM",
            Box::new(|v| {
                let p = v.get("properties").unwrap();
                format!(
                    "{}/{}; {}",
                    i(p, "left_only"),
                    i(p, "right_only"),
                    i(p, "unmeasured")
                )
            }),
        ),
        (
            "Mission records L/R",
            Box::new(|v| {
                let x = v.get("missions").unwrap();
                format!("{}/{}", i(x, "left_only_count"), i(x, "right_only_count"))
            }),
        ),
        (
            "Mission declaration leaves L/R; NM subtrees",
            Box::new(|v| {
                let x = v.get("mission_values").unwrap();
                format!(
                    "{}/{}; {}",
                    i(x, "left_only"),
                    i(x, "right_only"),
                    i(x, "unmeasured")
                )
            }),
        ),
        (
            "Collision meshes L/R",
            Box::new(|v| {
                let x = v.get("geometry").unwrap().get("collision").unwrap();
                format!("{}/{}", i(x, "left_only_count"), i(x, "right_only_count"))
            }),
        ),
        (
            "Primitives L/R",
            Box::new(|v| {
                let x = v.get("geometry").unwrap().get("primitives").unwrap();
                format!("{}/{}", i(x, "left_only_count"), i(x, "right_only_count"))
            }),
        ),
        (
            "Terrains L/R",
            Box::new(|v| {
                let x = v.get("geometry").unwrap().get("terrain").unwrap();
                format!("{}/{}", i(x, "left_only_count"), i(x, "right_only_count"))
            }),
        ),
        (
            "Placed objects L/R",
            Box::new(|v| {
                let x = v
                    .get("geometry")
                    .unwrap()
                    .get("world")
                    .unwrap()
                    .get("by_kind")
                    .unwrap()
                    .get("inst")
                    .unwrap();
                format!("{}/{}", i(x, "left_only"), i(x, "right_only"))
            }),
        ),
        (
            "Animation records L/R; root-motion NM",
            Box::new(|v| {
                let x = v.get("geometry").unwrap().get("animations").unwrap();
                format!(
                    "{}/{}; {}",
                    i(x, "left_only_count"),
                    i(x, "right_only_count"),
                    i(x, "root_motion_NM")
                )
            }),
        ),
        (
            "Scoped content occurrences L/R",
            Box::new(|v| {
                let x = v.get("content").unwrap();
                format!("{}/{}", i(x, "left_only_count"), i(x, "right_only_count"))
            }),
        ),
        (
            "Unique content names L/R",
            Box::new(|v| {
                let x = v.get("content_name_sets").unwrap();
                format!("{}/{}", i(x, "left_only_count"), i(x, "right_only_count"))
            }),
        ),
    ];
    let mut rows = vec![
        "| Population | BF1 PS2\u{2013}Xbox | BF1 PS2\u{2013}PC | BF1 Xbox\u{2013}PC | BF2 PS2\u{2013}Xbox | BF2 PS2\u{2013}PC | BF2 Xbox\u{2013}PC |".into(),
        "|---|---:|---:|---:|---:|---:|---:|".into(),
    ];
    let comps = m.get("comparisons").unwrap();
    for (title, cell) in specs {
        let cells: Vec<String> = PAIRS.iter().map(|p| cell(comps.get(p).unwrap())).collect();
        rows.push(format!("| {title} | {} |", cells.join(" | ")));
    }
    rows
}

fn largest_table(m: &PyJson, game: &str) -> Vec<String> {
    let known: BTreeMap<u32, &str> = PROPERTY_NAMES
        .iter()
        .map(|&n| (fnv1a_lowercase(n), n))
        .collect();
    let mut rows = vec![
        "| Name | Property | Left \u{2192} right | Absolute delta | Pairs |".into(),
        "|---|---|---:|---:|---|".into(),
    ];
    let list = m
        .get("largest_numeric_differences")
        .and_then(|x| x.get(game))
        .and_then(PyJson::as_arr)
        .unwrap_or(&[]);
    for r in list {
        let f = r.get("field").and_then(PyJson::as_arr).unwrap_or(&[]);
        let field = if let Some(h) = f.first().and_then(PyJson::as_i64) {
            let base = known
                .get(&(h as u32))
                .map(|s| (*s).to_owned())
                .unwrap_or_else(|| format!("0x{:08x}", h as u32));
            let occ = f.get(1).and_then(PyJson::as_i64).unwrap_or(0);
            if occ != 0 {
                format!("{base} #{occ}")
            } else {
                base
            }
        } else {
            f.iter().map(py_str).collect::<Vec<_>>().join("/")
        };
        let pairs = r
            .get("pairs")
            .and_then(PyJson::as_arr)
            .unwrap_or(&[])
            .iter()
            .filter_map(PyJson::as_str)
            .map(|p| {
                if p.ends_with("xbox") {
                    "P\u{2013}X"
                } else if p.contains("_ps2_vs_") {
                    "P\u{2013}C"
                } else {
                    "X\u{2013}C"
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let name = r.get("name").and_then(PyJson::as_str).unwrap_or("");
        let lv = r.get("left").and_then(PyJson::as_f64).unwrap_or(0.0);
        let rv = r.get("right").and_then(PyJson::as_f64).unwrap_or(0.0);
        let dv = r
            .get("absolute_delta")
            .and_then(PyJson::as_f64)
            .unwrap_or(0.0);
        rows.push(format!(
            "| `{name}` | {field} | {} \u{2192} {} | {} | {pairs} |",
            py_fmt_g(lv),
            py_fmt_g(rv),
            py_fmt_g(dv)
        ));
    }
    rows
}

fn gate_table(m: &PyJson) -> Vec<String> {
    let mut rows = vec![
        "| Pair | Maps | Same ground and collision surfaces, nothing missing | Of those, with other paths or planning | Side LVL meshes: other surfaces, missing | Other shared LVL meshes: other surfaces, missing |".into(),
        "|---|---:|---|---|---:|---:|".into(),
    ];
    let comps = m.get("comparisons").unwrap();
    let sum_map = |v: &PyJson| -> i64 {
        v.as_obj()
            .map_or(0, |o| o.values().filter_map(PyJson::as_i64).sum())
    };
    for &pair in PAIRS {
        if !pair.contains("_ps2_vs_") {
            continue;
        }
        let gate = comps.get(pair).unwrap().get("geometry_gate").unwrap();
        let same = gate
            .get("same_shapes")
            .and_then(PyJson::as_arr)
            .unwrap_or(&[]);
        let names = same
            .iter()
            .filter_map(PyJson::as_str)
            .map(|n| {
                format!(
                    "`{}`",
                    Path::new(n)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(n)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let routes_vec: Vec<String> = gate
            .get("same_shapes_other_routes")
            .and_then(PyJson::as_arr)
            .unwrap_or(&[])
            .iter()
            .filter_map(PyJson::as_str)
            .map(|n| {
                format!(
                    "`{}`",
                    Path::new(n)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(n)
                )
            })
            .collect();
        let routes = if routes_vec.is_empty() {
            "none".into()
        } else {
            routes_vec.join(", ")
        };
        let label = pair
            .replace("_vs_", " \u{2013} ")
            .replace('_', " ")
            .to_ascii_uppercase();
        rows.push(format!(
            "| {label} | {} | {}: {names} | {routes} | {}, {} | {}, {} |",
            gate.get("maps").and_then(PyJson::as_i64).unwrap_or(0),
            same.len(),
            sum_map(gate.get("side_meshes_with_other_surfaces").unwrap()),
            sum_map(gate.get("side_meshes_missing").unwrap()),
            sum_map(gate.get("other_shared_meshes_with_other_surfaces").unwrap()),
            sum_map(gate.get("other_shared_meshes_missing").unwrap()),
        ));
    }
    rows
}

fn terrain_table(m: &PyJson) -> Vec<String> {
    let mut rows = vec![
        "| Game, map | Changed | Beyond boundary (largest) | Undrawn | Exposed in play: samples, >1 m, largest | In play under a placed object: samples, largest | Soldier arcs with exposed change >10 cm / >1 m (largest) / all | Spawn nodes, posts moved on terrain |".into(),
        "|---|---:|---:|---:|---:|---:|---:|---:|".into(),
    ];
    let i = |v: &PyJson, k: &str| v.get(k).and_then(PyJson::as_i64).unwrap_or(0);
    let f = |v: &PyJson, k: &str| v.get(k).and_then(PyJson::as_f64).unwrap_or(0.0);
    if let Some(tp) = m.get("terrain_play").and_then(PyJson::as_obj) {
        for (game, terrains_val) in tp {
            let terrains = terrains_val.as_arr().unwrap_or(&[]);
            let g_up = game.to_ascii_uppercase();
            let sum_changed: i64 = terrains.iter().map(|t| i(t, "total_changed")).sum();
            let sum_out: i64 = terrains
                .iter()
                .map(|t| i(t.get("outside_boundary").unwrap(), "samples"))
                .sum();
            let sum_unp: i64 = terrains
                .iter()
                .map(|t| {
                    i(
                        t.get("classes").unwrap().get("unpainted").unwrap(),
                        "samples",
                    )
                })
                .sum();
            let sum_exp: i64 = terrains
                .iter()
                .map(|t| i(t.get("in_play_exposed").unwrap(), "samples"))
                .sum();
            let sum_exp1: i64 = terrains
                .iter()
                .map(|t| i(t.get("in_play_exposed").unwrap(), "above_1m"))
                .sum();
            let sum_und: i64 = terrains
                .iter()
                .map(|t| i(t.get("in_play_under_object").unwrap(), "samples"))
                .sum();
            rows.push(format!(
                "| {g_up} all, each terrain once | {} | {} | {} | {}, {} | {} | | |",
                fmt_commas(sum_changed),
                fmt_commas(sum_out),
                fmt_commas(sum_unp),
                fmt_commas(sum_exp),
                fmt_commas(sum_exp1),
                fmt_commas(sum_und),
            ));
            for t in terrains {
                let out = t.get("outside_boundary").unwrap();
                let play = t.get("in_play_exposed").unwrap();
                let under = t.get("in_play_under_object").unwrap();
                let lines = t.get("play_lines").unwrap();
                let arcs = lines.get("soldier_arcs").unwrap();
                let exposed = arcs.get("exposed").unwrap();
                let unp = t.get("classes").unwrap().get("unpainted").unwrap();
                rows.push(format!(
                    "| {g_up} {} | {} | {} ({:.2} m) | {} | {}, {}, {:.2} m | {}, {:.2} m | {} / {} ({:.2} m) / {} | {}, {} |",
                    t.get("file").and_then(PyJson::as_str).unwrap_or(""),
                    fmt_commas(i(t, "total_changed")),
                    fmt_commas(i(out, "samples")),
                    f(out, "max_abs_metres"),
                    fmt_commas(i(unp, "samples")),
                    fmt_commas(i(play, "samples")),
                    fmt_commas(i(play, "above_1m")),
                    f(play, "max_abs_metres"),
                    fmt_commas(i(under, "samples")),
                    f(under, "max_abs_metres"),
                    i(exposed, "above_10cm"),
                    i(exposed, "above_1m"),
                    f(exposed, "max_abs_metres"),
                    i(arcs, "arcs"),
                    i(lines.get("spawn_nodes").unwrap(), "moved_on_terrain"),
                    i(lines.get("command_posts").unwrap(), "moved_on_terrain"),
                ));
            }
        }
    }
    rows
}

fn collision_table(m: &PyJson) -> Vec<String> {
    let mut rows = vec![
        "| Pair | Matched | Different surfaces | \u{2264}1 cm | \u{2264}10 cm | \u{2264}1 m | \u{2264}5 m | >5 m | Whole-mesh shifts | Largest |".into(),
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---|".into(),
    ];
    let i = |v: &PyJson, k: &str| v.get(k).and_then(PyJson::as_i64).unwrap_or(0);
    let shapes = m.get("collision_shapes").unwrap();
    for &pair in PAIRS {
        let c = shapes.get(pair).unwrap();
        let bands = c.get("nearest_vertex_gap_bands").unwrap();
        let top = c
            .get("largest")
            .and_then(PyJson::as_arr)
            .and_then(|a| a.first())
            .and_then(PyJson::as_arr);
        let top_str = match top {
            Some(t) => format!(
                "`{}` {:.1} m",
                t[1].as_str().unwrap_or(""),
                t[2].as_f64().unwrap_or(0.0)
            ),
            None => "none".into(),
        };
        let label = pair
            .replace("_vs_", " \u{2013} ")
            .replace('_', " ")
            .to_ascii_uppercase();
        rows.push(format!(
            "| {label} | {} | {} | {} | {} | {} | {} | {} | {} | {top_str} |",
            fmt_commas(i(c, "matched_meshes")),
            fmt_commas(i(c, "different_surfaces")),
            i(bands, "up_to_1cm"),
            i(bands, "up_to_10cm"),
            i(bands, "up_to_1m"),
            i(bands, "up_to_5m"),
            i(bands, "over_5m"),
            c.get("whole_mesh_translations")
                .and_then(PyJson::as_arr)
                .map_or(0, |a| a.len()),
        ));
    }
    rows
}

pub fn render_doc(text: &str, m: &PyJson) -> Result<String> {
    let mut blocks: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    blocks.insert("corpus", corpus_table(m));
    blocks.insert("bf1", counts_table(m, "bf1"));
    blocks.insert("bf2", counts_table(m, "bf2"));
    blocks.insert("unmatched", unmatched_table(m));
    blocks.insert("largest-bf1", largest_table(m, "bf1"));
    blocks.insert("largest-bf2", largest_table(m, "bf2"));
    blocks.insert("terrain", terrain_table(m));
    blocks.insert("collision", collision_table(m));
    blocks.insert("gate", gate_table(m));
    blocks.insert("sky", sky_table(m));

    let re = Regex::new(r"(?s)<!-- generated:([a-z0-9-]+) -->.*?<!-- /generated -->").unwrap();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for caps in re.captures_iter(text) {
        let full = caps.get(0).unwrap();
        let name = caps.get(1).unwrap().as_str();
        let Some(lines) = blocks.get(name) else {
            bail!("unknown generated block '{name}'");
        };
        seen.insert(name.to_owned());
        out.push_str(&text[last..full.start()]);
        out.push_str(&format!(
            "<!-- generated:{name} -->\n{}\n<!-- /generated -->",
            lines.join("\n")
        ));
        last = full.end();
    }
    out.push_str(&text[last..]);
    let expected: BTreeSet<String> = blocks.keys().map(|s| (*s).to_owned()).collect();
    if seen != expected {
        let missing: Vec<&String> = expected.difference(&seen).collect();
        bail!("doc is missing generated blocks: {missing:?}");
    }
    Ok(out)
}
