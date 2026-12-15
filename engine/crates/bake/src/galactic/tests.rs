//! P1 acceptance (`analysis/plan/GALACTIC_CONQUEST.md` §7). Tests that need the player's
//! extracted copy skip when it is absent.

use super::*;
use manifest::galactic::{apply_overlay, site_links, site_tags, BodyKind, GalaxyDef, Site};

const PS2_SHELL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../extracted/bf2/lvl/DATA/_LVL_PS2/SHELL.LVL"
);
const XBOX_SHELL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../extracted/xbox_bf2/shell.lvl"
);
const PC_SHELL: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../PC_swbf2_exe/Star Wars Battlefront II Classic/GameData/data/_lvl_pc/shell.lvl"
);
const MISSIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions");
/// The baked galaxy scene the scene-name check reads.
const GAL1: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets_baked/bf2_gal1");
/// The Instant Action catalog's own map lists, read from its source so the two cannot drift.
const CATALOG: &str = include_str!("../../../ui/src/shell/catalog.rs");

fn read(path: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok();
    if bytes.is_none() {
        eprintln!("skipped: {path} is not present");
    }
    bytes
}

fn scene() -> Option<SceneNames> {
    let scene = SceneNames::read(Path::new(GAL1)).ok();
    if scene.is_none() {
        eprintln!("skipped: {GAL1} is not baked");
    }
    scene
}

fn ps2_galaxy() -> Option<GalaxyDef> {
    let bytes = read(PS2_SHELL)?;
    Some(build(&bytes, &scene()?).expect("PS2 galaxy").0)
}

/// The map codes of one of the catalog's `const <name>: [...]` tables.
fn catalog_codes(name: &str) -> Vec<String> {
    let start = CATALOG
        .find(&format!("const {name}:"))
        .unwrap_or_else(|| panic!("catalog has no {name}"));
    let body = &CATALOG[start..];
    let end = body.find("];").expect("table end");
    let mut out = Vec::new();
    for line in body[..end].lines() {
        let line = line.trim();
        let rest = line
            .strip_prefix("(\"")
            .or_else(|| (line.starts_with('"') && line.ends_with("\",")).then(|| &line[1..]));
        if let Some(rest) = rest {
            if let Some(code) = rest.split('"').next() {
                if code.len() == 4 && code.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    out.push(code.to_owned());
                }
            }
        }
    }
    out
}

#[test]
fn openbf_layer_parses_and_names_every_card_and_bonus_once() {
    let layer = openbf_layer().unwrap();
    assert_eq!(layer.card_costs.len(), 9);
    assert_eq!(
        layer.bonuses.len(),
        10,
        "the nine carded bonuses and sensor_array"
    );
    assert!(layer.bonuses.contains_key("sensor_array"));
    assert_eq!(layer.scenario_names.len(), 4);
}

