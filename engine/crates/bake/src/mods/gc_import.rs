//! The PC mod Galactic Conquest importer (plan `analysis/plan/GALACTIC_CONQUEST.md` 4.10,
//! "Mod GC scenarios").
//!
//! A PC mod adds a Galactic Conquest through a numbered entry slot, `custom_gc_<n>.lvl`,
//! whose script loads the mod's own shell LVL. That LVL carries the GC's data scripts in the
//! stock shape: `ifs_freeform_init_<id>` (sides, planet missions, lanes, starts) and
//! `ifs_freeform_start_<id>` (the side the players take and who holds which planet). The
//! importer never runs them: like the stock reader (`crate::galactic`), it walks their table
//! constructors in the bounded `mungefs::lua50` evaluator with a stub `this`, then writes one
//! overlay (`manifest::galactic::GalaxyLayer`) for the openbf galaxy:
//!
//! * a mission on a planet that is one of this mod's converted maps becomes a site of that
//!   map on the same body (a mod mission on a stock map adds no site, as in 4.10 rule 2);
//! * a GC whose two sides are a stock era's plays in that era; other sides become a custom
//!   era (the era code of the mod's own missions), with the GC's lanes and starts for it;
//! * each start script becomes a scenario, `mod.<mod id>.<id>`: one registry, so two mods
//!   never clash over a slot number.
//!
//! openbf's rules stay canonical: lanes of a stock-era GC, planet values, card tables, and
//! replaced screens or AI are reported, not imported. Bonus ids outside openbf's are named.

use std::collections::{BTreeMap, BTreeSet};

use extensions::mods::ModMapSummary;
use manifest::galactic::{
    apply_overlay, mod_site_id, BodyKind, GalaxyDef, GalaxyLayer, Lane, LaneEras, LayerBody,
    LayerEra, LayerSite, MapRef, Scenario, SiteRole,
};
use mungefs::lua50::{self, EvalEnv, LuaVal};

use crate::galactic::{
    by_name, by_team, call_field, call_with_this, field, finished, mission_code, openbf_layer,
    raw_string, read_cards, renamed, strings, table,
};

/// The stock GC data ids (`ifs_freeform_init_<id>`, `ifs_freeform_start_<id>`); a mod's copy
/// of one replaces openbf's rules and is reported.
const STOCK_IDS: [&str; 8] = ["all", "cis", "common", "custom", "cw", "gcw", "imp", "rep"];

/// LVLs one entry slot may pull in (its own and those its scripts name, transitively).
const MAX_LVLS: usize = 8;

/// One entry slot: its file name and bytes.
pub struct GcEntry {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// What the importer reads besides the LVLs.
pub struct GcImportInput<'a> {
    pub mod_id: &'a str,
    /// The mod's converted maps (their missions name the GC's battles).
    pub maps: &'a [ModMapSummary],
    /// The baked openbf galaxy: its bodies and stock eras.
    pub galaxy: &'a GalaxyDef,
}

/// The overlay and what was left out, one line each.
#[derive(Debug, Clone, PartialEq)]
pub struct GcImport {
    pub layer: GalaxyLayer,
    pub notes: Vec<String>,
}

impl GcImport {
    /// The overlay adds anything.
    pub fn is_empty(&self) -> bool {
        self.layer.bodies.is_empty()
            && self.layer.eras.is_empty()
            && self.layer.scenarios.is_empty()
            && self.layer.lanes.is_empty()
    }
}

fn empty_layer() -> GalaxyLayer {
    GalaxyLayer {
        renames: BTreeMap::new(),
        bodies: BTreeMap::new(),
        lanes: Vec::new(),
        card_costs: BTreeMap::new(),
        card_order: Vec::new(),
        economy: None,
        bonuses: BTreeMap::new(),
        scenario_names: BTreeMap::new(),
        known_sources: BTreeMap::new(),
        eras: BTreeMap::new(),
        scenarios: BTreeMap::new(),
    }
}

