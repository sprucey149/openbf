//! Generated markdown table blocks for analysis/version-diff.md
//! (split from version/report.rs).

use super::{ComparisonSummary, ReportDoc, SkyPoolEntry, PAIRS, PROPERTY_NAMES};
use crate::json::num::fmt_g6;
use crate::version::census::{CensusError, FieldAtom};
use crate::version::sky::SkyVal;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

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

fn fmt_ratio(changed: i64, compared: i64) -> String {
    format!("{} / {}", fmt_commas(changed), fmt_commas(compared))
}

fn fmt_sky_val(v: &SkyVal) -> String {
    match v {
        SkyVal::Single(f) => fmt_g6(*f),
        SkyVal::Many(items) => items
            .iter()
            .map(|&f| fmt_g6(f))
            .collect::<Vec<_>>()
            .join(","),
    }
}

fn sky_single(v: Option<&SkyVal>) -> f64 {
    match v {
        Some(SkyVal::Single(f)) => *f,
        _ => 0.0,
    }
}

fn pair_label(pair: &str) -> String {
    pair.replace("_vs_", " \u{2013} ")
        .replace('_', " ")
        .to_ascii_uppercase()
}

fn file_stem_code(name: &str) -> String {
    format!(
        "`{}`",
        Path::new(name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(name)
    )
}

fn sky_table(m: &ReportDoc) -> Vec<String> {
    let cell = |row: &SkyPoolEntry| -> String {
        let mut out = Vec::new();
        for (key, label) in [
            ("near_scene_range", "N"),
            ("far_scene_range", "F"),
            ("fog_range", "fog"),
            ("fog_color", "RGB"),
        ] {
            if let Some(v) = row.sky_info.get(key) {
                out.push(format!("{label} {}", fmt_sky_val(v)));
            }
        }
        if !row.low_res_terrain.is_empty() {
            let near = sky_single(row.low_res_terrain.get("fog_near"));
            let far = sky_single(row.low_res_terrain.get("fog_far"));
            out.push(format!("low {}..{}", fmt_g6(near), fmt_g6(far)));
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
    for (game, group) in &m.sky_ranges {
        for row in &group.maps {
            let ps2_idx = row.sources.get("ps2").copied();
            let mut cells = Vec::new();
            for platform in ["ps2", "xbox", "pc"] {
                match row.sources.get(platform).copied() {
                    None => cells.push("absent".to_owned()),
                    Some(idx) if platform != "ps2" && Some(idx) == ps2_idx => {
                        cells.push("identical to PS2".to_owned());
                    }
                    Some(idx) => cells.push(cell(&group.pool[idx as usize])),
                }
            }
            rows.push(format!(
                "| {} `{}` | {} |",
                game.to_ascii_uppercase(),
                row.file,
                cells.join(" | ")
            ));
        }
    }
    rows
}

fn corpus_table(m: &ReportDoc) -> Vec<String> {
    let mut rows = vec![
        "| Corpus | UCFB LVLs | Class records | Mission records | Collision meshes | Skeletal clips | Candidate clip names |".into(),
        "|---|---:|---:|---:|---:|---:|---:|".into(),
    ];
    for key in [
        "bf1_ps2", "bf1_xbox", "bf1_pc", "bf2_ps2", "bf2_xbox", "bf2_pc",
    ] {
        let s = &m.sources[key];
        let errors = s
            .errors
            .iter()
            .filter(|e| matches!(e, CensusError::NotUcfb { error, .. } if error == "not_ucfb"))
            .count() as i64;
        let lvls = s.lvl_files - errors;
        let coll = *s.geometry.get("collision").unwrap_or(&0);
        let anims = *s.geometry.get("animations").unwrap_or(&0);
        rows.push(format!(
            "| {} | {lvls} | {} | {} | {coll} | {anims} | {} |",
            key.replace('_', " ").to_ascii_uppercase(),
            s.entities,
            s.missions,
            s.animation_names_resolved,
        ));
    }
    rows
}

fn counts_table(m: &ReportDoc, game: &str) -> Vec<String> {
    let pairs = [
        format!("{game}_ps2_vs_{game}_xbox"),
        format!("{game}_ps2_vs_{game}_pc"),
        format!("{game}_xbox_vs_{game}_pc"),
    ];
    let comps = &m.comparisons;
    let geom = |c: &ComparisonSummary, cat: &str, field: Option<&str>| -> String {
        let x = &c.geometry[cat];
        let ch = match field {
            None => x.changed,
            Some(f) => *x.field_changes.get(f).unwrap_or(&0),
        };
        fmt_ratio(ch, x.compared)
    };
    let surfaces = |c: &ComparisonSummary, get: fn(&super::CollisionChanges) -> i64| -> String {
        let coll = &c.geometry["collision"];
        let ch = coll.surface_changes.as_ref().map_or(0, get);
        fmt_ratio(ch, coll.compared)
    };
    let entity_kind = |c: &ComparisonSummary, kind: &str| -> String {
        let k = &c.entity_kinds[kind];
        fmt_ratio(k.changed, k.compared)
    };

    type CountSpec<'a> = (
        &'a str,
        Box<dyn Fn(&str, &ComparisonSummary) -> String + 'a>,
    );
    let specs: Vec<CountSpec<'_>> = vec![
        (
            "Class records (all four kinds)",
            Box::new(|_, c| fmt_ratio(c.entities.changed, c.entities.compared)),
        ),
        (
            "Entity ODF records (`entc`)",
            Box::new(|_, c| entity_kind(c, "entc")),
        ),
        (
            "Weapon ODF records (`wpnc`)",
            Box::new(|_, c| entity_kind(c, "wpnc")),
        ),
        (
            "Ordnance ODF records (`ordc`)",
            Box::new(|_, c| entity_kind(c, "ordc")),
        ),
        (
            "Explosion ODF records (`expc`)",
            Box::new(|_, c| entity_kind(c, "expc")),
        ),
        (
            "Ordered property occurrence values",
            Box::new(|_, c| fmt_ratio(c.properties.changed, c.properties.compared)),
        ),
        (
            "Direct mission declaration values",
            Box::new(|_, c| fmt_ratio(c.mission_values.changed, c.mission_values.compared)),
        ),
        ("Effective mission execution", Box::new(|_, _| "NM".into())),
        (
            "Authored fog and sky ranges",
            Box::new(|_, c| {
                let s = c.skies.as_ref().unwrap();
                fmt_ratio(s.changed, s.compared)
            }),
        ),
        (
            "Collision mesh records",
            Box::new(|_, c| geom(c, "collision", None)),
        ),
        (
            "Collision meshes, same polygons in another order",
            Box::new(|_, c| surfaces(c, |s| s.order_only)),
        ),
        (
            "Collision meshes, same vertices, other polygons",
            Box::new(|_, c| surfaces(c, |s| s.same_vertices_other_polygons)),
        ),
        (
            "Collision meshes, different vertices",
            Box::new(|_, c| surfaces(c, |s| s.different_vertices)),
        ),
        (
            "Collision bounds",
            Box::new(|_, c| geom(c, "collision", Some("bounds"))),
        ),
        (
            "Collision primitives",
            Box::new(|_, c| geom(c, "primitives", None)),
        ),
        (
            "Path and planning resources",
            Box::new(|_, c| geom(c, "routes", None)),
        ),
        (
            "Terrain records (heights/cutters/grid)",
            Box::new(|_, c| geom(c, "terrain", None)),
        ),
        (
            "Terrain height fingerprints",
            Box::new(|_, c| geom(c, "terrain", Some("heights_sha256"))),
        ),
        (
            "Terrain cutter fingerprints",
            Box::new(|_, c| geom(c, "terrain", Some("cutters_sha256"))),
        ),
        (
            "Terrain height samples at shared coordinates",
            Box::new(|p, _| {
                let h = &m.height_samples[p].summary;
                fmt_ratio(h.changed, h.compared)
            }),
        ),
        (
            "Placed objects (`inst`)",
            Box::new(|_, c| {
                let inst = &c.geometry["world"].by_kind.as_ref().unwrap()["inst"];
                fmt_ratio(inst.changed, inst.compared)
            }),
        ),
        ("All world records", Box::new(|_, c| geom(c, "world", None))),
        (
            "Skeletal clip directory/root records",
            Box::new(|_, c| geom(c, "animations", None)),
        ),
        (
            "Clip frame counts",
            Box::new(|_, c| geom(c, "animations", Some("frames"))),
        ),
        (
            "Gameplay root-motion trajectories",
            Box::new(|_, c| {
                let a = &c.geometry["animations"];
                fmt_ratio(
                    a.root_motion_changed.unwrap_or(0),
                    a.root_motion_compared.unwrap_or(0),
                )
            }),
        ),
        (
            "Corpus-only content names / union names",
            Box::new(|_, c| {
                let n = &c.content_name_sets;
                let only = n.left_only_count + n.right_only_count;
                fmt_ratio(only, n.compared + only)
            }),
        ),
    ];

    let mut rows = vec![
        "| Category | PS2\u{2013}Xbox | PS2\u{2013}PC | Xbox\u{2013}PC |".into(),
        "|---|---:|---:|---:|".into(),
    ];
    for (title, cell) in specs {
        let cells: Vec<String> = pairs
            .iter()
            .map(|p| match comps.get(p) {
                Some(c) => cell(p, c),
                None => "NM".into(),
            })
            .collect();
        rows.push(format!("| {title} | {} |", cells.join(" | ")));
    }
    rows
}

fn unmatched_table(m: &ReportDoc) -> Vec<String> {
    type UnmatchedSpec = (&'static str, fn(&ComparisonSummary) -> String);
    let specs: [UnmatchedSpec; 11] = [
        ("Classes L/R", |c| {
            format!(
                "{}/{}",
                c.entities.left_only_count, c.entities.right_only_count
            )
        }),
        ("Properties L/R; NM", |c| {
            format!(
                "{}/{}; {}",
                c.properties.left_only, c.properties.right_only, c.properties.unmeasured
            )
        }),
        ("Mission records L/R", |c| {
            format!(
                "{}/{}",
                c.missions.left_only_count, c.missions.right_only_count
            )
        }),
        ("Mission declaration leaves L/R; NM subtrees", |c| {
            format!(
                "{}/{}; {}",
                c.mission_values.left_only,
                c.mission_values.right_only,
                c.mission_values.unmeasured
            )
        }),
        ("Collision meshes L/R", |c| {
            let x = &c.geometry["collision"];
            format!("{}/{}", x.left_only_count, x.right_only_count)
        }),
        ("Primitives L/R", |c| {
            let x = &c.geometry["primitives"];
            format!("{}/{}", x.left_only_count, x.right_only_count)
        }),
        ("Terrains L/R", |c| {
            let x = &c.geometry["terrain"];
            format!("{}/{}", x.left_only_count, x.right_only_count)
        }),
        ("Placed objects L/R", |c| {
            let x = &c.geometry["world"].by_kind.as_ref().unwrap()["inst"];
            format!("{}/{}", x.left_only, x.right_only)
        }),
        ("Animation records L/R; root-motion NM", |c| {
            let x = &c.geometry["animations"];
            format!(
                "{}/{}; {}",
                x.left_only_count,
                x.right_only_count,
                x.root_motion_nm.unwrap_or(0)
            )
        }),
        ("Scoped content occurrences L/R", |c| {
            format!(
                "{}/{}",
                c.content.left_only_count, c.content.right_only_count
            )
        }),
        ("Unique content names L/R", |c| {
            format!(
                "{}/{}",
                c.content_name_sets.left_only_count, c.content_name_sets.right_only_count
            )
        }),
    ];
    let mut rows = vec![
        "| Population | BF1 PS2\u{2013}Xbox | BF1 PS2\u{2013}PC | BF1 Xbox\u{2013}PC | BF2 PS2\u{2013}Xbox | BF2 PS2\u{2013}PC | BF2 Xbox\u{2013}PC |".into(),
        "|---|---:|---:|---:|---:|---:|---:|".into(),
    ];
    for (title, cell) in specs {
        let cells: Vec<String> = PAIRS.iter().map(|&p| cell(&m.comparisons[p])).collect();
        rows.push(format!("| {title} | {} |", cells.join(" | ")));
    }
    rows
}

fn largest_table(m: &ReportDoc, game: &str) -> Vec<String> {
    let known: BTreeMap<u32, &str> = PROPERTY_NAMES
        .iter()
        .map(|&n| (fnv1a_lowercase(n), n))
        .collect();
    let mut rows = vec![
        "| Name | Property | Left \u{2192} right | Absolute delta | Pairs |".into(),
        "|---|---|---:|---:|---|".into(),
    ];
    let Some(list) = m.largest_numeric_differences.get(game) else {
        return rows;
    };
    for r in list {
        let field = match r.field.first() {
            Some(FieldAtom::Int(h)) => {
                let base = known
                    .get(&(*h as u32))
                    .map(|s| (*s).to_owned())
                    .unwrap_or_else(|| format!("0x{:08x}", *h as u32));
                let occ = match r.field.get(1) {
                    Some(FieldAtom::Int(o)) => *o,
                    _ => 0,
                };
                if occ != 0 {
                    format!("{base} #{occ}")
                } else {
                    base
                }
            }
            _ => r
                .field
                .iter()
                .map(|a| match a {
                    FieldAtom::Int(n) => n.to_string(),
                    FieldAtom::Str(s) => s.clone(),
                })
                .collect::<Vec<_>>()
                .join("/"),
        };
        let pairs = r
            .pairs
            .iter()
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
        rows.push(format!(
            "| `{}` | {field} | {} \u{2192} {} | {} | {pairs} |",
            r.name,
            fmt_g6(r.left.as_f64().unwrap_or(0.0)),
            fmt_g6(r.right.as_f64().unwrap_or(0.0)),
            fmt_g6(r.absolute_delta.as_f64()),
        ));
    }
    rows
}

fn gate_table(m: &ReportDoc) -> Vec<String> {
    let mut rows = vec![
        "| Pair | Maps | Same ground and collision surfaces, nothing missing | Of those, with other paths or planning | Side LVL meshes: other surfaces, missing | Other shared LVL meshes: other surfaces, missing |".into(),
        "|---|---:|---|---|---:|---:|".into(),
    ];
    let sum_map = |v: &BTreeMap<String, i64>| -> i64 { v.values().sum() };
    for &pair in PAIRS {
        if !pair.contains("_ps2_vs_") {
            continue;
        }
        let gate = m.comparisons[pair].geometry_gate.as_ref().unwrap();
        let names = gate
            .same_shapes
            .iter()
            .map(|n| file_stem_code(n))
            .collect::<Vec<_>>()
            .join(", ");
        let routes = if gate.same_shapes_other_routes.is_empty() {
            "none".into()
        } else {
            gate.same_shapes_other_routes
                .iter()
                .map(|n| file_stem_code(n))
                .collect::<Vec<_>>()
                .join(", ")
        };
        rows.push(format!(
            "| {} | {} | {}: {names} | {routes} | {}, {} | {}, {} |",
            pair_label(pair),
            gate.maps,
            gate.same_shapes.len(),
            sum_map(&gate.side_meshes_with_other_surfaces),
            sum_map(&gate.side_meshes_missing),
            sum_map(&gate.other_shared_meshes_with_other_surfaces),
            sum_map(&gate.other_shared_meshes_missing),
        ));
    }
    rows
}

fn terrain_table(m: &ReportDoc) -> Vec<String> {
    let mut rows = vec![
        "| Game, map | Changed | Beyond boundary (largest) | Undrawn | Exposed in play: samples, >1 m, largest | In play under a placed object: samples, largest | Soldier arcs with exposed change >10 cm / >1 m (largest) / all | Spawn nodes, posts moved on terrain |".into(),
        "|---|---:|---:|---:|---:|---:|---:|---:|".into(),
    ];
    for (game, terrains) in &m.terrain_play {
        let g_up = game.to_ascii_uppercase();
        let sum_changed: i64 = terrains.iter().map(|t| t.total_changed).sum();
        let sum_out: i64 = terrains.iter().map(|t| t.outside_boundary.samples).sum();
        let sum_unp: i64 = terrains
            .iter()
            .map(|t| t.classes["unpainted"].samples)
            .sum();
        let sum_exp: i64 = terrains.iter().map(|t| t.in_play_exposed.samples).sum();
        let sum_exp1: i64 = terrains.iter().map(|t| t.in_play_exposed.above_1m).sum();
        let sum_und: i64 = terrains
            .iter()
            .map(|t| t.in_play_under_object.samples)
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
            let out = &t.outside_boundary;
            let play = &t.in_play_exposed;
            let under = &t.in_play_under_object;
            let arcs = &t.play_lines.soldier_arcs;
            let exposed = &arcs.exposed;
            let unp = &t.classes["unpainted"];
            rows.push(format!(
                "| {g_up} {} | {} | {} ({:.2} m) | {} | {}, {}, {:.2} m | {}, {:.2} m | {} / {} ({:.2} m) / {} | {}, {} |",
                t.file,
                fmt_commas(t.total_changed),
                fmt_commas(out.samples),
                out.max_abs_metres,
                fmt_commas(unp.samples),
                fmt_commas(play.samples),
                fmt_commas(play.above_1m),
                play.max_abs_metres,
                fmt_commas(under.samples),
                under.max_abs_metres,
                exposed.above_10cm,
                exposed.above_1m,
                exposed.max_abs_metres,
                arcs.arcs,
                t.play_lines.spawn_nodes.moved_on_terrain,
                t.play_lines.command_posts.moved_on_terrain,
            ));
        }
    }
    rows
}

fn collision_table(m: &ReportDoc) -> Vec<String> {
    let mut rows = vec![
        "| Pair | Matched | Different surfaces | \u{2264}1 cm | \u{2264}10 cm | \u{2264}1 m | \u{2264}5 m | >5 m | Whole-mesh shifts | Largest |".into(),
        "|---|---:|---:|---:|---:|---:|---:|---:|---:|---|".into(),
    ];
    for &pair in PAIRS {
        let c = &m.collision_shapes[pair];
        let b = &c.nearest_vertex_gap_bands;
        let top_str = match c.largest.first() {
            Some(t) => format!("`{}` {:.1} m", t.1, t.2),
            None => "none".into(),
        };
        rows.push(format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {top_str} |",
            pair_label(pair),
            fmt_commas(c.matched_meshes),
            fmt_commas(c.different_surfaces),
            b.up_to_1cm,
            b.up_to_10cm,
            b.up_to_1m,
            b.up_to_5m,
            b.over_5m,
            c.whole_mesh_translations.len(),
        ));
    }
    rows
}

pub fn render_doc(text: &str, m: &ReportDoc) -> Result<String> {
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