#[test]
fn ps2_stock_tables_match_the_plan() {
    let Some(bytes) = read(PS2_SHELL) else { return };
    let scripts = shell_scripts(&bytes).unwrap();
    let stock = read_stock(&scripts).unwrap();
    validate_stock(&stock).unwrap();
    let cw = &stock.eras["cw"];
    let gcw = &stock.eras["gcw"];
    let planets = |e: &EraStock| {
        e.planet_values
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(
        planets(cw),
        "cor dag fel geo kam kas mus myg nab pol tat uta yav"
    );
    assert_eq!(
        planets(gcw),
        "cor dag end fel hot kas mus myg nab pol tat uta yav"
    );
    let pairs = |e: &EraStock| {
        let mut set = BTreeSet::new();
        for (a, list) in &e.destinations {
            for b in list {
                set.insert(if a < b {
                    (a.clone(), b.clone())
                } else {
                    (b.clone(), a.clone())
                });
            }
        }
        set.len()
    };
    assert_eq!((pairs(cw), pairs(gcw)), (34, 38));
    // The one-way lane: star17 lists star15, star15 does not list star17.
    assert!(cw.destinations["star17"].contains(&"star15".to_owned()));
    assert!(!cw.destinations["star15"].contains(&"star17".to_owned()));
    let v = |e: &EraStock, p: &str| {
        let s = e.planet_values[p];
        (s.victory, s.defeat, s.turn)
    };
    assert_eq!(v(cw, "kam"), (100, 35, 10));
    assert_eq!(v(gcw, "end"), (100, 35, 10));
    assert_eq!(v(cw, "uta"), (60, 20, 3));
    assert_eq!(v(gcw, "yav"), (60, 20, 3));
    assert_eq!(v(gcw, "uta"), (50, 20, 3));
    assert_eq!(cw.space_value, (30, 10));
    assert_eq!(cw.team_code[&1], "rep");
    assert_eq!(gcw.team_code[&2], "imp");
    assert_eq!(
        (cw.bases[&1].as_str(), cw.bases[&2].as_str()),
        ("kam", "geo")
    );
    assert_eq!(
        (gcw.bases[&1].as_str(), gcw.bases[&2].as_str()),
        ("hot", "end")
    );
    assert_eq!(cw.starts[&1], ["cor", "kam", "nab"]);
    assert_eq!(gcw.starts[&2], ["end", "cor", "mus"]);
    assert_eq!(cw.planet_missions["kas"], "kas2c_con");
    assert_eq!(gcw.planet_missions["hot"], "hot1g_con");
    assert_eq!(cw.space_missions, ["spa3c_ass", "spa6c_ass", "spa7c_ass"]);
    assert_eq!(gcw.space_missions, ["spa1g_ass", "spa8g_ass", "spa9g_ass"]);
    assert_eq!(cw.fleet_classes[&1], "gal_prp_assaultship");
    assert_eq!(gcw.fleet_classes[&2], "gal_prp_stardestroyer");
    assert!(cw.deleted.contains(&"tantive".to_owned()));
    let holds = |id: &str| {
        let s = &stock.scenarios[id];
        let mut h: Vec<_> = s
            .planet_team
            .iter()
            .filter(|(_, t)| **t == s.human_team)
            .map(|(p, _)| p.as_str())
            .collect();
        h.sort_unstable();
        (
            s.era.clone(),
            stock.eras[&s.era].team_code[&s.human_team].clone(),
            h.join(" "),
        )
    };
    assert_eq!(
        holds("all"),
        ("gcw".into(), "all".into(), "dag hot yav".into())
    );
    assert_eq!(
        holds("cis"),
        ("cw".into(), "cis".into(), "geo mus uta".into())
    );
    assert_eq!(
        holds("rep"),
        ("cw".into(), "rep".into(), "cor kam nab".into())
    );
    assert_eq!(
        holds("imp"),
        ("gcw".into(), "imp".into(), "cor end mus".into())
    );
    let cards: Vec<_> = stock.cards.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        cards,
        [
            "adrenaline",
            "reinforcement",
            "defense_grid",
            "bacta_refinery",
            "supply_cache",
            "advanced_armor",
            "espionage",
            "blaster_amplification",
            "leadership"
        ]
    );
    assert_eq!(stock.cards[0].bonus, "energy_boost");
    assert_eq!(stock.units["officer"], 180);
    assert_eq!(stock.units["marine"], 80);
    assert_eq!(stock.fleet_costs.len(), 14);
    assert_eq!(stock.fleet_costs[13], 1300);
    assert_eq!(stock.start_credits, 100);
    assert_eq!(
        stock.ai,
        AiTuning {
            turn_count: 5,
            fleet_score: 15,
            enemy_value_scale_permille: 500,
            threat_scale_permille: 500,
            aggression_permille: 1000,
        }
    );
}

