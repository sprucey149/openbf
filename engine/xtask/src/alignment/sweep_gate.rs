//! Regression gate tables, validator, and CLI for alignment sweep
//! (split from sweep.rs; port of scripts/render_alignment_sweep.py).

use crate::alignment::collision_check::REQUIRED_MAPS;
use crate::alignment::probe::{json_to_vec3, set_field, MARGIN_M};
use crate::alignment::scene::Scene;
use crate::alignment::surface::Vec3;
use crate::alignment::sweep::{
    sweep_objects, sweep_terrain, sweep_vehicles, SCENE_WITNESSES, SWEEP_METHOD,
};
use crate::util;
use crate::version::py_json::PyJson;
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;

pub const GATE_MAPS: &[&str] = &["bf1_bes2", "bf1_hot1", "bf2_pol1", "bf1_rhn2", "bf2_fel1"];
pub const GATE_CEILING_M: f64 = 0.25;
pub const GATE_SLACK_M: f64 = 0.05;

pub const GATE_NEAR_LIMITS: &[((&str, &str), f64)] = &[
    (("bf1_rhn2", "rhn_bldg_ruin_13"), 0.01),
    (("bf1_rhn2", "rhn_bldg_wall_facade_pillar_h3a"), 0.01),
    (("bf1_rhn2", "rhn_bldg_look_out2"), 0.08),
    (("bf2_fel1", "fel1_bldg_bladder"), 0.15),
];

pub const GATE_MAP_SLACK_M: &[(&str, f64)] = &[("bf1_rhn2", 0.005), ("bf2_fel1", 0.005)];

