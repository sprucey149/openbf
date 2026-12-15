//! Measurement receipt builder and generated doc block updater
//! (ported from scripts/version_report.py).
//!
//!     cargo xtask version report CENSUS.json ... [--heights ...] [--shapes ...] [--terrain ...] --out measurements.json
//!     cargo xtask version report --update-doc analysis/version-diff.md --receipt measurements.json

use super::census;
use super::geometry::{self, indexed_rows, pair_collision_indexes, GeomKey, KeyAtom, OrdF64};
use super::py_json::PyJson;
use crate::util::{repo_root, usage};
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const PAIRS: &[&str] = &[
    "bf1_ps2_vs_bf1_xbox",
    "bf1_ps2_vs_bf1_pc",
    "bf1_xbox_vs_bf1_pc",
    "bf2_ps2_vs_bf2_xbox",
    "bf2_ps2_vs_bf2_pc",
    "bf2_xbox_vs_bf2_pc",
];

const PROPERTY_NAMES: &[&str] = &[
    "MaxDistance",
    "LockOnRange",
    "OmniRadius",
    "DamageStartPercent",
    "RoundsPerClip",
    "NumParticles",
    "MaxHealth",
    "Velocity",
    "Damage",
];

const LEGACY_SCRIPTS: &[&str] = &[
    "version_census.py",
    "version_geometry.py",
    "gen_missions.py",
    "extract_lua.py",
    "version_report.py",
    "version_heights.py",
    "version_collision.py",
    "version_terrain_play.py",
    "version_sky.py",
];

fn stats(section: &PyJson) -> PyJson {
    let mut result = BTreeMap::new();
    if let Some(map) = section.as_obj() {
        for (key, value) in map {
            if key == "differences" {
                continue;
            }
            if let Some(arr) = value.as_arr() {
                result.insert(format!("{key}_count"), PyJson::Int(arr.len() as i64));
            } else {
                result.insert(key.clone(), value.clone());
            }
        }
    }
    PyJson::Obj(result)
}

fn file_digest(files: &[PyJson]) -> String {
    let mut rows: Vec<(&str, &str)> = files
        .iter()
        .map(|row| {
            (
                row.get("name").and_then(PyJson::as_str).unwrap_or_default(),
                row.get("sha256")
                    .and_then(PyJson::as_str)
                    .unwrap_or_default(),
            )
        })
        .collect();
    rows.sort();
    let mut buf = String::new();
    for (name, sha) in rows {
        buf.push_str(sha);
        buf.push_str("  ");
        buf.push_str(name);
        buf.push('\n');
    }
    geometry::fingerprint(buf.as_bytes())
}

fn py_str(v: &PyJson) -> String {
    match v {
        PyJson::Null => "None".into(),
        PyJson::Bool(true) => "True".into(),
        PyJson::Bool(false) => "False".into(),
        PyJson::Int(n) => n.to_string(),
        PyJson::BigInt(s) => s.clone(),
        PyJson::Float(f) => super::py_json::py_float_repr(*f),
        PyJson::Str(s) => s.clone(),
        PyJson::Arr(items) => {
            let inner: Vec<String> = items
                .iter()
                .map(|x| match x {
                    PyJson::Str(s) => format!("'{s}'"),
                    _ => py_str(x),
                })
                .collect();
            format!("[{}]", inner.join(", "))
        }
        _ => String::new(),
    }
}