/// Import every entry slot. `resolve` returns the bytes of an LVL a script names (the path
/// as the script spells it), or `None` when the mod does not ship it.
pub fn import_custom_gcs(
    input: &GcImportInput<'_>,
    entries: &[GcEntry],
    resolve: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) -> GcImport {
    let mut out = GcImport {
        layer: empty_layer(),
        notes: Vec::new(),
    };
    let base = match openbf_layer() {
        Ok(l) => l,
        Err(e) => {
            out.notes
                .push(format!("Galactic Conquest import skipped: {e}"));
            return out;
        }
    };
    let mut entries: Vec<&GcEntry> = entries.iter().collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in entries {
        let pool = script_pool(entry, resolve, &mut out.notes);
        import_pool(input, &base, &entry.name, &pool, &mut out);
    }
    // The whole overlay must merge over the galaxy it was read against.
    let mut check = input.galaxy.clone();
    let mut sites_only = out.layer.clone();
    sites_only.lanes.clear();
    if let Err(e) = apply_overlay(&mut check, &sites_only) {
        out.notes.push(format!(
            "Galactic Conquest import left out: its sites do not merge ({e})"
        ));
        out.layer = empty_layer();
    }
    out.notes.sort();
    out.notes.dedup();
    out
}

/// The scripts an entry slot can reach: its own, then those of every LVL a script names, by
/// lower-case script name (the first copy of a name wins).
fn script_pool(
    entry: &GcEntry,
    resolve: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    notes: &mut Vec<String>,
) -> BTreeMap<String, Vec<u8>> {
    let mut pool: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut queue: Vec<(String, Vec<u8>)> = vec![(entry.name.clone(), entry.bytes.clone())];
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut read = 0usize;
    while let Some((name, bytes)) = queue.pop() {
        read += 1;
        if read > MAX_LVLS {
            notes.push(format!(
                "{}: more than {MAX_LVLS} LVLs; the rest are not read",
                entry.name
            ));
            break;
        }
        let chunks = match lua50::extract_scripts(&bytes) {
            Ok(c) => c,
            Err(e) => {
                notes.push(format!("{name} is not readable: {e}"));
                continue;
            }
        };
        for chunk in chunks {
            let script = chunk.name.to_ascii_lowercase();
            let script = script.strip_suffix(".luac").unwrap_or(&script).to_owned();
            let Ok(proto) = lua50::undump(&chunk.body) else {
                continue;
            };
            for s in proto.string_constants() {
                let key = normalise_lvl_path(s);
                if !key.ends_with(".lvl") || !seen.insert(key) {
                    continue;
                }
                match resolve(s) {
                    Some(b) => queue.push((s.to_owned(), b)),
                    // A stock LVL (`gal\gal1.lvl`) is the game's; only a mod path is missed.
                    None if s.to_ascii_lowercase().contains("addon") => {
                        notes.push(format!("{}: {s} is not in the mod", entry.name));
                    }
                    None => {}
                }
            }
            pool.entry(script).or_insert(chunk.body);
        }
    }
    pool
}

/// A script's LVL path in one spelling: `/` separators, lower case, no `dc:` prefix.
pub fn normalise_lvl_path(path: &str) -> String {
    let p = path.replace('\\', "/").to_ascii_lowercase();
    p.strip_prefix("dc:").unwrap_or(&p).to_owned()
}

/// The script id after `prefix`, when `name` is `<prefix><id>`.
fn id_after<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    name.strip_prefix(prefix).filter(|id| !id.is_empty())
}

/// What a custom init script sets.
#[derive(Default)]
struct InitRead {
    team_code: BTreeMap<i64, String>,
    team_name: BTreeMap<i64, String>,
    destinations: BTreeMap<String, Vec<String>>,
    missions: BTreeMap<String, String>,
    starts: BTreeMap<i64, Vec<String>>,
}

/// What a start script sets.
struct StartRead {
    /// The era init it calls (`ifs_freeform_init_<id>`).
    init: String,
    human_team: i64,
    planet_team: BTreeMap<String, i64>,
}