pub type GateKnownRow = (
    (&'static str, &'static str, &'static str),
    (f64, &'static str),
);
pub const GATE_KNOWN: &[GateKnownRow] = &[
    (
        ("xbox", "bf1_bes2", "bes2_bldg_mall"),
        (
            0.477,
            "donor draws faces off its collision (Xbox) and its PC LOWD leaves the floor undrawn",
        ),
    ),
    (
        ("xbox", "bf1_bes2", "com_item_healthrecharge"),
        (
            0.615,
            "donor health-droid LOWD stand-in is larger than PS2 LOWD",
        ),
    ),
    (
        ("xbox", "bf1_hot1", "com_item_healthrecharge"),
        (
            0.615,
            "donor health-droid LOWD stand-in is larger than PS2 LOWD",
        ),
    ),
    (
        ("xbox", "bf1_hot1", "hoth_bldg_corridor_natural"),
        (0.709, "donor rock faces off collision; partial alpha"),
    ),
    (
        ("xbox", "bf1_hot1", "hoth_bldg_hangar_entry"),
        (9.116, "donor LOWD extends 19 m past PS2 LOWD into the hill"),
    ),
    (
        ("xbox", "bf1_hot1", "hoth_bldg_large_hangars"),
        (
            16.109,
            "donor has no LOWD; its primary model is drawn where PS2 draws a 50-face LOWD",
        ),
    ),
    (
        ("xbox", "bf1_hot1", "hoth_bldg_tunnel_exit"),
        (1.727, "donor LOWD faces off collision"),
    ),
    (
        ("xbox", "bf1_hot1", "hoth_prop_trench_short"),
        (0.550, "donor trench faces off collision"),
    ),
    (
        ("xbox", "bf1_hot1", "hoth_prop_trench_turrets"),
        (0.266, "donor trench faces off collision"),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_chamber_exit"),
        (3.225, "PC LOWD is a 1008-face cluster spanning neighbours"),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_chamber_shaft"),
        (0.909, "PC shaft draws faces off collision"),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_courtyard_overlook"),
        (0.399, "PC overlook leaves collision undrawn"),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_mall"),
        (
            3.836,
            "donor draws faces off its collision (Xbox) and its PC LOWD leaves the floor undrawn",
        ),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_sidewalk"),
        (0.374, "PC sidewalk draws faces off collision"),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_skyway_ramp"),
        (0.298, "PC ramp draws faces off collision"),
    ),
    (
        ("pc1", "bf1_bes2", "bes2_bldg_square_bot2"),
        (1.030, "PC square draws a face 1 m off collision"),
    ),
    (
        ("pc1", "bf1_bes2", "com_item_healthrecharge"),
        (
            0.599,
            "donor health-droid LOWD stand-in is larger than PS2 LOWD",
        ),
    ),
    (
        ("pc1", "bf1_hot1", "com_item_healthrecharge"),
        (
            0.599,
            "donor health-droid LOWD stand-in is larger than PS2 LOWD",
        ),
    ),
    (
        ("pc1", "bf1_hot1", "hoth_bldg_corridor_natural"),
        (0.709, "donor rock faces off collision; partial alpha"),
    ),
    (
        ("pc1", "bf1_hot1", "hoth_bldg_hangar_entry"),
        (9.115, "donor LOWD extends 19 m past PS2 LOWD into the hill"),
    ),
    (
        ("pc1", "bf1_hot1", "hoth_bldg_large_hangars"),
        (
            16.109,
            "donor has no LOWD; its primary model is drawn where PS2 draws a 50-face LOWD",
        ),
    ),
    (
        ("pc1", "bf1_hot1", "hoth_bldg_tunnel_exit"),
        (1.726, "donor LOWD faces off collision"),
    ),
    (
        ("pc1", "bf1_hot1", "hoth_prop_trench_short"),
        (0.550, "donor trench faces off collision"),
    ),
    (
        ("pc1", "bf1_hot1", "hoth_prop_trench_turrets"),
        (0.266, "donor trench faces off collision"),
    ),
    (
        ("xbox", "bf1_rhn2", "com_item_healthrecharge"),
        (
            0.615,
            "donor health-droid distant stand-in differs from PS2 LOWD",
        ),
    ),
    (
        ("pc1", "bf1_rhn2", "com_item_healthrecharge"),
        (
            0.600,
            "donor health-droid distant stand-in differs from PS2 LOWD",
        ),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_look_out"),
        (0.889, "remaining near wall and upper debris mismatch"),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_look_out"),
        (0.890, "remaining near wall and upper debris mismatch"),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_ruin_14"),
        (0.384, "remaining donor wall shape mismatch"),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_ruin_14"),
        (0.384, "remaining donor wall shape mismatch"),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_ruin_rotunda"),
        (
            1.037,
            "near wall mismatch and full donor art compared with PS2 LOWD",
        ),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_ruin_rotunda"),
        (
            1.037,
            "near wall mismatch and full donor art compared with PS2 LOWD",
        ),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_ruin_rotunda_upper"),
        (1.260, "full donor art compared with PS2 LOWD"),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_ruin_rotunda_upper"),
        (1.260, "full donor art compared with PS2 LOWD"),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_statue_alcove"),
        (0.461, "full donor art compared with PS2 LOWD"),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_statue_alcove"),
        (0.461, "full donor art compared with PS2 LOWD"),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_look_out2"),
        (
            0.400,
            "full donor art compared with PS2 LOWD; near limit remains .080 m",
        ),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_look_out2"),
        (
            0.606,
            "full donor art compared with PS2 LOWD; near limit remains .080 m",
        ),
    ),
    (
        ("xbox", "bf1_rhn2", "rhn_bldg_wall_facade_pillar_l"),
        (0.251, "remaining distant-model drawing residual"),
    ),
    (
        ("pc1", "bf1_rhn2", "rhn_bldg_wall_facade_pillar_l"),
        (0.251, "remaining distant-model drawing residual"),
    ),
    (
        ("xbox", "bf2_fel1", "fel1_bldg_segmented"),
        (0.692, "unrepaired donor drawing residual"),
    ),
    (
        ("pc1", "bf2_fel1", "fel1_bldg_segmented"),
        (0.692, "unrepaired donor drawing residual"),
    ),
    (
        ("xbox", "bf2_fel1", "fel1_bldg_red_bush"),
        (0.600, "unrepaired donor drawing residual"),
    ),
    (
        ("pc1", "bf2_fel1", "fel1_bldg_red_bush"),
        (0.600, "unrepaired donor drawing residual"),
    ),
    (
        ("xbox", "bf2_fel1", "fel1_bldg_mtn_accessorytall"),
        (2.182, "unrepaired donor drawing residual"),
    ),
    (
        ("pc1", "bf2_fel1", "fel1_bldg_mtn_accessorytall"),
        (2.182, "unrepaired donor drawing residual"),
    ),
];

pub const GATE_UNMEASURED: &[((&str, &str, &str), &str)] = &[
    (
        ("pc1", "bf1_bes2", "building_tower20"),
        "PC placement record lacks PS2 prop 4137097213 (\"W\")",
    ),
    (
        ("pc1", "bf1_bes2", "chamber entry"),
        "PC placement record lacks PS2 prop 4137097213",
    ),
];

pub fn gate_problems(
    report: &PyJson,
    ceiling: f64,
    known: &HashMap<(String, String, String), (f64, String)>,
    unmeasured: &HashMap<(String, String, String), String>,
    slack: f64,
) -> Vec<String> {
    let mut problems = Vec::new();
    for row in report.get("maps").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        let src = row.get("source").and_then(|v| v.as_str()).unwrap_or("");
        let map = row.get("map").and_then(|v| v.as_str()).unwrap_or("");
        let objects = row.get("objects").unwrap_or(&PyJson::Null);
        if let Some(err) = objects
            .get("error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            problems.push(format!("{src} {map} objects unmeasured: {err}"));
            continue;
        }
        let mut worst: BTreeMap<String, (f64, Vec3)> = BTreeMap::new();
        let mut near_worst: BTreeMap<String, f64> = BTreeMap::new();
        for w in objects
            .get("witnesses")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            let geom = w.get("geometry").and_then(|v| v.as_str()).unwrap_or("");
            let se = w
                .get("scene_extra_m")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let in_play = w
                .get("in_playable_boundary")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let buried = w
                .get("below_all_ps2_terrain")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let ia = w
                .get("instant_action")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if w.get("state").and_then(|v| v.as_str()) == Some("model") {
                if let Some(&(_, lim)) = GATE_NEAR_LIMITS
                    .iter()
                    .find(|&&((m, g), _)| m == map && g == geom)
                {
                    if se > lim && in_play && !buried && ia {
                        let e = near_worst.entry(geom.to_string()).or_insert(0.0);
                        if se > *e {
                            *e = se;
                        }
                    }
                }
            }
            if se > ceiling && in_play && !buried && ia {
                let world = w.get("world").and_then(json_to_vec3).unwrap_or([0.0; 3]);
                let cur = worst.get(geom).map(|&(v, _)| v).unwrap_or(0.0);
                if se > cur {
                    worst.insert(geom.to_string(), (se, world));
                }
            }
        }
        for (g, v) in near_worst {
            let lim = GATE_NEAR_LIMITS
                .iter()
                .find(|&&((m, gg), _)| m == map && gg == g)
                .map(|&(_, l)| l)
                .unwrap_or(0.0);
            problems.push(format!(
                "{src} {map} {g} near {v:.3} m, past its repaired {lim:.3} m limit"
            ));
        }
        let map_slack = GATE_MAP_SLACK_M
            .iter()
            .find(|&&(m, _)| m == map)
            .map(|&(_, s)| s)
            .unwrap_or(slack);
        for (g, (v, at)) in worst {
            let at_fmt = format!(
                "[{}, {}, {}]",
                (at[0] * 1000.0).round() / 1000.0,
                (at[1] * 1000.0).round() / 1000.0,
                (at[2] * 1000.0).round() / 1000.0
            );
            match known.get(&(src.to_string(), map.to_string(), g.clone())) {
                None => problems.push(format!("{src} {map} {g} {v:.3} m at {at_fmt}")),
                Some(&(listed_v, _)) if v > listed_v + map_slack => problems.push(format!(
                    "{src} {map} {g} {v:.3} m at {at_fmt}, past its listed {listed_v:.3} m"
                )),
                _ => {}
            }
        }
        let side = objects.get("provider_unknown").unwrap_or(&PyJson::Null);
        let groups: [(&str, &[PyJson]); 3] = [
            (
                "placement",
                objects
                    .get("unknown")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[]),
            ),
            (
                "reference drawing",
                side.get("reference")
                    .and_then(|v| v.as_arr())
                    .unwrap_or(&[]),
            ),
            (
                "source drawing",
                side.get("source").and_then(|v| v.as_arr()).unwrap_or(&[]),
            ),
        ];
        for (kind, rows_u) in groups {
            for u in rows_u {
                let name = u
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| u.get("geometry").and_then(|v| v.as_str()))
                    .unwrap_or("");
                if kind == "placement"
                    && unmeasured.contains_key(&(
                        src.to_string(),
                        map.to_string(),
                        name.to_string(),
                    ))
                {
                    continue;
                }
                let id_str = u
                    .get("identity")
                    .and_then(|v| v.dumps_compact().ok())
                    .unwrap_or_else(|| "None".to_string());
                let reason = u.get("reason").and_then(|v| v.as_str()).unwrap_or("");
                problems.push(format!(
                    "{src} {map} {kind} {name} {id_str} unmeasured: {reason}"
                ));
            }
        }
        let terrain = row.get("terrain").unwrap_or(&PyJson::Null);
        if let Some(err) = terrain
            .get("error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            problems.push(format!("{src} {map} terrain unmeasured: {err}"));
        } else if let Some(we) = terrain.get("worst_excess_m").and_then(|v| v.as_f64()) {
            if we > ceiling {
                let at_s = terrain
                    .get("worst_at")
                    .and_then(|v| v.dumps_compact().ok())
                    .unwrap_or_else(|| "None".to_string());
                problems.push(format!("{src} {map} terrain {we:.3} m at {at_s}"));
            }
        }
    }
    problems
}