fn numeric_groups(comparisons: &BTreeMap<String, PyJson>, game: &str) -> Result<Vec<PyJson>> {
    struct Group {
        category: String,
        name: String,
        field: PyJson,
        left: PyJson,
        right: PyJson,
        absolute_delta: f64,
        pairs: BTreeSet<String>,
        occurrences: i64,
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for (pair, comparison) in comparisons {
        if comparison
            .get("left")
            .and_then(|l| l.get("game"))
            .and_then(PyJson::as_str)
            != Some(game)
        {
            continue;
        }
        for category in ["properties", "mission_values"] {
            let Some(diffs) = comparison
                .get(category)
                .and_then(|c| c.get("differences"))
                .and_then(PyJson::as_arr)
            else {
                continue;
            };
            for row in diffs {
                let Some(abs_delta) = row.get("absolute_delta").and_then(PyJson::as_f64) else {
                    continue;
                };
                let identity = row
                    .get("identity")
                    .and_then(PyJson::as_arr)
                    .ok_or_else(|| anyhow::anyhow!("missing identity"))?;
                let slice: Vec<PyJson> = identity.iter().skip(2).take(2).cloned().collect();
                let field = row.get("field").cloned().unwrap_or(PyJson::Null);
                let left_val = row.get("left").cloned().unwrap_or(PyJson::Null);
                let right_val = row.get("right").cloned().unwrap_or(PyJson::Null);
                let key_json = PyJson::Arr(vec![
                    PyJson::Str(category.to_owned()),
                    PyJson::Arr(slice),
                    field.clone(),
                    left_val.clone(),
                    right_val.clone(),
                ]);
                let key = key_json.dumps_sorted_default()?;
                let name = identity
                    .get(3)
                    .and_then(PyJson::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let entry = groups.entry(key).or_insert_with(|| Group {
                    category: category.to_owned(),
                    name,
                    field,
                    left: left_val,
                    right: right_val,
                    absolute_delta: abs_delta,
                    pairs: BTreeSet::new(),
                    occurrences: 0,
                });
                entry.pairs.insert(pair.clone());
                entry.occurrences += 1;
            }
        }
    }
    let mut top: Vec<Group> = groups.into_values().collect();
    top.sort_by(|a, b| {
        OrdF64(-a.absolute_delta)
            .cmp(&OrdF64(-b.absolute_delta))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| py_str(&a.field).cmp(&py_str(&b.field)))
    });
    top.truncate(10);
    Ok(top
        .into_iter()
        .map(|g| {
            let delta_json = if g.absolute_delta.fract() == 0.0
                && matches!(g.left, PyJson::Int(_))
                && matches!(g.right, PyJson::Int(_))
            {
                PyJson::Int(g.absolute_delta as i64)
            } else {
                PyJson::Float(g.absolute_delta)
            };
            PyJson::obj([
                ("category", PyJson::Str(g.category)),
                ("name", PyJson::Str(g.name)),
                ("field", g.field),
                ("left", g.left),
                ("right", g.right),
                ("absolute_delta", delta_json),
                (
                    "pairs",
                    PyJson::Arr(g.pairs.into_iter().map(PyJson::Str).collect()),
                ),
                ("occurrences", PyJson::Int(g.occurrences)),
            ])
        })
        .collect())
}

fn height_rows(heights: &[PyJson]) -> PyJson {
    let mut out = BTreeMap::new();
    for doc in heights {
        let lg = doc
            .get("left")
            .and_then(|x| x.get("game"))
            .and_then(PyJson::as_str)
            .unwrap_or_default();
        let lp = doc
            .get("left")
            .and_then(|x| x.get("platform"))
            .and_then(PyJson::as_str)
            .unwrap_or_default();
        let rg = doc
            .get("right")
            .and_then(|x| x.get("game"))
            .and_then(PyJson::as_str)
            .unwrap_or_default();
        let rp = doc
            .get("right")
            .and_then(|x| x.get("platform"))
            .and_then(PyJson::as_str)
            .unwrap_or_default();
        let pair = format!("{lg}_{lp}_vs_{rg}_{rp}");
        let mut rows: Vec<(String, PyJson)> = Vec::new();
        if let Some(terrains) = doc.get("terrains").and_then(PyJson::as_arr) {
            for row in terrains {
                let changed = row.get("changed").and_then(PyJson::as_i64).unwrap_or(0) != 0;
                let lo = row.get("left_only").and_then(PyJson::as_i64).unwrap_or(0) != 0;
                let ro = row.get("right_only").and_then(PyJson::as_i64).unwrap_or(0) != 0;
                let nm = row.get("compared").and_then(PyJson::as_str) == Some("NM");
                if changed || lo || ro || nm {
                    let mut map = BTreeMap::new();
                    if let Some(obj) = row.as_obj() {
                        for (k, v) in obj {
                            if k != "identity" {
                                map.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    let id = row.get("identity").and_then(PyJson::as_arr);
                    let file = id
                        .and_then(|a| a.first())
                        .and_then(PyJson::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let name = id
                        .and_then(|a| a.get(2))
                        .and_then(PyJson::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    map.insert("file".into(), PyJson::Str(file.clone()));
                    map.insert("name".into(), PyJson::Str(name));
                    rows.push((file, PyJson::Obj(map)));
                }
            }
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        out.insert(
            pair,
            PyJson::obj([
                (
                    "summary",
                    doc.get("summary").cloned().unwrap_or(PyJson::Null),
                ),
                (
                    "terrains",
                    PyJson::Arr(rows.into_iter().map(|(_, r)| r).collect()),
                ),
            ]),
        );
    }
    PyJson::Obj(out)
}

fn geom_key_file(k: &GeomKey) -> String {
    match k.first() {
        Some(KeyAtom::Str(v)) => v.clone(),
        _ => String::new(),
    }
}

fn geometry_gate(left: &PyJson, right: &PyJson) -> PyJson {
    let a = left.get("geometry").unwrap();
    let b = right.get("geometry").unwrap();
    let a_coll_raw = indexed_rows(
        a.get("collision").and_then(PyJson::as_arr).unwrap_or(&[]),
        "collision",
    );
    let b_coll_raw = indexed_rows(
        b.get("collision").and_then(PyJson::as_arr).unwrap_or(&[]),
        "collision",
    );
    let (coll_a, coll_b, _) = pair_collision_indexes(&a_coll_raw, &b_coll_raw);

    let tern_a = indexed_rows(
        a.get("terrain").and_then(PyJson::as_arr).unwrap_or(&[]),
        "terrain",
    );
    let tern_b = indexed_rows(
        b.get("terrain").and_then(PyJson::as_arr).unwrap_or(&[]),
        "terrain",
    );
    let route_a = indexed_rows(
        a.get("routes").and_then(PyJson::as_arr).unwrap_or(&[]),
        "routes",
    );
    let route_b = indexed_rows(
        b.get("routes").and_then(PyJson::as_arr).unwrap_or(&[]),
        "routes",
    );

    let mut different: BTreeMap<String, i64> = BTreeMap::new();
    let mut missing: BTreeMap<String, i64> = BTreeMap::new();
    for (k, va) in &coll_a {
        if let Some(vb) = coll_b.get(k) {
            if va.get("surface_sha256") != vb.get("surface_sha256") {
                *different.entry(geom_key_file(k)).or_insert(0) += 1;
            }
        } else {
            *missing.entry(geom_key_file(k)).or_insert(0) += 1;
        }
    }

    let mut ground: BTreeSet<String> = BTreeSet::new();
    for (k, va) in &tern_a {
        if let Some(vb) = tern_b.get(k) {
            if va.get("heights_sha256") != vb.get("heights_sha256")
                || va.get("cutters_sha256") != vb.get("cutters_sha256")
            {
                ground.insert(geom_key_file(k));
            }
        } else {
            ground.insert(geom_key_file(k));
        }
    }

    let mut other_routes: BTreeSet<String> = BTreeSet::new();
    for (k, va) in &route_a {
        match route_b.get(k) {
            Some(vb) if va.get("sha256") != vb.get("sha256") => {
                other_routes.insert(geom_key_file(k));
            }
            None => {
                other_routes.insert(geom_key_file(k));
            }
            _ => {}
        }
    }
    for k in route_b.keys() {
        if !route_a.contains_key(k) {
            other_routes.insert(geom_key_file(k));
        }
    }

    let mut maps: Vec<String> = a
        .get("terrain")
        .and_then(PyJson::as_arr)
        .unwrap_or(&[])
        .iter()
        .map(|row| {
            row.get("file")
                .and_then(PyJson::as_str)
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    maps.sort();
    let map_set: BTreeSet<&str> = maps.iter().map(String::as_str).collect();

    let same: Vec<String> = maps
        .iter()
        .filter(|m| {
            !ground.contains(m.as_str())
                && *different.get(m.as_str()).unwrap_or(&0) == 0
                && *missing.get(m.as_str()).unwrap_or(&0) == 0
        })
        .cloned()
        .collect();
    let same_other_routes: Vec<PyJson> = same
        .iter()
        .filter(|m| other_routes.contains(m.as_str()))
        .cloned()
        .map(PyJson::Str)
        .collect();

    let shared = |counts: &BTreeMap<String, i64>, sides: bool| -> PyJson {
        let map: BTreeMap<String, PyJson> = counts
            .iter()
            .filter(|(k, _)| !map_set.contains(k.as_str()) && k.starts_with("side/") == sides)
            .map(|(k, &v)| (k.clone(), PyJson::Int(v)))
            .collect();
        PyJson::Obj(map)
    };

    PyJson::obj([
        ("maps", PyJson::Int(maps.len() as i64)),
        (
            "same_shapes",
            PyJson::Arr(same.into_iter().map(PyJson::Str).collect()),
        ),
        ("same_shapes_other_routes", PyJson::Arr(same_other_routes)),
        (
            "other_ground",
            PyJson::Arr(ground.into_iter().map(PyJson::Str).collect()),
        ),
        ("side_meshes_with_other_surfaces", shared(&different, true)),
        ("side_meshes_missing", shared(&missing, true)),
        (
            "other_shared_meshes_with_other_surfaces",
            shared(&different, false),
        ),
        ("other_shared_meshes_missing", shared(&missing, false)),
    ])
}

fn compact_shapes(doc: &PyJson) -> PyJson {
    let mut out = BTreeMap::new();
    if let Some(m) = doc.as_obj() {
        for (k, v) in m {
            if k != "renamed_nodes" {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    let renamed = doc
        .get("renamed_nodes")
        .and_then(PyJson::as_arr)
        .map_or(0, |a| a.len() as i64);
    out.insert("renamed_nodes_count".into(), PyJson::Int(renamed));
    PyJson::Obj(out)
}

fn sky_ranges(sources: &BTreeMap<String, PyJson>) -> PyJson {
    let mut result = BTreeMap::new();
    for game in ["bf1", "bf2"] {
        let mut pool: Vec<PyJson> = Vec::new();
        let mut maps: BTreeMap<String, BTreeMap<String, PyJson>> = BTreeMap::new();
        for platform in ["ps2", "xbox", "pc"] {
            let key = format!("{game}_{platform}");
            let Some(skies) = sources
                .get(&key)
                .and_then(|s| s.get("skies"))
                .and_then(PyJson::as_arr)
            else {
                continue;
            };
            for row in skies {
                let file = row.get("file").and_then(PyJson::as_str).unwrap_or_default();
                if file == "spa/spa_sky.lvl" {
                    continue;
                }
                let mut info = BTreeMap::new();
                if let Some(si) = row.get("sky_info").and_then(PyJson::as_obj) {
                    for k in [
                        "fog_color",
                        "fog_range",
                        "near_scene_range",
                        "far_scene_range",
                    ] {
                        if let Some(v) = si.get(k) {
                            info.insert(k.to_owned(), v.clone());
                        }
                    }
                }
                let values = PyJson::obj([
                    ("sky_info", PyJson::Obj(info)),
                    (
                        "low_res_terrain",
                        row.get("low_res_terrain").cloned().unwrap_or(PyJson::Null),
                    ),
                ]);
                let idx = match pool.iter().position(|p| p == &values) {
                    Some(i) => i,
                    None => {
                        pool.push(values);
                        pool.len() - 1
                    }
                };
                maps.entry(file.to_owned())
                    .or_default()
                    .insert(platform.to_owned(), PyJson::Int(idx as i64));
            }
        }
        let map_rows: Vec<PyJson> = maps
            .into_iter()
            .map(|(file, indexes)| {
                PyJson::obj([
                    ("file", PyJson::Str(file)),
                    ("sources", PyJson::Obj(indexes)),
                ])
            })
            .collect();
        result.insert(
            game.to_owned(),
            PyJson::obj([("pool", PyJson::Arr(pool)), ("maps", PyJson::Arr(map_rows))]),
        );
    }
    PyJson::Obj(result)
}

fn tool_hashes() -> Result<PyJson> {
    let root = repo_root();
    let scripts_dir = root.join("scripts");
    let mut map = BTreeMap::new();
    let all_legacy = LEGACY_SCRIPTS
        .iter()
        .all(|name| scripts_dir.join(name).is_file());
    if all_legacy {
        for name in LEGACY_SCRIPTS {
            let bytes = std::fs::read(scripts_dir.join(name))?;
            map.insert(
                (*name).to_owned(),
                PyJson::Str(geometry::fingerprint(&bytes)),
            );
        }
    } else {
        let ver_dir = root.join("engine/xtask/src/version");
        if ver_dir.is_dir() {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&ver_dir)?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rs"))
                .collect();
            files.sort();
            for p in files {
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let bytes = std::fs::read(&p)?;
                map.insert(name, PyJson::Str(geometry::fingerprint(&bytes)));
            }
        }
    }
    Ok(PyJson::Obj(map))
}

pub fn generate(
    paths: &[PathBuf],
    heights: &[PathBuf],
    shapes: &[PathBuf],
    terrain: &[PathBuf],
) -> Result<PyJson> {
    let mut sources: BTreeMap<String, PyJson> = BTreeMap::new();
    let mut receipts: BTreeMap<String, PyJson> = BTreeMap::new();
    for path in paths {
        let raw = std::fs::read(path)?;
        let source = PyJson::parse(std::str::from_utf8(&raw)?)?;
        let src_meta = source
            .get("source")
            .ok_or_else(|| anyhow::anyhow!("missing source"))?;
        let game = src_meta
            .get("game")
            .and_then(PyJson::as_str)
            .ok_or_else(|| anyhow::anyhow!("missing source.game"))?;
        let platform = src_meta
            .get("platform")
            .and_then(PyJson::as_str)
            .ok_or_else(|| anyhow::anyhow!("missing source.platform"))?;
        let key = format!("{game}_{platform}");
        if sources.contains_key(&key) {
            bail!("duplicate game/platform census");
        }
        let files = source
            .get("files")
            .and_then(PyJson::as_arr)
            .map_or(&[][..], |a| a);
        let entities = source
            .get("entities")
            .and_then(PyJson::as_arr)
            .map_or(&[][..], |a| a);
        let missions = source
            .get("missions")
            .and_then(PyJson::as_arr)
            .map_or(&[][..], |a| a);
        let content = source
            .get("content")
            .and_then(PyJson::as_arr)
            .map_or(&[][..], |a| a);
        let mut kind_counts: BTreeMap<String, i64> = BTreeMap::new();
        for row in entities {
            if let Some(k) = row.get("kind").and_then(PyJson::as_str) {
                *kind_counts.entry(k.to_owned()).or_insert(0) += 1;
            }
        }
        let mut geom_counts = BTreeMap::new();
        if let Some(geom) = source.get("geometry").and_then(PyJson::as_obj) {
            for (gk, gv) in geom {
                geom_counts.insert(
                    gk.clone(),
                    PyJson::Int(gv.as_arr().map_or(0, |a| a.len() as i64)),
                );
            }
        }
        let anim_resolved = source
            .get("geometry")
            .and_then(|g| g.get("animations"))
            .and_then(PyJson::as_arr)
            .map_or(0, |arr| {
                arr.iter()
                    .filter(|r| r.get("name").and_then(PyJson::as_str) != Some("NM"))
                    .count() as i64
            });
        receipts.insert(
            key.clone(),
            PyJson::obj([
                ("census_sha256", PyJson::Str(geometry::fingerprint(&raw))),
                ("source", src_meta.clone()),
                (
                    "animation_registry_sha256",
                    source
                        .get("animation_registry_sha256")
                        .cloned()
                        .unwrap_or(PyJson::Null),
                ),
                ("lvl_files", PyJson::Int(files.len() as i64)),
                ("lvl_files_sha256", PyJson::Str(file_digest(files))),
                ("entities", PyJson::Int(entities.len() as i64)),
                (
                    "entity_kinds",
                    PyJson::Obj(
                        kind_counts
                            .into_iter()
                            .map(|(k, v)| (k, PyJson::Int(v)))
                            .collect(),
                    ),
                ),
                ("missions", PyJson::Int(missions.len() as i64)),
                ("content", PyJson::Int(content.len() as i64)),
                ("geometry", PyJson::Obj(geom_counts)),
                ("animation_names_resolved", PyJson::Int(anim_resolved)),
                (
                    "errors",
                    source.get("errors").cloned().unwrap_or(PyJson::Arr(vec![])),
                ),
                (
                    "unmeasured",
                    source
                        .get("unmeasured")
                        .cloned()
                        .unwrap_or(PyJson::Obj(BTreeMap::new())),
                ),
            ]),
        );
        sources.insert(key, source);
    }

    let plat_order = |p: &str| match p {
        "ps2" => 0,
        "xbox" => 1,
        "pc" => 2,
        _ => 3,
    };
    let mut keys: Vec<String> = sources.keys().cloned().collect();
    keys.sort_by(|a, b| {
        let ga = sources[a]
            .get("source")
            .and_then(|s| s.get("game"))
            .and_then(PyJson::as_str)
            .unwrap_or("");
        let gb = sources[b]
            .get("source")
            .and_then(|s| s.get("game"))
            .and_then(PyJson::as_str)
            .unwrap_or("");
        let pa = sources[a]
            .get("source")
            .and_then(|s| s.get("platform"))
            .and_then(PyJson::as_str)
            .unwrap_or("");
        let pb = sources[b]
            .get("source")
            .and_then(|s| s.get("platform"))
            .and_then(PyJson::as_str)
            .unwrap_or("");
        ga.cmp(gb).then_with(|| plat_order(pa).cmp(&plat_order(pb)))
    });

    let mut comparisons: BTreeMap<String, PyJson> = BTreeMap::new();
    let mut summaries: BTreeMap<String, PyJson> = BTreeMap::new();
    for i in 0..keys.len() {
        for j in (i + 1)..keys.len() {
            let left_k = &keys[i];
            let right_k = &keys[j];
            if sources[left_k].get("source").and_then(|s| s.get("game"))
                != sources[right_k].get("source").and_then(|s| s.get("game"))
            {
                continue;
            }
            let pair = format!("{left_k}_vs_{right_k}");
            let comparison = census::compare(&sources[left_k], &sources[right_k])?;
            let mut summary = BTreeMap::new();
            if let Some(m) = comparison.as_obj() {
                for (k, v) in m {
                    if !matches!(v, PyJson::Obj(_) | PyJson::ObjOrd(_)) {
                        summary.insert(k.clone(), v.clone());
                    }
                }
            }
            for cat in [
                "entities",
                "properties",
                "missions",
                "mission_values",
                "mission_static_values",
                "content",
                "skies",
            ] {
                if let Some(sec) = comparison.get(cat) {
                    summary.insert(cat.to_owned(), stats(sec));
                }
            }
            summary.insert(
                "entity_kinds".into(),
                comparison
                    .get("entity_kinds")
                    .cloned()
                    .unwrap_or(PyJson::Obj(BTreeMap::new())),
            );
            let mut content_only = BTreeMap::new();
            for side in ["left_only", "right_only"] {
                let mut counts: BTreeMap<String, i64> = BTreeMap::new();
                if let Some(arr) = comparison
                    .get("content")
                    .and_then(|c| c.get(side))
                    .and_then(PyJson::as_arr)
                {
                    for r in arr {
                        if let Some(k) = r.get("kind").and_then(PyJson::as_str) {
                            *counts.entry(k.to_owned()).or_insert(0) += 1;
                        }
                    }
                }
                content_only.insert(
                    side.to_owned(),
                    PyJson::Obj(
                        counts
                            .into_iter()
                            .map(|(k, v)| (k, PyJson::Int(v)))
                            .collect(),
                    ),
                );
            }
            summary.insert("content_only_by_kind".into(), PyJson::Obj(content_only));

            let name_set = |k: &str| -> BTreeSet<(String, String)> {
                sources[k]
                    .get("content")
                    .and_then(PyJson::as_arr)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|r| {
                                let name = r.get("name").and_then(PyJson::as_str)?;
                                if name == "NM" {
                                    return None;
                                }
                                let kind = r.get("kind").and_then(PyJson::as_str)?;
                                Some((kind.to_owned(), name.to_owned()))
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let a_names = name_set(left_k);
            let b_names = name_set(right_k);
            summary.insert(
                "content_name_sets".into(),
                PyJson::obj([
                    (
                        "compared",
                        PyJson::Int(a_names.intersection(&b_names).count() as i64),
                    ),
                    (
                        "left_only_count",
                        PyJson::Int(a_names.difference(&b_names).count() as i64),
                    ),
                    (
                        "right_only_count",
                        PyJson::Int(b_names.difference(&a_names).count() as i64),
                    ),
                ]),
            );

            let mut geom_summary = BTreeMap::new();
            if let Some(gmap) = comparison.get("geometry").and_then(PyJson::as_obj) {
                for (gk, gv) in gmap {
                    geom_summary.insert(gk.clone(), stats(gv));
                }
            }
            summary.insert("geometry".into(), PyJson::Obj(geom_summary));
            if sources[left_k].get("geometry").is_some() {
                summary.insert(
                    "geometry_gate".into(),
                    geometry_gate(&sources[left_k], &sources[right_k]),
                );
            }
            summaries.insert(pair.clone(), PyJson::Obj(summary));
            comparisons.insert(pair, comparison);
        }
    }

    let mut height_docs = Vec::new();
    for p in heights {
        height_docs.push(PyJson::parse(&std::fs::read_to_string(p)?)?);
    }
    let mut shape_map = BTreeMap::new();
    for p in shapes {
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        let doc = PyJson::parse(&std::fs::read_to_string(p)?)?;
        shape_map.insert(stem, compact_shapes(&doc));
    }
    let mut terrain_map = BTreeMap::new();
    for p in terrain {
        let doc = PyJson::parse(&std::fs::read_to_string(p)?)?;
        let key = doc
            .get("comparison")
            .or_else(|| doc.get("game"))
            .and_then(PyJson::as_str)
            .ok_or_else(|| anyhow::anyhow!("missing terrain game/comparison key"))?
            .to_owned();
        let terrains = doc
            .get("terrains")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("missing terrains"))?;
        terrain_map.insert(key, terrains);
    }

    let mut largest = BTreeMap::new();
    for game in ["bf1", "bf2"] {
        largest.insert(
            game.to_owned(),
            PyJson::Arr(numeric_groups(&comparisons, game)?),
        );
    }

    Ok(PyJson::obj([
        ("schema", PyJson::Int(2)),
        ("tool_sha256", tool_hashes()?),
        ("sources", PyJson::Obj(receipts)),
        ("comparisons", PyJson::Obj(summaries)),
        ("sky_ranges", sky_ranges(&sources)),
        ("height_samples", height_rows(&height_docs)),
        ("collision_shapes", PyJson::Obj(shape_map)),
        ("terrain_play", PyJson::Obj(terrain_map)),
        ("largest_numeric_differences", PyJson::Obj(largest)),
    ]))
}

#[path = "report_doc.rs"]
mod doc;
#[cfg(test)]
pub use doc::py_fmt_g;
pub use doc::render_doc;

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut censuses: Vec<PathBuf> = Vec::new();
    let mut heights: Vec<PathBuf> = Vec::new();
    let mut shapes: Vec<PathBuf> = Vec::new();
    let mut terrain: Vec<PathBuf> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut update_doc: Option<PathBuf> = None;
    let mut receipt: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--heights" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    heights.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--shapes" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    shapes.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--terrain" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    terrain.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--out" => {
                i += 1;
                if i >= args.len() {
                    return usage("--out needs a value");
                }
                out = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "--update-doc" => {
                i += 1;
                if i >= args.len() {
                    return usage("--update-doc needs a value");
                }
                update_doc = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "--receipt" => {
                i += 1;
                if i >= args.len() {
                    return usage("--receipt needs a value");
                }
                receipt = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask version report CENSUS.json ... [--heights ...] [--shapes ...] [--terrain ...] --out OUT\n\
                     or:    cargo xtask version report --update-doc DOC --receipt RECEIPT"
                );
                return Ok(0);
            }
            s if s.starts_with('-') => return usage(format!("unknown flag {s}")),
            other => {
                censuses.push(PathBuf::from(other));
                i += 1;
            }
        }
    }

    if let Some(doc_path) = update_doc {
        let Some(receipt_path) = receipt else {
            return usage("--update-doc requires --receipt");
        };
        let m = PyJson::parse(&std::fs::read_to_string(&receipt_path)?)?;
        let text = std::fs::read_to_string(&doc_path)?;
        let updated = render_doc(&text, &m)?;
        std::fs::write(&doc_path, updated)?;
        return Ok(0);
    }

    let (false, Some(out)) = (censuses.is_empty(), out) else {
        return usage("give censuses and --out, or --update-doc and --receipt");
    };
    let result = generate(&censuses, &heights, &shapes, &terrain)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut text = result.dumps_sorted_indent(1)?;
    text.push('\n');
    std::fs::write(&out, text)?;
    Ok(0)
}