#[test]
fn merged_galaxy_has_every_map_once_and_the_planned_lanes() {
    let Some(def) = ps2_galaxy() else { return };
    let bodies = def
        .bodies
        .values()
        .filter(|b| b.kind != BodyKind::Star)
        .count();
    let stars = def
        .bodies
        .values()
        .filter(|b| b.kind == BodyKind::Star)
        .count();
    assert_eq!((bodies, stars), (18, 12));
    let sites: Vec<&Site> = def.bodies.values().flat_map(|b| b.sites.values()).collect();
    let count = |r: SiteRole| sites.iter().filter(|s| s.role == r).count();
    assert_eq!(
        (
            sites.len(),
            count(SiteRole::Ground),
            count(SiteRole::Orbital),
            count(SiteRole::Space)
        ),
        (40, 33, 1, 6)
    );

    // Coverage: every catalog map is exactly one site.
    for (game, table, n) in [("bf1", "BF1_MAPS", 16), ("bf2", "BF2_MAPS", 24)] {
        let codes = catalog_codes(table);
        assert_eq!(codes.len(), n, "{table}");
        for code in codes {
            let hits = sites
                .iter()
                .filter(|s| s.map.game == game && s.map.code == code)
                .count();
            assert_eq!(hits, 1, "{game} {code}");
        }
    }
    // Every space map is a bound site, so the six-map pool reaches all of them in both eras.
    let space: BTreeSet<_> = sites
        .iter()
        .filter(|s| s.role == SiteRole::Space)
        .map(|s| s.map.code.as_str())
        .collect();
    assert_eq!(
        space.into_iter().collect::<Vec<_>>(),
        ["spa1", "spa3", "spa6", "spa7", "spa8", "spa9"]
    );

    // Lanes: 49 in all, 42 every era, 4 CW only, 3 GCW only; CW plays 46, GCW 45.
    let only = |e: &str| {
        def.lanes
            .iter()
            .filter(|l| l.eras == LaneEras::Only(vec![e.to_owned()]))
            .map(|l| format!("{}-{}", l.a, l.b))
            .collect::<Vec<_>>()
    };
    assert_eq!(def.lanes.len(), 49);
    assert_eq!(
        def.lanes.iter().filter(|l| l.eras == LaneEras::All).count(),
        42
    );
    assert_eq!(
        only("cw"),
        ["cor-myg", "pol-star02", "star02-star20", "star15-star17"]
    );
    assert_eq!(
        only("gcw"),
        ["star07-star10", "star10-star12", "star10-tat"]
    );
    assert_eq!(era_lanes(&def, "cw", &[]).len(), 46);
    assert_eq!(era_lanes(&def, "gcw", &[]).len(), 45);
    let mut sorted = def.lanes.clone();
    sorted.sort();
    assert_eq!(sorted, def.lanes, "lanes are written sorted");
    assert!(def.lanes.iter().all(|l| l.a < l.b));

    // Base distances stay the originals'.
    assert_eq!(hops(&def, "gcw", &[], "hot", "end"), Some(9));
    assert_eq!(hops(&def, "cw", &[], "geo", "kam"), Some(2));

    // Bases, scenarios and grouped sites.
    assert_eq!(def.eras["gcw"].bases["all"], "bf2.hot1");
    assert_eq!(def.eras["gcw"].bases["imp"], "bf2.end1");
    assert_eq!(def.eras["cw"].bases["rep"], "bf2.kam1");
    assert_eq!(def.eras["cw"].bases["cis"], "bf2.geo1");
    assert_eq!(def.scenarios["all"].holds, ["dag", "hot", "yav"]);
    assert_eq!(def.scenarios["imp"].name_key, "ifs.meta.Configs.4");
    let tat = &def.bodies["tat"];
    assert_eq!(tat.sites.len(), 6);
    assert_eq!(
        tat.sites["bf2.tan1"].marker,
        SiteMarker::Entity("tantive".into())
    );
    assert_eq!(
        site_links(tat, "bf2.tan1"),
        ["bf1.tat1", "bf1.tat2", "bf2.tat2", "bf2.tat3"]
    );
    assert_eq!(
        site_links(tat, "bf1.tat1"),
        ["bf1.tat2", "bf2.tan1", "bf2.tat3"]
    );
    assert!(site_links(tat, "bf2.spa9").is_empty());
    assert_eq!(site_links(&def.bodies["bes"], "bf1.bes1"), ["bf1.bes2"]);
    // Derived data is not stored: no site sets its own links or tags in openbf's layer.
    let all_sites = || def.bodies.values().flat_map(|b| b.sites.values());
    assert!(all_sites().all(|s| s.links.is_none() && s.tags.is_empty()));
    assert_eq!(tat.sky_world, "tat");
    assert_eq!(def.bodies["bes"].sky_world, "spa");
    assert_eq!(def.bodies["dea"].sky_world, "spa");
    assert_eq!(def.bodies["star02"].sky_world, "spa");
    assert_eq!(
        site_tags(&tat.sites["bf2.spa9"]),
        ["ass", "code:spa", "space"]
    );
    assert_eq!(def.economy.cards["supply_cache"].cost, 40);
    assert_eq!(def.economy.cards["defense_grid"].cost, 20);
    assert_eq!(
        def.economy.cards["adrenaline"].hints[0],
        CardHint {
            tag: "ctf".into(),
            weight: 3
        }
    );
    assert_eq!(def.economy.fleet_cost_step, 100);
    assert_eq!(def.economy.cards["adrenaline"].order, 0);
    assert_eq!(def.economy.cards["leadership"].order, 8);

    // Credits (issue 215): each era values its stock planets' mission sites as its table
    // does; other sites take the ordinary planet and base values. No hold bonus.
    let sv = |era: &str, site: &str| {
        let s = def.eras[era].site_values[site];
        (s.victory, s.defeat, s.turn)
    };
    assert_eq!(sv("cw", "bf2.kam1"), (100, 35, 10));
    assert_eq!(sv("gcw", "bf2.hot1"), (100, 35, 10));
    assert_eq!(sv("cw", "bf2.uta1"), (60, 20, 3));
    assert_eq!(sv("gcw", "bf2.uta1"), (50, 20, 3));
    assert_eq!(sv("gcw", "bf2.tat2"), (50, 20, 3));
    let sixty = |era: &str| {
        let e = &def.eras[era];
        e.site_values
            .iter()
            .filter(|(_, v)| v.victory == 60)
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sixty("cw"),
        ["bf2.cor1", "bf2.mus1", "bf2.nab2", "bf2.uta1"]
    );
    assert_eq!(
        sixty("gcw"),
        ["bf2.cor1", "bf2.dag1", "bf2.mus1", "bf2.yav1"]
    );
    assert_eq!(def.eras["cw"].site_values.len(), 13);
    let ordinary = SiteValues {
        victory: 50,
        defeat: 20,
        turn: 3,
    };
    assert_eq!(def.economy.site_values, ordinary);
    assert_eq!(
        def.economy.base_values,
        SiteValues {
            victory: 100,
            defeat: 35,
            turn: 10
        }
    );
    assert!(def.economy.retired_hold_bonus.is_absent());
    assert!(def
        .bodies
        .values()
        .all(|b| b.retired_hold_bonus.is_absent()));
}