pub fn default_gate_known() -> HashMap<(String, String, String), (f64, String)> {
    GATE_KNOWN
        .iter()
        .map(|&((s, m, g), (v, r))| {
            (
                (s.to_string(), m.to_string(), g.to_string()),
                (v, r.to_string()),
            )
        })
        .collect()
}

pub fn default_gate_unmeasured() -> HashMap<(String, String, String), String> {
    GATE_UNMEASURED
        .iter()
        .map(|&((s, m, n), r)| ((s.to_string(), m.to_string(), n.to_string()), r.to_string()))
        .collect()
}

pub fn run_sweep(args: Vec<String>) -> Result<i32> {
    let mut reference: Option<PathBuf> = None;
    let mut raw_cases: Vec<String> = Vec::new();
    let mut maps: Vec<String> = Vec::new();
    let mut samples = 64usize;
    let mut no_vehicles = false;
    let mut out: Option<PathBuf> = None;
    let mut gate = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "usage: cargo xtask alignment sweep --reference DIR --case NAME=ASSETS [--map MAP] [--samples N] [--no-vehicles] [--gate] --out FILE"
                );
                return Ok(0);
            }
            "--reference" if i + 1 < args.len() => {
                reference = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--case" if i + 1 < args.len() => {
                raw_cases.push(args[i + 1].clone());
                i += 2;
            }
            "--map" if i + 1 < args.len() => {
                maps.push(args[i + 1].clone());
                i += 2;
            }
            "--samples" if i + 1 < args.len() => {
                samples = args[i + 1].parse::<usize>()?;
                i += 2;
            }
            "--no-vehicles" => {
                no_vehicles = true;
                i += 1;
            }
            "--gate" => {
                gate = true;
                i += 1;
            }
            "--out" if i + 1 < args.len() => {
                out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            other => return util::usage(format!("unknown argument {other}")),
        }
    }
    let (Some(ref_dir), Some(out_path)) = (reference, out) else {
        return util::usage("--reference and --out are required");
    };
    if raw_cases.is_empty() {
        return util::usage("at least one --case NAME=ASSETS is required");
    }
    if gate {
        if !maps.is_empty() {
            return util::usage("--gate measures its own maps");
        }
        maps = GATE_MAPS.iter().map(|s| (*s).to_string()).collect();
    }
    let mut cases = Vec::new();
    for raw in &raw_cases {
        let Some((name, folder)) = raw.split_once('=') else {
            return util::usage("each case must be NAME=ASSETS");
        };
        if name.is_empty() || folder.is_empty() {
            return util::usage("each case must be NAME=ASSETS");
        }
        cases.push((name.to_string(), PathBuf::from(folder)));
    }
    let map_list: Vec<String> = if maps.is_empty() {
        REQUIRED_MAPS.iter().map(|s| (*s).to_string()).collect()
    } else {
        maps.clone()
    };
    let mut cases_map = Vec::new();
    let mut map_rows = Vec::new();
    let mut vehicles = Vec::new();

    for (name, folder) in &cases {
        let resolved = fs::canonicalize(folder)
            .unwrap_or_else(|_| folder.clone())
            .to_string_lossy()
            .into_owned();
        cases_map.push((name.clone(), PyJson::Str(resolved)));
        for key in &map_list {
            let objects = match (
                Scene::load(&ref_dir, key, true),
                Scene::load(folder, key, false),
            ) {
                (Ok(mut rs), Ok(mut ss)) => match sweep_objects(&mut rs, &mut ss, samples) {
                    Ok(v) => v,
                    Err(e) => PyJson::obj_ord([("error", PyJson::Str(e.to_string()))]),
                },
                (Err(e), _) | (_, Err(e)) => {
                    PyJson::obj_ord([("error", PyJson::Str(e.to_string()))])
                }
            };
            let terrain = sweep_terrain(&ref_dir, folder, key);
            let n_wit = objects
                .get("witnesses")
                .and_then(|v| v.as_arr())
                .map_or(0, |a| a.len());
            // Python print() of the raw value: 0.0, None, inf.
            let w_exc = crate::alignment::pynum::py_str(terrain.get("worst_excess_m"));
            println!("{name} {key} {n_wit} {w_exc}");
            map_rows.push(PyJson::obj_ord([
                ("source", PyJson::Str(name.clone())),
                ("map", PyJson::Str(key.clone())),
                ("objects", objects),
                ("terrain", terrain),
            ]));
        }
        if !no_vehicles {
            for mut v in sweep_vehicles(&ref_dir, folder, samples)? {
                set_field(&mut v, "source", PyJson::Str(name.clone()));
                vehicles.push(v);
            }
        }
    }

    let ref_resolved = fs::canonicalize(&ref_dir)
        .unwrap_or_else(|_| ref_dir.clone())
        .to_string_lossy()
        .into_owned();
    let mut report = PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("method", PyJson::Str(SWEEP_METHOD.to_string())),
        ("margin_m", PyJson::Float(MARGIN_M)),
        ("samples_per_surface", PyJson::Int(samples as i64)),
        (
            "scene_witnesses_per_state",
            PyJson::Int(SCENE_WITNESSES as i64),
        ),
        ("reference", PyJson::Str(ref_resolved)),
        (
            "instrument_sha256",
            PyJson::Str(crate::alignment::probe::instrument_sha256(&[
                include_bytes!("sweep.rs"),
                include_bytes!("sweep_gate.rs"),
            ])),
        ),
        (
            "scope",
            PyJson::Str(
                if !maps.is_empty() {
                    "diagnostic map selection"
                } else {
                    "all catalog maps"
                }
                .to_string(),
            ),
        ),
        (
            "coverage",
            PyJson::Str(
                "sampled; scene composition at rest; no camera, walking-route or all-pose claim"
                    .to_string(),
            ),
        ),
        ("cases", PyJson::ObjOrd(cases_map)),
        ("maps", PyJson::Arr(map_rows)),
        ("vehicles", PyJson::Arr(vehicles)),
    ]);

    let mut gate_failed = false;
    if gate {
        let known_map = default_gate_known();
        let unm_map = default_gate_unmeasured();
        let probs = gate_problems(&report, GATE_CEILING_M, &known_map, &unm_map, GATE_SLACK_M);
        for p in &probs {
            println!("offender: {p}");
        }
        gate_failed = !probs.is_empty();
        let gate_obj = PyJson::obj_ord([
            ("ceiling_m", PyJson::Float(GATE_CEILING_M)),
            ("slack_m", PyJson::Float(GATE_SLACK_M)),
            (
                "near_limits",
                PyJson::Arr(
                    GATE_NEAR_LIMITS
                        .iter()
                        .map(|&((m, g), v)| {
                            PyJson::Arr(vec![
                                PyJson::Str(m.to_string()),
                                PyJson::Str(g.to_string()),
                                PyJson::Float(v),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "map_slack_m",
                PyJson::ObjOrd(
                    GATE_MAP_SLACK_M
                        .iter()
                        .map(|&(m, s)| (m.to_string(), PyJson::Float(s)))
                        .collect(),
                ),
            ),
            (
                "known",
                PyJson::Arr(
                    GATE_KNOWN
                        .iter()
                        .map(|&((s, m, g), (v, r))| {
                            PyJson::Arr(vec![
                                PyJson::Str(s.to_string()),
                                PyJson::Str(m.to_string()),
                                PyJson::Str(g.to_string()),
                                PyJson::Float(v),
                                PyJson::Str(r.to_string()),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "unmeasured",
                PyJson::Arr(
                    GATE_UNMEASURED
                        .iter()
                        .map(|&((s, m, n), why)| {
                            PyJson::Arr(vec![
                                PyJson::Str(s.to_string()),
                                PyJson::Str(m.to_string()),
                                PyJson::Str(n.to_string()),
                                PyJson::Str(why.to_string()),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "problems",
                PyJson::Arr(probs.into_iter().map(PyJson::Str).collect()),
            ),
        ]);
        set_field(&mut report, "gate", gate_obj);
    }

    if let Some(p) = out_path.parent() {
        if !p.as_os_str().is_empty() {
            fs::create_dir_all(p)?;
        }
    }
    fs::write(
        &out_path,
        format!("{}\n", report.dumps_indent_allow_nan(1)?),
    )?;
    Ok(i32::from(gate_failed))
}
