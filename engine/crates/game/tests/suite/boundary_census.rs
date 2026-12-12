//! Card BNDY: what the boundary's countdown could catch on the baked maps. Every
//! unit outside counts down and dies (`Sim::tick_boundary`), so nothing a unit
//! spawns at, captures, boards or carries may stand outside: no capture post, CTF
//! flag, vehicle pad or turret, and no node of a spawn path (one a post names, or
//! any path named for spawning: a mode the bake does not lay out yet, such as BF2
//! CTF, names its posts' paths from layers not baked). Every baked layer is read
//! (Conquest, CTF, Hunt, campaign and the rest). Missing maps are skipped.
//!
//! An invisible control zone (`com_bldg_invisible_controlzone`) is a spawn-only
//! post: nobody captures or stands at the object itself, so only its spawn path is
//! tested. Two stand outside: bf2_fel1 `rep_forwardspawn` (campaign layer) and
//! bf2_kas2 `baserush` (the campaign's `kas2_gen-cp` layer); both paths are inside.
//!
//! Space (card BNDY2, 2026-12-11): the BF2 space maps have boundaries too. Their
//! hangar posts and pads, flags, the capital ships and their systems (base
//! `armedbuilding`, read as turrets here) and spawn paths are tested as on the
//! ground, and so is every nav hub of every baked plan: the hubs are where bots
//! walk, the hangars and the capital ships' interiors.

use core::boundary::Boundary;
use manifest::{Manifest, ManifestInstance};

const PROP_SPAWN_PATH: u32 = game::layout::PROP_SPAWN_PATH;

/// Known exceptions: (map, what, node), each allowed only while no baked post
/// names its path: the test fails once one does, and that mode's builder moves or
/// drops the node and sweeps the map for boundary deaths.
/// - bf2_fel1 `cp2spawnctf` node 19 stands 4.2 m outside, beside the corner of
///   Warning4 and Warning2 where bots already counted down (card BNDY2). No baked
///   post names it yet.
const ALLOWED: &[(&str, &str, Option<usize>)] = &[("bf2_fel1", "path cp2spawnctf", Some(19))];

/// Spawn-named paths outside the boundary that no post names, so nothing spawns
/// there. Hoth's `ProbeDroid_Spawn` (both games, 11 to 192 m out) is read by no
/// mission or code in the port; a mode that ever spawns units on it gives them
/// the countdown.
const UNREFERENCED_OUTSIDE: &[(&str, &str)] = &[
    ("bf1_bes1", "CP7SpawnPath"),
    ("bf2_geo1", "GeoSpawn3"),
    ("bf2_geo1", "GeoSpawn7"),
    ("bf1_hot1", "ProbeDroid_Spawn"),
    ("bf2_hot1", "ProbeDroid_Spawn"),
];

/// Space turrets outside that no baked mission loads: (map, what, why). Each is
/// allowed only while that holds; the test fails once a mission loads it.
/// - bf2_spa3 `rep_at8` stands 5.6 km west, past the boundary, in the
///   `spa3_c_turrets` layer, which no baked mission loads (the Assault loads
///   `kas` and `spa3_Obj`).
/// - bf2_spa4: seven CIS box turrets on a hull at z 1080 to 1375 stand past
///   `boundary`'s north edge. No mission is baked for spa4 (the disc ships its
///   campaign only); a bot crewing one would count down.
const INACTIVE_OUTSIDE: &[(&str, &str, &str)] = &[
    (
        "bf2_spa3",
        "turret rep_at8 (rep_bldg_moncal_roundturret)",
        "spa3_c_turrets",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_010 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_020 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_030 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_040 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_050 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_060 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
    (
        "bf2_spa4",
        "turret cis-mt_070 (cis_bldg_boxturret)",
        "bf2_spa4",
    ),
];

/// Does any baked mission name `needle` (a layer, or a map key as its file
/// name's start)?
fn a_mission_names(needle: &str) -> bool {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../missions");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let needle = needle.to_ascii_lowercase();
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        name.ends_with(".ron")
            && (name.starts_with(&format!("{needle}_"))
                || std::fs::read_to_string(e.path())
                    .is_ok_and(|t| t.to_ascii_lowercase().contains(&needle)))
    })
}

/// What kind of gameplay object an instance is, if one this census covers.
fn kind(m: &Manifest, inst: &ManifestInstance) -> Option<&'static str> {
    let class = inst.class.to_ascii_lowercase();
    let base = m
        .classes
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(&inst.class))
        .map(|c| c.base.to_ascii_lowercase())
        .unwrap_or_default();
    if class == "com_bldg_invisible_controlzone" {
        Some("spawn-only post")
    } else if class.contains("controlzone") || base == "commandpost" {
        Some("post")
    } else if class.contains("flag") || base == "flag" {
        Some("flag")
    } else if class.contains("vehicle_spawn") || base == "vehiclespawn" {
        Some("pad")
    } else if class.contains("turret") || base == "armedbuilding" {
        Some("turret")
    } else {
        None
    }
}

fn prop(inst: &ManifestInstance, key: u32) -> Option<&str> {
    inst.props
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.as_str())
}