#[test]
fn graph_stays_connected_without_the_bf1_worlds() {
    let Some(def) = ps2_galaxy() else { return };
    for era in ["cw", "gcw"] {
        for without in [&[][..], &["bes"][..], &["rhn"][..], &["bes", "rhn"][..]] {
            let nodes = era_nodes(&def, era, without);
            let lanes = era_lanes(&def, era, without);
            for n in &nodes {
                assert!(
                    lanes.iter().filter(|(a, b)| a == n || b == n).count() >= 2,
                    "{era} {without:?} {n}"
                );
                assert!(
                    hops(&def, era, without, "cor", n).is_some(),
                    "{era} {without:?} {n}"
                );
            }
            assert_eq!(hops(&def, "gcw", without, "hot", "end"), Some(9));
        }
    }
    // star10 has no CW lane, so it is not a CW node.
    assert!(!era_nodes(&def, "cw", &[]).contains("star10"));
    // The rule bites: drop one of Bespin's two lanes and validation refuses it.
    let mut broken = def.clone();
    broken.lanes.retain(|l| !(l.a == "bes" && l.b == "hot"));
    assert!(validate(&broken).unwrap_err().contains("bes"));
}

#[test]
fn every_site_has_a_default_mission() {
    let Some(def) = ps2_galaxy() else { return };
    if !Path::new(MISSIONS).is_dir() {
        eprintln!("skipped: {MISSIONS} is not generated");
        return;
    }
    for site in def.bodies.values().flat_map(|b| b.sites.values()) {
        // The catalog's keys: the legacy Tatooine directories are unprefixed.
        let key = match (site.map.game.as_str(), site.map.code.as_str()) {
            ("bf1", "tat1") => "tat1".to_owned(),
            ("bf2", "tat2") => "tat2".to_owned(),
            (game, code) => format!("{game}_{code}"),
        };
        let mode = if site.role == SiteRole::Space {
            "ass"
        } else {
            "con"
        };
        let file = Path::new(MISSIONS).join(format!("{key}_{mode}.ron"));
        assert!(
            file.is_file(),
            "{} has no {}",
            site.map.code,
            file.display()
        );
    }
}

