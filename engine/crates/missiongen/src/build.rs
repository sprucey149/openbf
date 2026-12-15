//! Mission data model and Instant Action / Hunt / Space / CTF builders ported
//! from scripts/gen_missions.py (lines 1341-3165).

use crate::census::GameReference;
use crate::facts::{facts_from_calls, overlay_facts, ClassEntry, MissionFacts};
use crate::lua40::{calls40, undump40, Proto40};
use crate::lua50_calls::{
    arc_calls50, barrier_calls50, calls50, door_locks50, hangar_war_calls50, mission_calls50,
    timed_death_regions50, ProtoTree, ARC_VERBS, BARRIER_VERBS,
};
use crate::modes::{
    ctf2_facts50, ctf_facts50, ground_ctf_facts50, hunt_facts, load_space_templates,
    map_sublevels50, space_facts50, space_links50, startup_mission_facts50, world_events50,
    SpaceTemplates, WorldEvents,
};
use crate::tables::{
    assault_side, bf1_conquest_hero_override, bf1_hero_class, bf1_hunt_roster, bf1_hunt_spec,
    ctf_arc_fixes, ctf_goal_weights, ctf_side_targets, destroyable_objective_borrow, hunt_faction,
    is_optional_script, is_space_script, mission_mode, ps2_door_locks, NO_TICKET_LIMIT,
};
use crate::vm::Val;
use anyhow::{anyhow, bail, Result};
use mungefs::lua50::{undump as undump50, Proto as Proto50};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Parsed Lua 4.0 or Lua 5.0 mission script.
pub enum Script {
    Lua40(Proto40),
    Lua50(Proto50),
}