fn import_pool(
    input: &GcImportInput<'_>,
    base: &GalaxyLayer,
    entry: &str,
    pool: &BTreeMap<String, Vec<u8>>,
    out: &mut GcImport,
) {
    let mut used: BTreeSet<String> = BTreeSet::new();
    let starts: Vec<&str> = pool
        .keys()
        .filter_map(|n| id_after(n, "ifs_freeform_start_"))
        .filter(|id| !STOCK_IDS.contains(id))
        .collect();
    if starts.is_empty() {
        out.notes.push(format!(
            "{entry}: no Galactic Conquest start script (ifs_freeform_start_<name>) found"
        ));
    }
    for id in starts {
        let start_name = format!("ifs_freeform_start_{id}");
        used.insert(start_name.clone());
        let start = match read_start(pool, &start_name) {
            Ok(s) => s,
            Err(e) => {
                out.notes.push(format!("{entry}: GC {id} left out: {e}"));
                continue;
            }
        };
        used.insert(start.init.clone());
        import_gc(input, base, entry, id, &start, pool, out);
    }

    // Stock data copies, replaced screens and AI, and card tables: reported.
    for name in pool.keys() {
        if used.contains(name) || !name.starts_with("ifs_") {
            continue;
        }
        let stock_data = ["ifs_freeform_init_", "ifs_freeform_start_"]
            .iter()
            .filter_map(|p| id_after(name, p))
            .any(|id| STOCK_IDS.contains(&id));
        if stock_data {
            out.notes.push(format!(
                "{entry}: {name} replaces a stock Galactic Conquest script; openbf's rules are used"
            ));
        } else if name == "ifs_freeform_purchase_tech" {
            out.notes.push(format!(
                "{entry}: the mod's card table is not imported; openbf's cards and costs are used"
            ));
            match read_cards(pool) {
                Ok(cards) => {
                    for c in cards {
                        if !base.bonuses.contains_key(&c.bonus) {
                            out.notes.push(format!(
                                "{entry}: card {} uses bonus {}, which openbf does not have",
                                c.name, c.bonus
                            ));
                        }
                    }
                }
                Err(e) => out.notes.push(format!(
                    "{entry}: the mod's card table is not readable: {e}"
                )),
            }
        } else if id_after(name, "ifs_freeform_init_").is_none() {
            out.notes.push(format!(
                "{entry}: {name} (a replaced screen or AI) is not supported; openbf's own is used"
            ));
        }
    }
}

fn env_of(pool: &BTreeMap<String, Vec<u8>>, name: &str) -> Result<EvalEnv, String> {
    crate::galactic::env_for(pool, name)
}

fn read_start(pool: &BTreeMap<String, Vec<u8>>, script: &str) -> Result<StartRead, String> {
    let mut env = env_of(pool, script)?;
    let this = call_with_this(&mut env, script, script, &[])?;
    let init = env
        .calls
        .iter()
        .map(|c| c.func.to_ascii_lowercase())
        .find(|f| id_after(f, "ifs_freeform_init_").is_some_and(|id| id != "common"))
        .ok_or("it calls no era init (ifs_freeform_init_<name>)")?;
    let teams: BTreeSet<i64> = env
        .calls
        .iter()
        .find(|c| c.func == "ifs_freeform_controllers")
        .and_then(|c| c.args.get(1))
        .and_then(|v| table(&env, v))
        .map(|t| t.entries.iter().filter_map(|(_, v)| v.as_i64()).collect())
        .unwrap_or_default();
    let human_team = match teams.into_iter().collect::<Vec<_>>()[..] {
        [one] => one,
        [] => 1,
        _ => return Err("its players are not all on one side".into()),
    };
    // `Start` sets the holdings in the stock shape; a script may also set them directly.
    let has_start = env
        .table(this)
        .and_then(|t| t.get_str("Start"))
        .is_some_and(|v| matches!(v, LuaVal::Closure { .. }));
    if has_start {
        call_field(&mut env, script, this, "Start")?;
    }
    let mut planet_team = BTreeMap::new();
    if let Ok(t) = field(&env, this, "planetTeam", script) {
        for (planet, team) in by_name(t, "planetTeam")? {
            if let Some(team) = team.as_i64() {
                planet_team.insert(planet.to_owned(), team);
            }
        }
    }
    finished(&env, script)?;
    Ok(StartRead {
        init,
        human_team,
        planet_team,
    })
}