#[test]
fn xbox_copy_bakes_the_same_galaxy() {
    let (Some(ps2), Some(xbox)) = (read(PS2_SHELL), read(XBOX_SHELL)) else {
        return;
    };
    let Some(scene) = scene() else { return };
    let (a, da, _) = build(&ps2, &scene).unwrap();
    let (b, db, _) = build(&xbox, &scene).unwrap();
    assert_ne!(da, db, "the copies' scripts differ");
    assert_eq!(to_ron(&a).unwrap(), to_ron(&b).unwrap());
}

#[test]
fn pc_copy_bakes_the_same_galaxy() {
    let Some(pc) = read(PC_SHELL) else { return };
    let Some(scene) = scene() else { return };
    let (pc_def, pc_digest, pc_copy) = build(&pc, &scene).expect("PC galaxy");
    let pc_ron = to_ron(&pc_def).unwrap();
    let pc_sha = sha256_hex(pc_ron.as_bytes());
    assert_eq!(pc_sha, PINNED_GALAXY, "PC galaxy matches pinned sha256");
    assert_eq!(pc_copy.as_deref(), Some("BF2 PC"));
    if let Some(ps2) = read(PS2_SHELL) {
        let (ps2_def, ps2_digest, _) = build(&ps2, &scene).unwrap();
        assert_ne!(pc_digest, ps2_digest, "PC and PS2 scripts differ");
        assert_eq!(pc_ron, to_ron(&ps2_def).unwrap());
    }
    if let Some(xbox) = read(XBOX_SHELL) {
        let (xbox_def, xbox_digest, _) = build(&xbox, &scene).unwrap();
        assert_ne!(pc_digest, xbox_digest, "PC and Xbox scripts differ");
        assert_eq!(pc_ron, to_ron(&xbox_def).unwrap());
    }
    // End-to-end bake with Source::PcLvlDir writes the byte-identical pinned galaxy.
    let dir = scratch("pc-bake");
    let out = dir.join("galactic");
    let Outcome::Written {
        path,
        digest,
        copy,
    } = bake(Path::new(PC_SHELL), Path::new(GAL1), &out, Source::PcLvlDir)
    else {
        panic!("PC LVL dir did not bake")
    };
    assert_eq!(digest, pc_digest);
    assert_eq!(copy.as_deref(), Some("BF2 PC"));
    assert_eq!(std::fs::read(&path).unwrap(), pc_ron.as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn known_copies_are_named() {
    let layer = openbf_layer().unwrap();
    let Some(scene) = scene() else { return };
    for path in [PS2_SHELL, XBOX_SHELL, PC_SHELL] {
        let Some(bytes) = read(path) else { continue };
        let (_, digest, copy) = build(&bytes, &scene).unwrap();
        assert!(
            copy.is_some(),
            "{path}: digest {digest} is not in known_sources"
        );
        assert_eq!(layer.known_sources.get(&digest), copy.as_ref());
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbf-galactic-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `bytes` with the `n`th byte of `needle` inside the script `script` replaced by `with`.
fn garble(bytes: &[u8], script: &str, needle: &str, n: usize, with: u8) -> Vec<u8> {
    let scripts = shell_scripts(bytes).unwrap();
    let body = &scripts[script];
    let at = bytes
        .windows(body.len())
        .position(|w| w == &body[..])
        .expect("script body in the LVL");
    let off = body
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .expect("string in the script");
    let mut out = bytes.to_vec();
    out[at + off + n] = with;
    out
}

#[test]
fn bake_writes_deterministically_and_a_corrupt_copy_writes_nothing() {
    let Some(bytes) = read(PS2_SHELL) else { return };
    if scene().is_none() {
        return;
    }
    let gal1 = Path::new(GAL1);
    let dir = scratch("bake");
    let out = dir.join("galactic");
    let shell = dir.join("SHELL.LVL");
    std::fs::write(&shell, &bytes).unwrap();
    let Outcome::Written { path, .. } = bake(&shell, gal1, &out, Source::Console) else {
        panic!("PS2 copy did not bake")
    };
    let first = std::fs::read(&path).unwrap();
    bake(&shell, gal1, &out, Source::Console);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        first,
        "byte-deterministic rerun"
    );
    assert!(!out.join(".galaxy.ron.tmp").exists(), "no temporary left");
    let parsed: GalaxyDef = ron::from_str(std::str::from_utf8(&first).unwrap()).unwrap();
    assert_eq!(to_ron(&parsed).unwrap().as_bytes(), &first[..]);
    manifest::galactic::check_loaded(&parsed).unwrap();

    // Corrupt one GC script's bytecode: no galaxy, the stale one removed, a reason given.
    let scripts = shell_scripts(&bytes).unwrap();
    let body = &scripts["ifs_freeform_init_gcw"];
    let at = bytes
        .windows(body.len())
        .position(|w| w == &body[..])
        .expect("script body in the LVL");
    let mut corrupt = bytes.clone();
    for b in &mut corrupt[at + 12..at + body.len() / 2] {
        *b = 0xff;
    }
    std::fs::write(&shell, &corrupt).unwrap();
    let Outcome::Skipped(reason) = bake(&shell, gal1, &out, Source::Console) else {
        panic!("corrupt copy baked")
    };
    assert!(!reason.is_empty());
    assert!(!path.exists(), "stale galaxy removed");

    // One garbled byte in a string the galaxy keeps (the review's seeded-corruption case):
    // refused, not baked with a warning.
    bake(
        &std::path::PathBuf::from(PS2_SHELL),
        gal1,
        &out,
        Source::Console,
    );
    assert!(path.exists());
    let garbled = garble(
        &bytes,
        "ifs_freeform_init_gcw",
        "all_fleet_normal_stroke",
        11,
        3,
    );
    std::fs::write(&shell, &garbled).unwrap();
    let Outcome::Skipped(reason) = bake(&shell, gal1, &out, Source::Console) else {
        panic!("garbled string baked")
    };
    assert!(reason.contains("is not a name"), "{reason}");
    assert!(!path.exists(), "stale galaxy removed");
    // An identifier-shaped but wrong scene name: refused by the scene check.
    let garbled = garble(
        &bytes,
        "ifs_freeform_init_cw",
        "gal_prp_fedcruiser",
        8,
        b'x',
    );
    let Err(reason) = build(&garbled, &scene().unwrap()) else {
        panic!("wrong fleet class baked")
    };
    assert!(reason.contains("not in the galaxy scene"), "{reason}");

    // A truncated LVL, a missing file, and no baked scene: no galaxy.
    std::fs::write(&shell, &bytes[..bytes.len() / 3]).unwrap();
    assert!(matches!(
        bake(&shell, gal1, &out, Source::Console),
        Outcome::Skipped(_)
    ));
    assert!(matches!(
        bake(&dir.join("none.lvl"), gal1, &out, Source::Console),
        Outcome::Skipped(_)
    ));
    std::fs::write(&shell, &bytes).unwrap();
    let Outcome::Skipped(reason) = bake(&shell, &dir.join("no_gal1"), &out, Source::Console) else {
        panic!("baked without a galaxy scene")
    };
    assert!(reason.starts_with("no galaxy scene"), "{reason}");
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_evaluator_cut_short_is_refused() {
    let Some(bytes) = read(PS2_SHELL) else { return };
    let scripts = shell_scripts(&bytes).unwrap();
    read_era(&scripts, "cw").unwrap();
    // The same script with all but a few steps of the budget already spent: the tables
    // would be truncated, so the read is refused rather than merged.
    let err = read_era_spent(&scripts, "cw", lua50::MAX_EVAL_STEPS - 10).unwrap_err();
    assert!(
        err.contains("evaluator stopped: step budget reached"),
        "{err}"
    );
}

#[test]
fn known_copies_bake_the_pinned_graph() {
    let Some(def) = ps2_galaxy() else { return };
    let digest = sha256_hex(lanes_text(&def).as_bytes());
    assert_eq!(digest, PINNED_LANES.3, "new lanes digest {digest}");
    let galaxy = sha256_hex(to_ron(&def).unwrap().as_bytes());
    assert_eq!(galaxy, PINNED_GALAXY, "new galaxy digest {galaxy}");
    check_pinned(&def).unwrap();
    // A stock lane more or less is refused, even where the graph stays valid.
    let mut extra = def.clone();
    extra.lanes.push(Lane {
        a: "cor".into(),
        b: "tat".into(),
        eras: LaneEras::All,
    });
    extra.lanes.sort();
    assert!(check_pinned(&extra).is_err());
    let mut swapped = def.clone();
    let i = swapped
        .lanes
        .iter()
        .position(|l| l.eras == LaneEras::All)
        .unwrap();
    swapped.lanes[i].b = "zzz".into();
    assert!(check_pinned(&swapped).unwrap_err().contains("digest"));
}

#[test]
fn a_layer_body_with_an_existing_id_gains_sites() {
    // The mod hook, through the full merge path: an overlay naming `tat` adds a site to the
    // built Tatooine, which joins the default ring because links are not stored resolved.
    let Some(mut def) = ps2_galaxy() else { return };
    let overlay: GalaxyLayer = ron::from_str(
        r#"(bodies: {"tat": (sites: {"mod.dune.tat4": (map: (game: "mod:dune", code: "tat4"), role: Ground)})})"#,
    )
    .unwrap();
    apply_overlay(&mut def, &overlay).unwrap();
    let tat = &def.bodies["tat"];
    assert_eq!(tat.sites.len(), 7);
    assert_eq!(tat.name, "Tatooine");
    assert_eq!(
        site_links(tat, "mod.dune.tat4"),
        ["bf1.tat1", "bf2.tan1", "bf2.tat3"]
    );
    // The ring closes through the new site: bf2.tat3 and bf1.tat1 now meet it, not each other.
    assert!(site_links(tat, "bf2.tat3").contains(&"mod.dune.tat4".to_owned()));
    assert!(!site_links(tat, "bf1.tat1").contains(&"bf2.tat3".to_owned()));
    assert!(site_links(tat, "bf2.tan1").contains(&"mod.dune.tat4".to_owned()));
    // Declaring a stock site again is refused.
    let dup: GalaxyLayer = ron::from_str(
        r#"(bodies: {"hot": (sites: {"bf2.tat3": (map: (game: "bf2", code: "tat3"), role: Ground)})})"#,
    )
    .unwrap();
    assert!(apply_overlay(&mut def, &dup).is_err());
    // A new frontier body with one lane breaks the two-lane rule and is refused.
    let mut def2 = ps2_galaxy().unwrap();
    let lonely: GalaxyLayer = ron::from_str(
        r#"(bodies: {"dun": (kind: Some(Planet), anchor: Some(Slot("star08")), sites: {"mod.dune.dun1": (map: (game: "mod:dune", code: "dun1"), role: Ground)})}, lanes: [(a: "dun", b: "tat", eras: All)])"#,
    )
    .unwrap();
    assert!(apply_overlay(&mut def2, &lonely)
        .unwrap_err()
        .contains("dun"));
}