impl Script {
    pub fn string_constants(&self) -> BTreeSet<String> {
        match self {
            Self::Lua40(p) => p.string_constants().into_iter().collect(),
            Self::Lua50(p) => p
                .string_constants()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }

    pub fn as_lua50(&self) -> Option<&Proto50> {
        match self {
            Self::Lua50(p) => Some(p),
            Self::Lua40(_) => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SpaceSystem {
    pub kind: String,
    pub names: Vec<String>,
    pub text: String,
    pub att_vo: String,
    pub def_vo: String,
    pub u: f64,
    pub v: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SpaceObjective {
    pub side: String,
    pub attacker: bool,
    pub text: String,
    pub fighters: String,
    pub win_vo: String,
    pub lose_vo: String,
    pub systems: Vec<SpaceSystem>,
}

#[derive(Debug, Clone, Default)]
pub struct SpaceScripted {
    pub kind: usize,
    pub index: usize,
    pub up: bool,
    pub texts: Vec<(String, i64)>,
    pub vos: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default)]
pub struct SpaceFacts {
    pub critical: Vec<(String, String, i64)>,
    pub shields: Vec<(Vec<String>, f64, f64, String)>,
    pub destroyables: Vec<Vec<Vec<String>>>,
    pub turrets: Vec<(i64, String, Vec<String>)>,
    pub frigate_turrets: Vec<(String, Vec<String>)>,
    pub objectives: Vec<SpaceObjective>,
    pub lock_shields: Vec<usize>,
    pub scripted: Vec<SpaceScripted>,
    pub links_only: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CtfFlag {
    pub name: String,
    pub home_region: String,
    pub capture_region: String,
    pub geometry: Option<String>,
    pub carried_geometry: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CtfFacts {
    pub two_flag: bool,
    pub flag: String,
    pub home_region: String,
    pub capture_region_att: String,
    pub capture_region_def: String,
    pub cap_region_dummy_att: Option<String>,
    pub cap_region_dummy_def: Option<String>,
    pub hide_cps: bool,
    pub score_limit: i64,
    pub score_limit_sides: Option<(i64, i64)>,
    pub goal_weights: Option<(i64, i64)>,
    pub timed_death_regions: Vec<(String, i64, i64, i64)>,
    pub flags: Vec<CtfFlag>,
}

#[derive(Debug, Clone, Default)]
pub struct CampaignMeta {
    pub intro_movie: Option<String>,
    pub outro_movie: Option<String>,
    pub mid_movies: Vec<String>,
    pub delay_victory_time: f64,
    pub initial_properties: Vec<(String, String, String)>,
    pub ambushes: Vec<(String, i64, i64, Option<String>)>,
    pub infinite_tickets: (bool, bool),
}

/// Complete built mission ready for RON emission.
#[derive(Debug, Clone, Default)]
pub struct Mission {
    pub key: String,
    pub game: String,
    pub era: String,
    pub ps2: String,
    pub pc: Option<String>,
    pub checked: bool,
    pub prov: Vec<String>,
    pub dis: Vec<String>,
    pub missing: Vec<String>,
    pub space: Option<SpaceFacts>,
    pub world_events: Option<WorldEvents>,
    pub ctf: Option<CtfFacts>,
    pub hunt: bool,
    pub layers: Vec<String>,
    pub d_layers: Vec<String>,
    pub campaign: Option<CampaignMeta>,
    pub teams: Vec<(String, i64, i64)>,
    pub classes: Vec<Vec<ClassEntry>>,
    pub class_whitelist: Vec<Option<Vec<String>>>,
    pub allow_ai_spawn: Vec<Option<bool>>,
    pub allow_side_select: Option<bool>,
    pub forced_player_team: Option<i64>,
    pub local_teams: Vec<(i64, i64, Vec<ClassEntry>)>,
    pub local_team_relations: Vec<(i64, i64, bool)>,
    pub heroes: Vec<(i64, String)>,
    pub class_load_order: Vec<(String, String)>,
    pub objectives: Vec<(String, String)>,
    pub cap: i64,
    pub spawn: (f64, f64),
    pub attacking: Option<i64>,
    pub death_regions: Vec<String>,
    pub cps: Vec<(String, i64)>,
    pub posts: Vec<String>,
    pub killed: Vec<String>,
    pub vo_bleed: Vec<(i64, i64, String, bool)>,
    pub vo_low: Vec<(i64, i64, String, f64, bool)>,
    pub vo_oob: Vec<(i64, String)>,
    pub mus_amb: Vec<(i64, f64, String, i64, bool)>,
    pub mus_vic: Vec<(i64, String)>,
    pub mus_def: Vec<(i64, String)>,
    pub birds: Vec<(f64, String)>,
    pub sound: Vec<(String, String)>,
    pub shots: Vec<[f64; 7]>,
    pub ai_view: Option<f64>,
    pub ai_aggr: Vec<(i64, f64)>,
    pub ai_snipe: Option<f64>,
    pub ai_no_capture: Vec<(String, i64)>,
    pub fly: Option<f64>,
    pub fly_min: Option<f64>,
    pub fly_ai_max: Option<f64>,
    pub fly_ai_min: Option<f64>,
    pub ground_flyer_map: bool,
    pub landing_regions: Vec<String>,
    pub particle_lod_bias: Option<f64>,
    pub door_locks: Vec<(String, bool)>,
    pub arc_blocks: Vec<(String, bool)>,
    pub barriers: Vec<(String, bool)>,
    pub facts: MissionFacts,
}

/// Shared context holding script paths, table-only flags, and gameplay references.
pub struct BuildCtx {
    pub ps2_bf1: PathBuf,
    pub ps2_bf2: PathBuf,
    pub ps2_only: bool,
    pub table_only_games: BTreeSet<String>,
    pub references: BTreeMap<String, GameReference>,
}

impl BuildCtx {
    pub fn load_ps2(&self, game: &str, script: &str) -> Result<Option<Script>> {
        if self.table_only_games.contains(game) {
            return Ok(None);
        }
        self.load_ps2_raw(game, script)
    }

    pub fn load_ps2_raw(&self, game: &str, script: &str) -> Result<Option<Script>> {
        let dir = if game == "bf1" {
            &self.ps2_bf1
        } else {
            &self.ps2_bf2
        };
        let path = dir.join(format!("{script}.luac"));
        if !path.is_file() {
            return Ok(None);
        }
        let body = std::fs::read(&path)?;
        parse_script_bytes(&body)
    }

    pub fn load_donor_script(&self, game: &str, script: &str) -> Result<Option<Script>> {
        let Some(reference) = self.references.get(game) else {
            return Ok(None);
        };
        let Some(body) = reference.source_scripts.get(&script.to_ascii_lowercase()) else {
            return Ok(None);
        };
        if game == "bf1" {
            Ok(Some(Script::Lua40(undump40(body)?)))
        } else {
            Ok(Some(Script::Lua50(undump50(body)?)))
        }
    }

    pub fn load_campaign_script(&self, game: &str, script: &str) -> Result<Option<Script>> {
        if let Some(s) = self.load_ps2(game, script)? {
            return Ok(Some(s));
        }
        if self.table_only_games.contains(game) {
            if let Some(s) = self.load_ps2_raw(game, script)? {
                return Ok(Some(s));
            }
        }
        self.load_donor_script(game, script)
    }

    pub fn is_optional_missing(&self, game: &str, script: &str) -> Result<bool> {
        if !is_optional_script(script) {
            return Ok(false);
        }
        if self.load_ps2(game, script)?.is_some() {
            return Ok(false);
        }
        let in_ref = self
            .references
            .get(game)
            .is_some_and(|r| r.missions.contains_key(&script.to_ascii_lowercase()));
        Ok(!in_ref)
    }

    fn space_templates(&self) -> Result<Option<SpaceTemplates>> {
        let osa = match self.load_ps2("bf2", "objectivespaceassault")? {
            Some(s) => Some(s),
            None => self.load_donor_script("bf2", "objectivespaceassault")?,
        };
        let linked_ps2 = self.load_ps2("bf2", "linkedshields")?;
        let donor_shields = linked_ps2.is_none() || self.references.contains_key("bf2");
        let linked = match linked_ps2 {
            Some(s) => Some(s),
            None => self.load_donor_script("bf2", "linkedshields")?,
        };
        let (Some(Script::Lua50(osa_p)), Some(Script::Lua50(linked_p))) = (osa, linked) else {
            return Ok(None);
        };
        Ok(Some(load_space_templates(
            &osa_p,
            &linked_p,
            donor_shields,
        )?))
    }

    /// Build a single Instant Action / Space / CTF / Hunt mission.
    pub fn build_mission(
        &self,
        key: &str,
        game: &str,
        era: &str,
        ps2_name: &str,
        native_encounter: bool,
    ) -> Result<Mission> {
        let mut m = Mission {
            key: key.to_owned(),
            game: game.to_owned(),
            era: era.to_owned(),
            ps2: ps2_name.to_owned(),
            pc: None,
            ..Mission::default()
        };

        let ps2_loaded = self.load_ps2(game, ps2_name)?;
        let has_ps2_source = ps2_loaded.is_some();
        let script = match ps2_loaded {
            Some(s) => Some(s),
            None => self.load_donor_script(game, ps2_name)?,
        };
        m.checked = has_ps2_source;

        let mode = mission_mode(ps2_name);
        let mut ps2_facts: Option<MissionFacts> = None;
        let mut common_script: Option<Script> = None;

        if let Some(ref sc) = script {
            if is_space_script(ps2_name) {
                let Script::Lua50(ref f_proto) = sc else {
                    bail!("{game}/{ps2_name}: space script is not Lua 5.0");
                };
                let shared_name = format!(
                    "{}_cmn",
                    ps2_name
                        .rsplit_once('_')
                        .map(|(a, _)| a)
                        .unwrap_or(ps2_name)
                );
                let mut cmn = if ps2_name.starts_with("spa6")
                    || ps2_name.starts_with("spa7")
                    || ps2_name.starts_with("spa8")
                    || ps2_name.starts_with("spa9")
                {
                    self.load_ps2(game, &shared_name)?
                } else {
                    None
                };
                if cmn.is_none() {
                    cmn = self.load_donor_script(game, &shared_name)?;
                }
                common_script = cmn;
                let f_tree = ProtoTree::build(f_proto, 0);
                let c_tree = common_script
                    .as_ref()
                    .and_then(Script::as_lua50)
                    .map(|p| ProtoTree::build(p, 100_000));
                let calls = mission_calls50(&f_tree, c_tree.as_ref());
                let mut chunks: Vec<&ProtoTree<'_>> = Vec::new();
                if let Some(ref ct) = c_tree {
                    chunks.push(ct);
                }
                chunks.push(&f_tree);
                if mode == "ass" {
                    let Some(tmpls) = self.space_templates()? else {
                        bail!("{game}/{ps2_name}: missing Space Assault templates");
                    };
                    m.space = Some(space_facts50(&calls, &chunks, &tmpls)?);
                } else {
                    let ctf = ctf_facts50(&f_tree, true).ok_or_else(|| {
                        anyhow!("{game}/{ps2_name}: missing One-Flag CTF objective")
                    })?;
                    m.ctf = Some(ctf);
                    if let Some(tmpls) = self.space_templates()? {
                        m.space = space_links50(&calls, &chunks, &tmpls)?;
                    }
                }
                ps2_facts = Some(startup_mission_facts50(&calls, &f_tree, c_tree.as_ref())?);
            } else {
                let calls = match sc {
                    Script::Lua40(p) => calls40(p)?,
                    Script::Lua50(p) => {
                        let tree = ProtoTree::build(p, 0);
                        let mut globs = BTreeMap::new();
                        let mut out = Vec::new();
                        calls50(&tree, tree.root_id(), &mut globs, &[], true, &mut out);
                        out
                    }
                };
                if mode == "1flag" || mode == "ctf" {
                    let Script::Lua50(ref f_proto) = sc else {
                        bail!("{game}/{ps2_name}: CTF script is not Lua 5.0");
                    };
                    let f_tree = ProtoTree::build(f_proto, 0);
                    ps2_facts = Some(ground_ctf_facts50(&calls, &f_tree)?);
                    let mut ctf = if mode == "1flag" {
                        ctf_facts50(&f_tree, false).ok_or_else(|| {
                            anyhow!("{game}/{ps2_name}: missing One-Flag CTF objective")
                        })?
                    } else {
                        ctf2_facts50(&calls).ok_or_else(|| {
                            anyhow!("{game}/{ps2_name}: missing two-flag CTF objective")
                        })?
                    };
                    m.layers = map_sublevels50(&calls);
                    let lower = ps2_name.to_ascii_lowercase();
                    if let Some((a, b)) = ctf_side_targets(&lower) {
                        if !(2 * a.max(b) <= 3 * a.min(b) && a.min(b) >= 1) {
                            bail!("{game}/{ps2_name}: per-side targets ({a}, {b}) pass 60/40");
                        }
                        ctf.score_limit_sides = Some((a, b));
                    }
                    ctf.goal_weights = ctf_goal_weights(&lower);
                    ctf.timed_death_regions = timed_death_regions50(&calls, &f_tree);
                    m.ctf = Some(ctf);
                } else {
                    ps2_facts = Some(facts_from_calls(&calls)?);
                }
                if mode == "hunt" {
                    m.hunt = hunt_facts(&calls)?;
                }
            }
        } else {
            m.prov.push(format!(
                "every value (no PS2 script {ps2_name}.luac to check against)"
            ));
        }

        if (mode == "ctf" || mode == "1flag") && !is_space_script(ps2_name) && m.ctf.is_none() {
            bail!("{game}/{ps2_name}: no script to read the flag objective from");
        }

        let canonical = self
            .references
            .get(game)
            .and_then(|r| r.missions.get(&ps2_name.to_ascii_lowercase()));
        let is_hunt = mode == "hunt";
        if let Some(canon) = canonical {
            let base = ps2_facts.unwrap_or_default();
            ps2_facts = Some(overlay_facts(
                &base,
                canon,
                !has_ps2_source && !(is_hunt || native_encounter),
                &format!("{game}/{ps2_name}"),
                false,
            )?);
            if !has_ps2_source {
                m.prov = vec![
                    "PS2 declaration table; donor presentation; dynamic callbacks remain unmeasured"
                        .to_owned(),
                ];
            }
        } else if self.references.contains_key(game)
            && !(script.is_some() && (is_hunt || native_encounter))
        {
            bail!("{game}/{ps2_name}: no canonical mission correction record");
        }

        let d = ps2_facts.unwrap_or_default();
        if is_hunt
            && (!m.hunt
                || [1i64, 2].iter().any(|t| {
                    d.classes.get(t).is_none_or(Vec::is_empty)
                        || d.units.get(t).copied().unwrap_or(0) == 0
                }))
        {
            bail!("{game}/{ps2_name}: missing Hunt teams");
        }

        m.d_layers = d.layers.clone();
        m.vo_bleed = d.vo_bleed.clone();
        m.vo_low = d.vo_low.clone();
        m.vo_oob = d.vo_oob.clone();
        m.mus_amb = d.mus_amb.clone();
        m.mus_vic = d.mus_vic.clone();
        m.mus_def = d.mus_def.clone();
        m.birds = (0..d.bird_count)
            .map(|i| {
                d.bird_types
                    .get(&i)
                    .cloned()
                    .unwrap_or_else(|| (1.0, String::new()))
            })
            .collect();
        m.sound = d.sound.clone();
        m.shots = d.shots.clone();
        m.class_load_order = if game == "bf2" {
            d.class_load_order.clone()
        } else {
            Vec::new()
        };
        m.ai_view = d.ai_view;
        m.ai_aggr = d.ai_aggr.iter().map(|(&k, &v)| (k, v)).collect();
        m.ai_snipe = d.ai_snipe;
        m.ai_no_capture = d
            .ai_capture
            .iter()
            .filter_map(|((name, t), allow)| (!allow).then_some((name.clone(), *t)))
            .collect();
        for (name, v) in &d.ai_damage {
            if *v != 0.0 {
                m.prov.push(format!(
                    "SetAIDamageThreshold('{name}', {v}) is not carried"
                ));
            }
        }
        m.fly = d.fly;
        m.fly_min = d.fly_min;
        m.fly_ai_max = d.fly_ai_max;
        m.fly_ai_min = d.fly_ai_min;
        m.ground_flyer_map = d.ground_flyer_map;
        m.landing_regions = d.landing_regions.clone();
        m.particle_lod_bias = d.particle_lod_bias;

        let strings = script
            .as_ref()
            .map(Script::string_constants)
            .unwrap_or_default();

        if let Some(Script::Lua50(ref f_proto)) = script {
            if game == "bf2" {
                let f_tree = ProtoTree::build(f_proto, 0);
                m.door_locks = door_locks50(&f_tree);
                m.arc_blocks = arc_calls50(&f_tree);
                m.barriers = barrier_calls50(&f_tree);
                if !is_space_script(ps2_name) {
                    m.world_events = world_events50(&f_tree, mode);
                } else {
                    let c_tree = common_script
                        .as_ref()
                        .and_then(Script::as_lua50)
                        .map(|p| ProtoTree::build(p, 100_000));
                    for (verb, args) in hangar_war_calls50(&f_tree, c_tree.as_ref()) {
                        if let Some(first) = args.first().and_then(Val::as_str) {
                            if verb == BARRIER_VERBS[0] || verb == BARRIER_VERBS[1] {
                                m.barriers
                                    .push((first.to_owned(), verb == BARRIER_VERBS[0]));
                            } else if verb == ARC_VERBS[0] || verb == ARC_VERBS[1] {
                                m.arc_blocks.push((first.to_owned(), verb == ARC_VERBS[0]));
                            } else if verb == "SetProperty"
                                && args.len() >= 3
                                && args[1]
                                    .as_str()
                                    .is_some_and(|k| k.eq_ignore_ascii_case("islocked"))
                            {
                                let locked = match &args[2] {
                                    Val::Num(n) => *n == 1.0,
                                    Val::Str(s) => s == "1",
                                    _ => false,
                                };
                                m.door_locks.push((first.to_owned(), locked));
                            }
                        }
                    }
                }
            }
        }
        if script.is_some() && !has_ps2_source {
            if let Some(locks) = ps2_door_locks(&ps2_name.to_ascii_lowercase()) {
                m.door_locks = locks;
            }
        }
        for &(arc, blk) in ctf_arc_fixes(&ps2_name.to_ascii_lowercase()) {
            m.arc_blocks.push((arc.to_owned(), blk));
        }

        // Teams (PS2-only path: pc dict is empty).
        for t in [1i64, 2] {
            let fac_raw = match d.names.get(&t) {
                Some(s) => s.clone(),
                None => {
                    m.prov.push(format!(
                        "team {t} faction: neither source has it; engine default used"
                    ));
                    "unknown".to_owned()
                }
            };
            let fac_a = assault_side(&fac_raw);
            let fac = if m.hunt {
                hunt_faction(fac_a).to_owned()
            } else {
                fac_a.to_owned()
            };
            let units = match d.units.get(&t) {
                Some(&u) => u,
                None => {
                    m.prov.push(format!(
                        "team {t} units: neither source has it; engine default used"
                    ));
                    if game == "bf2" {
                        20
                    } else {
                        25
                    }
                }
            };
            let tickets = match d.tickets.get(&t) {
                Some(&tk) => tk,
                None => {
                    m.prov.push(format!(
                        "team {t} tickets: neither source has it; engine default used"
                    ));
                    if game == "bf2" {
                        150
                    } else {
                        200
                    }
                }
            };
            m.teams.push((fac, units, tickets));
        }

        m.objectives = self.conquest_objectives(key, mode, &d, &mut m)?;
        m.heroes = mission_heroes(game, mode, &d)?;
        if game == "bf1" && mode == "con" {
            m.heroes = m
                .heroes
                .into_iter()
                .map(|(team, hero)| {
                    let fac = &m.teams[(team - 1) as usize].0;
                    let replaced = bf1_conquest_hero_override(key, era, fac)
                        .map(str::to_owned)
                        .unwrap_or(hero);
                    (team, replaced)
                })
                .collect();
        }

        m.classes = vec![
            d.classes.get(&1).cloned().unwrap_or_default(),
            d.classes.get(&2).cloned().unwrap_or_default(),
        ];
        m.local_teams = d
            .units
            .iter()
            .filter(|(&t, &u)| t >= 3 && u > 0)
            .map(|(&t, &u)| (t, u, d.classes.get(&t).cloned().unwrap_or_default()))
            .collect();
        m.local_team_relations = d.local_team_relations.clone();

        m.cap = if let Some(nb) = d.numbots.filter(|&v| v != 0) {
            nb
        } else if game == "bf1" {
            m.teams[0].1.max(m.teams[1].1)
        } else {
            16
        };

        m.spawn = match d.spawn {
            Some(sp) => sp,
            None => {
                m.prov.push(
                    "spawn delay/interval: neither source has it; mission default used".to_owned(),
                );
                (10.0, 0.25)
            }
        };
        m.attacking = d.attacking;
        m.death_regions = d.death_regions.clone();
        m.cps = d.cps.clone();
        m.posts = d.posts.clone();
        m.killed = d.killed.clone();

        // Verify every RON string exists in the PS2 constant table when checked.
        if m.checked {
            let mut check_strs: Vec<&str> = Vec::new();
            for s in &m.death_regions {
                check_strs.push(s);
            }
            for (s, _) in &m.cps {
                check_strs.push(s);
            }
            for s in &m.posts {
                check_strs.push(s);
            }
            for s in &m.killed {
                check_strs.push(s);
            }
            for (_, _, classes) in &m.local_teams {
                for (name, _, _) in classes {
                    check_strs.push(name);
                }
            }
            for s in check_strs {
                if !strings.contains(s) {
                    m.missing.push(s.to_owned());
                    m.prov.push(format!(
                        "string '{s}' is not in the PS2 {ps2_name} constant table"
                    ));
                }
            }
        }
        m.facts = d;
        Ok(m)
    }

    fn conquest_objectives(
        &self,
        key: &str,
        mode: &str,
        facts: &MissionFacts,
        m: &mut Mission,
    ) -> Result<Vec<(String, String)>> {
        if mode != "con" {
            return Ok(Vec::new());
        }
        let Some(borrow) = destroyable_objective_borrow(key) else {
            return Ok(Vec::new());
        };
        let (rows, names): (Vec<(i64, String)>, BTreeMap<i64, String>) = match borrow {
            None => {
                let mut nm = BTreeMap::new();
                nm.insert(1, m.teams[0].0.clone());
                nm.insert(2, m.teams[1].0.clone());
                (facts.objectives.clone(), nm)
            }
            Some((bgame, bscript)) => {
                let f = match self.load_ps2(bgame, bscript)? {
                    Some(s) => s,
                    None => match self.load_donor_script(bgame, bscript)? {
                        Some(s) => s,
                        None => {
                            m.prov.push(format!(
                                "objective lines: no PS2 script {bscript}.luac to borrow"
                            ));
                            return Ok(Vec::new());
                        }
                    },
                };
                let calls = match f {
                    Script::Lua40(ref p) => calls40(p)?,
                    Script::Lua50(ref p) => {
                        let tree = ProtoTree::build(p, 0);
                        let mut globs = BTreeMap::new();
                        let mut out = Vec::new();
                        calls50(&tree, tree.root_id(), &mut globs, &[], true, &mut out);
                        out
                    }
                };
                let lent = facts_from_calls(&calls)?;
                (lent.objectives, lent.names)
            }
        };
        let mut out = Vec::new();
        for (t, k) in rows {
            if let Some(fac) = names.get(&t) {
                if matches!(fac.as_str(), "all" | "imp" | "rep" | "cis") {
                    out.push((fac.clone(), k));
                }
            }
        }
        Ok(out)
    }

    /// Build a BF1 Hunt adaptation mission (gen_missions.bf1_hunt).
    pub fn build_bf1_hunt(&self, key: &str, era: &str) -> Result<Mission> {
        let Some((source, army, native, faction)) = bf1_hunt_spec(key) else {
            bail!("{key}: not a BF1 Hunt map");
        };
        let mut m = self.build_mission(key, "bf1", era, source, true)?;
        let d = m.facts.clone();
        for team in [army, native] {
            if d.classes.get(&team).is_none_or(Vec::is_empty)
                || d.units.get(&team).copied().unwrap_or(0) == 0
            {
                bail!("{key}: missing BF1 Hunt encounter roster in {source}");
            }
        }
        let army_orig_fac = d.names.get(&army).cloned().unwrap_or_default();
        m.teams = vec![
            (
                army_orig_fac.clone(),
                *d.units.get(&army).unwrap(),
                NO_TICKET_LIMIT,
            ),
            (
                faction.to_owned(),
                *d.units.get(&native).unwrap(),
                NO_TICKET_LIMIT,
            ),
        ];
        m.classes = vec![
            d.classes.get(&army).cloned().unwrap_or_default(),
            d.classes.get(&native).cloned().unwrap_or_default(),
        ];
        let mut army_replaced = false;
        if let Some(roster) = bf1_hunt_roster(key) {
            army_replaced = roster.army_faction != army_orig_fac;
            m.teams = vec![
                (
                    roster.army_faction.to_owned(),
                    roster.army_units,
                    NO_TICKET_LIMIT,
                ),
                (faction.to_owned(), roster.native_units, NO_TICKET_LIMIT),
            ];
            m.classes = vec![
                roster
                    .army_classes
                    .iter()
                    .map(|&(c, mn, mx)| (c.to_owned(), mn, mx))
                    .collect(),
                roster
                    .native_classes
                    .iter()
                    .map(|&(c, mn, mx)| (c.to_owned(), mn, mx))
                    .collect(),
            ];
        }
        m.heroes.clear();
        m.class_load_order = d.class_load_order.clone();
        m.local_teams.clear();
        m.attacking = Some(1);
        m.cap = m.teams[0].1.max(m.teams[1].1);
        m.hunt = true;
        m.posts.clear();
        m.cps.clear();
        m.killed.clear();
        m.objectives.clear();
        m.ai_no_capture.clear();
        m.ai_aggr = [(1i64, army), (2i64, native)]
            .into_iter()
            .filter_map(|(target, team)| d.ai_aggr.get(&team).map(|&v| (target, v)))
            .collect();

        let map_team = |team: i64, is_vo: bool| -> Option<i64> {
            if team == native {
                Some(2)
            } else if !army_replaced || !is_vo {
                if team == army {
                    Some(1)
                } else {
                    None
                }
            } else {
                None
            }
        };

        m.vo_bleed = m
            .vo_bleed
            .into_iter()
            .filter_map(|(l, t, n, f)| Some((map_team(l, true)?, t, n, f)))
            .collect();
        m.vo_low = m
            .vo_low
            .into_iter()
            .filter_map(|(l, t, n, x, f)| Some((map_team(l, true)?, t, n, x, f)))
            .collect();
        m.vo_oob = m
            .vo_oob
            .into_iter()
            .filter_map(|(t, n)| Some((map_team(t, true)?, n)))
            .collect();
        m.mus_amb = m
            .mus_amb
            .into_iter()
            .filter_map(|(t, x, n, st, f)| Some((map_team(t, false)?, x, n, st, f)))
            .collect();
        m.mus_vic = m
            .mus_vic
            .into_iter()
            .filter_map(|(t, n)| Some((map_team(t, false)?, n)))
            .collect();
        m.mus_def = m
            .mus_def
            .into_iter()
            .filter_map(|(t, n)| Some((map_team(t, false)?, n)))
            .collect();

        Ok(m)
    }
}

pub fn mission_heroes(game: &str, mode: &str, facts: &MissionFacts) -> Result<Vec<(i64, String)>> {
    let heroes: Vec<(i64, String)> = facts.heroes.iter().map(|(&t, n)| (t, n.clone())).collect();
    if game != "bf1" {
        return Ok(heroes);
    }
    if mode != "con" {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(heroes.len());
    for (team, name) in heroes {
        let mapped = bf1_hero_class(&name)
            .ok_or_else(|| anyhow!("unmapped BF1 hero class: {}", name.to_ascii_lowercase()))?;
        out.push((team, mapped.to_owned()));
    }
    Ok(out)
}

pub fn parse_script_bytes(body: &[u8]) -> Result<Option<Script>> {
    if body.len() < 5 || &body[..4] != b"\x1bLua" {
        return Ok(None);
    }
    if body[4] == 0x40 {
        Ok(Some(Script::Lua40(undump40(body)?)))
    } else {
        Ok(Some(Script::Lua50(undump50(body)?)))
    }
}