fn read_init(pool: &BTreeMap<String, Vec<u8>>, func: &str) -> Result<InitRead, String> {
    // The chunk is named after its function in the stock shape; else any chunk defining it.
    let script = if pool.contains_key(func) {
        func.to_owned()
    } else {
        pool.keys()
            .find(|n| {
                env_of(pool, n)
                    .map(|e| e.globals.contains_key(func))
                    .unwrap_or(false)
            })
            .cloned()
            .ok_or_else(|| format!("{func} is not in the mod's scripts"))?
    };
    let mut env = env_of(pool, &script)?;
    let this = call_with_this(
        &mut env,
        &script,
        func,
        &[LuaVal::Num(1.0), LuaVal::Num(2.0)],
    )?;
    let has_setup = env
        .table(this)
        .and_then(|t| t.get_str("Setup"))
        .is_some_and(|v| matches!(v, LuaVal::Closure { .. }));
    if has_setup {
        call_field(&mut env, &script, this, "Setup")?;
    }
    let mut read = InitRead::default();
    let teams = |name: &str| -> Result<BTreeMap<i64, String>, String> {
        let Ok(t) = field(&env, this, name, &script) else {
            return Ok(BTreeMap::new());
        };
        by_team(t, name)?
            .into_iter()
            .map(|(team, v)| Ok((team, raw_string(v, name)?)))
            .collect()
    };
    read.team_code = teams("teamCode")?
        .into_iter()
        .map(|(t, c)| (t, c.to_ascii_lowercase()))
        .collect();
    read.team_name = teams("teamName")?;
    if let Ok(t) = field(&env, this, "planetDestination", &script) {
        for (node, list) in by_name(t, "planetDestination")? {
            read.destinations
                .insert(node.to_owned(), strings(&env, list, "planetDestination")?);
        }
    }
    if let Ok(t) = field(&env, this, "planetMission", &script) {
        for (planet, v) in by_name(t, "planetMission")? {
            let con = table(&env, v)
                .and_then(|m| m.get_str("con"))
                .map(|c| raw_string(c, "planetMission"))
                .transpose()?;
            if let Some(con) = con {
                read.missions.insert(planet.to_owned(), con);
            }
        }
    }
    if let Ok(t) = field(&env, this, "planetStart", &script) {
        for (team, list) in by_team(t, "planetStart")? {
            read.starts
                .insert(team, strings(&env, list, "planetStart")?);
        }
    }
    finished(&env, &script)?;
    Ok(read)
}

/// The mod map and mission a GC mission name is, matched on the mission's script name.
fn mod_mission<'a>(
    maps: &'a [ModMapSummary],
    mission: &str,
) -> Option<(&'a ModMapSummary, &'a extensions::mods::ModMissionSummary)> {
    maps.iter().find_map(|m| {
        m.missions
            .iter()
            .find(|x| x.script_name.eq_ignore_ascii_case(mission))
            .map(|x| (m, x))
    })
}