/// Every object outside on one map, and the referenced spawn paths: rows of
/// (what, node, x, z).
fn outside_rows(m: &Manifest, b: &Boundary) -> Vec<(String, Option<usize>, f32, f32)> {
    let mut out = Vec::new();
    let mut spawn_paths: Vec<String> = Vec::new();
    let all = m
        .instances
        .iter()
        .chain(m.layers.iter().flat_map(|l| l.instances.iter()));
    for inst in all {
        let Some(k) = kind(m, inst) else {
            continue;
        };
        let [x, _, z] = inst.translation;
        if k != "spawn-only post" && b.outside(x, z) {
            out.push((format!("{k} {} ({})", inst.name, inst.class), None, x, z));
        }
        if let Some(p) = prop(inst, PROP_SPAWN_PATH) {
            if !spawn_paths.iter().any(|s| s.eq_ignore_ascii_case(p)) {
                spawn_paths.push(p.to_owned());
            }
        }
    }
    for p in &m.paths {
        let named = p.name.to_ascii_lowercase().contains("spawn");
        if named && !spawn_paths.iter().any(|s| s.eq_ignore_ascii_case(&p.name)) {
            spawn_paths.push(p.name.clone());
        }
    }
    if is_space(m) {
        let plans = m
            .nav
            .iter()
            .chain(m.layers.iter().filter_map(|l| l.nav.as_ref()))
            .filter_map(|n| n.plan.as_ref());
        let mut hubs = 0;
        for plan in plans {
            hubs += plan.hubs.len();
            for hub in &plan.hubs {
                let [x, _, z] = hub.pos;
                if b.outside(x, z) {
                    out.push((format!("hub {}", hub.name), None, x, z));
                }
            }
        }
        println!("{}: {hubs} nav hubs tested", m.map);
    }
    for name in &spawn_paths {
        let Some(path) = m.paths.iter().find(|p| p.name.eq_ignore_ascii_case(name)) else {
            continue;
        };
        for (i, (n, _)) in path.nodes.iter().enumerate() {
            if b.outside(n[0], n[2]) {
                out.push((format!("path {}", path.name), Some(i), n[0], n[2]));
            }
        }
    }
    out
}

/// A BF2 space map: its bake is named for SPA.
fn is_space(m: &Manifest) -> bool {
    m.source_game == "bf2" && m.map.to_ascii_lowercase().starts_with("spa")
}

fn referenced(m: &Manifest, name: &str) -> bool {
    m.instances
        .iter()
        .chain(m.layers.iter().flat_map(|l| l.instances.iter()))
        .any(|i| prop(i, PROP_SPAWN_PATH).is_some_and(|p| p.eq_ignore_ascii_case(name)))
}

#[test]
fn boundary_census_nothing_spawned_captured_or_boarded_stands_outside() {
    let root = game::assets::baked_root();
    let mut bad = Vec::new();
    let mut allowed_seen = Vec::new();
    let mut maps = 0;
    let mut space = 0;
    for (key, _, dir) in game::assets::discover_maps(&root) {
        let Ok(scene) = game::assets::load_scene(&dir) else {
            eprintln!("SKIP: {key} does not load");
            continue;
        };
        let m = &scene.manifest;
        let b = game::map_boundary::boundary(&key, &m.paths);
        if b.is_empty() {
            continue;
        }
        maps += 1;
        if is_space(m) {
            space += 1;
        }
        for (what, node, x, z) in outside_rows(m, &b) {
            let allowed = ALLOWED
                .iter()
                .any(|(map, w, n)| *map == key && what.eq_ignore_ascii_case(w) && *n == node)
                || UNREFERENCED_OUTSIDE.iter().any(|(map, name)| {
                    *map == key && what.eq_ignore_ascii_case(&format!("path {name}"))
                })
                || INACTIVE_OUTSIDE
                    .iter()
                    .any(|(map, w, _)| *map == key && what.eq_ignore_ascii_case(w));
            println!(
                "{key}: {what} node {node:?} at ({x:.1}, {z:.1}) outside{}",
                if allowed { " (allowed)" } else { "" }
            );
            if allowed {
                if what.eq_ignore_ascii_case("path cp2spawnctf") {
                    allowed_seen.push((key.clone(), what));
                }
            } else {
                bad.push(format!("{key}: {what} node {node:?} at ({x:.1}, {z:.1})"));
            }
        }
        for (_, what, node) in ALLOWED.iter().filter(|(map, _, _)| *map == key) {
            let Some(name) = what.strip_prefix("path ") else {
                continue;
            };
            if referenced(m, name) {
                bad.push(format!(
                    "{key}: {what} node {node:?} is allowed only while no post spawns there, \
                     and a baked post now names it: move or drop the node"
                ));
            }
        }
        for (_, what, needle) in INACTIVE_OUTSIDE.iter().filter(|(map, _, _)| *map == key) {
            if a_mission_names(needle) {
                bad.push(format!(
                    "{key}: {what} is allowed only while no mission loads it, and a baked \
                     mission now names {needle}: move it in or sweep the map"
                ));
            }
        }
        for (map, name) in UNREFERENCED_OUTSIDE.iter().filter(|(map, _)| *map == key) {
            let path = m
                .paths
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(name))
                .unwrap_or_else(|| panic!("{map}: no path {name}"));
            assert!(
                path.nodes.iter().any(|(n, _)| b.outside(n[0], n[2])),
                "{map}: {name} is no longer outside"
            );
            assert!(
                !referenced(m, name),
                "{map}: {name} is now a post's spawn path"
            );
        }
    }
    if maps == 0 {
        eprintln!("SKIP: no baked map with a boundary");
        return;
    }
    println!("{maps} maps with a boundary, {space} of them space");
    assert!(bad.is_empty(), "outside the boundary:\n{}", bad.join("\n"));
    if game::assets::discover_maps(&root)
        .iter()
        .any(|(k, _, _)| k == "bf2_fel1")
    {
        assert!(
            !allowed_seen.is_empty(),
            "bf2_fel1's allowed node is back inside: drop it"
        );
    }
}