fn import_gc(
    input: &GcImportInput<'_>,
    base: &GalaxyLayer,
    entry: &str,
    id: &str,
    start: &StartRead,
    pool: &BTreeMap<String, Vec<u8>>,
    out: &mut GcImport,
) {
    let galaxy = input.galaxy;
    let gc = format!("{entry}: GC {id}");
    let init_id = id_after(&start.init, "ifs_freeform_init_").unwrap_or_default();
    let body_of = |planet: &str| renamed(base, &planet.to_ascii_lowercase()).to_owned();
    let is_body = |b: &str| galaxy.bodies.contains_key(b);

    // A stock era init: the GC is a scenario of that era, on openbf's galaxy as it is.
    let init = if galaxy.eras.contains_key(init_id) && STOCK_IDS.contains(&init_id) {
        None
    } else {
        match read_init(pool, &start.init) {
            Ok(r) => Some(r),
            Err(e) => {
                out.notes.push(format!("{gc} left out: {e}"));
                return;
            }
        }
    };

    // Sites: the GC's missions that are this mod's own maps.
    let mut mod_eras: BTreeSet<String> = BTreeSet::new();
    if let Some(init) = &init {
        for (planet, mission) in &init.missions {
            let body = body_of(planet);
            match mod_mission(input.maps, mission) {
                Some((map, m)) => {
                    let era = m.era.to_ascii_lowercase();
                    if !era.is_empty() {
                        mod_eras.insert(era);
                    }
                    if map.stock_row.is_some() {
                        // A mod mission on a stock map plays at that map's own site.
                        continue;
                    }
                    if !is_body(&body) || galaxy.bodies[&body].kind == BodyKind::Star {
                        out.notes.push(format!(
                            "{gc}: planet {planet} is not one of openbf's planets; map {} is placed by the usual mod rules",
                            map.map_key
                        ));
                        continue;
                    }
                    let map_ref = MapRef {
                        game: format!("mod:{}", input.mod_id),
                        code: map.map_key.clone(),
                    };
                    let placed = out
                        .layer
                        .bodies
                        .values()
                        .any(|b| b.sites.values().any(|s| s.map == map_ref));
                    if placed {
                        continue;
                    }
                    let site_id = mod_site_id(input.mod_id, &map.map_key);
                    out.layer
                        .bodies
                        .entry(body)
                        .or_insert_with(|| LayerBody {
                            kind: None,
                            name: None,
                            name_key: None,
                            anchor: None,
                            model: None,
                            sky_world: None,
                            hold_bonus: None,
                            sites: BTreeMap::new(),
                        })
                        .sites
                        .insert(
                            site_id,
                            LayerSite {
                                map: map_ref,
                                role: SiteRole::Ground,
                                marker: None,
                                values: None,
                                tags: Vec::new(),
                                links: None,
                            },
                        );
                }
                None if mission_code(&mission.to_ascii_lowercase()).is_some() => {}
                None => out.notes.push(format!(
                    "{gc}: mission {mission} on {planet} is not one of this mod's converted missions"
                )),
            }
        }
    }

    // The era: a stock era by its init or its two sides, else the mod's own era.
    let sides: Option<[String; 2]> = init
        .as_ref()
        .and_then(|i| Some([i.team_code.get(&1)?.clone(), i.team_code.get(&2)?.clone()]));
    let stock_era = |sides: &[String; 2]| {
        galaxy.eras.iter().find_map(|(e, d)| {
            let mut a = d.sides.clone();
            let mut b = sides.clone();
            a.sort();
            b.sort();
            (a == b && STOCK_IDS.contains(&e.as_str())).then(|| e.clone())
        })
    };
    let (era, era_sides, custom) = match (&init, &sides) {
        (None, _) => {
            let era = init_id.to_owned();
            let sides = galaxy.eras[&era].sides.clone();
            (era, sides, false)
        }
        (Some(_), None) => {
            out.notes.push(format!(
                "{gc}: its init sets no teamCode for teams 1 and 2; no scenario"
            ));
            return;
        }
        (Some(_), Some(s)) => match stock_era(s) {
            Some(e) => (e, s.clone(), false),
            None => {
                let custom: Vec<&String> = mod_eras
                    .iter()
                    .filter(|e| !STOCK_IDS.contains(&e.as_str()))
                    .collect();
                match custom[..] {
                    [one] => (one.clone(), s.clone(), true),
                    [] => {
                        out.notes.push(format!(
                            "{gc}: sides {} and {} are not a stock era's and no mission of the mod names their era; no scenario",
                            s[0], s[1]
                        ));
                        return;
                    }
                    _ => {
                        out.notes.push(format!(
                            "{gc}: its missions name several eras ({}); no scenario",
                            custom
                                .iter()
                                .map(|e| e.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                        return;
                    }
                }
            }
        },
    };

    let init_ref = init.as_ref();
    if custom {
        let init = init_ref.expect("a custom era has an init");
        // Lanes reach only this era; openbf's lanes for every era stay.
        for (node, list) in &init.destinations {
            for to in list {
                let (a, b) = (body_of(node), body_of(to));
                if a == b {
                    continue;
                }
                if !is_body(&a) || !is_body(&b) {
                    out.notes.push(format!(
                        "{gc}: lane {node}-{to} names a planet openbf does not have"
                    ));
                    continue;
                }
                out.layer.lanes.push(Lane {
                    a,
                    b,
                    eras: LaneEras::Only(vec![era.clone()]),
                });
            }
        }
        let mut starts = BTreeMap::new();
        for (team, list) in &init.starts {
            let Some(side) = init.team_code.get(team) else {
                continue;
            };
            let bodies: Vec<String> = list
                .iter()
                .map(|p| body_of(p))
                .filter(|b| is_body(b))
                .collect();
            if !bodies.is_empty() {
                starts.insert(side.clone(), bodies);
            }
        }
        let name = |t: i64| init.team_name.get(&t).cloned().unwrap_or_default();
        out.layer.eras.entry(era.clone()).or_insert(LayerEra {
            sides: era_sides.clone(),
            side_names: [name(1), name(2)],
            starts,
        });
    } else if init_ref.is_some_and(|i| !i.destinations.is_empty()) {
        out.notes.push(format!(
            "{gc}: plays in {era} on openbf's lanes; its own lanes are not imported"
        ));
    }

    // The scenario: the players' side and the bodies it holds.
    let team_side = |team: i64| -> Option<String> {
        match init_ref {
            Some(i) => i.team_code.get(&team).cloned(),
            None => era_sides.get((team - 1) as usize).cloned(),
        }
    };
    let Some(human_side) = team_side(start.human_team) else {
        out.notes.push(format!(
            "{gc}: the players' team {} is not a side; no scenario",
            start.human_team
        ));
        return;
    };
    let mut holds: Vec<String> = start
        .planet_team
        .iter()
        .filter(|(_, t)| **t == start.human_team)
        .map(|(p, _)| body_of(p))
        .filter(|b| is_body(b))
        .collect();
    holds.sort();
    holds.dedup();
    let scenario_id = mod_site_id(input.mod_id, id);
    if out.layer.scenarios.contains_key(&scenario_id) {
        out.notes.push(format!(
            "{gc}: another slot already gave scenario {scenario_id}"
        ));
        return;
    }
    out.layer.scenarios.insert(
        scenario_id,
        Scenario {
            era,
            name_key: id.to_owned(),
            human_side,
            holds,
        },
    );
}

/// Find the LVL a script path names among the mod's files: the longest tail of the path
/// that ends one of `files` (relative paths with '/'), so `..\..\addon\ABC\data\_lvl_pc\x.lvl`
/// finds `GameData/addon/ABC/data/_LVL_PC/x.lvl`, or `data/_LVL_PC/x.lvl` in an addon folder.
/// Ties go to the first path in sorted order.
pub fn resolve_lvl<'a, P>(script_path: &str, files: &'a [(String, P)]) -> Option<&'a P> {
    let norm = normalise_lvl_path(script_path);
    let parts: Vec<&str> = norm
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        .collect();
    for k in (1..=parts.len()).rev() {
        let tail = parts[parts.len() - k..].join("/");
        let mut hits: Vec<&(String, P)> = files
            .iter()
            .filter(|(rel, _)| {
                let rel = rel.to_ascii_lowercase();
                rel == tail || rel.ends_with(&format!("/{tail}"))
            })
            .collect();
        if !hits.is_empty() {
            hits.sort_by(|a, b| a.0.cmp(&b.0));
            return Some(&hits[0].1);
        }
    }
    None
}

#[cfg(test)]
mod tests;
