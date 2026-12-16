//! `bake galactic`: the Galactic Conquest galaxy definition (`galactic/galaxy.ron`,
//! schema `manifest::galactic`, plan `analysis/plan/GALACTIC_CONQUEST.md` §4.1, packet P1).
//!
//! The stock layer is read from the BF2 shell's Galactic Conquest data scripts in
//! `SHELL.LVL` (`ifs_freeform_init_common/cw/gcw`, `start_<scenario>`, `purchase_tech`,
//! `purchase_unit`, `fleet`, `ai`). They are never run: the bounded static evaluator in
//! `mungefs::lua50` walks their straight-line table constructors, calling each init
//! function with a stub `this`. openbf's layer (`galactic/openbf_layer.rs`) is then merged
//! over it: the bodies and the sites of every BF1 and BF2 map, era-tagged lanes, and every
//! rulebook value copies disagree on.
//!
//! The step never fails a rebake. A source it cannot read, tables that do not validate, a
//! merge that breaks a rule, or a reader that panics logs the reason and writes nothing, so
//! Galactic Conquest stays unavailable; any `galaxy.ron` from an earlier run is removed before
//! the source is read, and the new one is written through a temporary file and a rename. A
//! copy whose scripts' digest is not in the layer's `known_sources` only warns; a corrupt one
//! is refused: every string the stock layer reads must be identifier-shaped, every scene name
//! (anchors, models, fleet classes and explosions, card meshes, deleted entities) must be in
//! the baked galaxy scene (`bf2_gal1`, so the step runs after it), side codes and text keys
//! must be openbf's, the evaluator must not have stopped early, the merged lanes must be the
//! pinned graph (`PINNED_LANES`) and the whole result the pinned galaxy (`PINNED_GALAXY`), so
//! every copy that bakes gives the same galaxy.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use manifest::galactic::{
    apply_layer_bodies, union_lanes, AiTuning, Anchor, Body, Card, CardHint, EraDef, GalaxyDef,
    GalaxyLayer, Lane, LaneEras, Retired, Scenario, SideDef, SiteMarker, SiteRole, SiteValues,
    GALAXY_FORMAT,
};
pub use manifest::galactic::{era_lanes, era_nodes, hops, validate};
use mungefs::lua50::{self, EvalEnv, LuaKey, LuaTable, LuaVal};
use sha2::{Digest, Sha256};

mod openbf_layer;

/// openbf's layer, committed with the bake (`galactic/openbf_layer.rs`).
pub use openbf_layer::OPENBF_LAYER;

/// The galaxy scene the anchors name.
const SCENE: &str = "bf2_gal1";

/// The two stock eras, in the order their init scripts are read.
const ERAS: [&str; 2] = ["cw", "gcw"];

/// The stock scenarios' start scripts (`ifs_freeform_start_<id>`); the versus starts
/// (`start_cw`, `start_gcw`, `start_custom`) are not scenarios.
const SCENARIOS: [&str; 4] = ["all", "cis", "imp", "rep"];

/// The unit classes a copy's unit cost table may name.
const UNIT_CLASSES: [&str; 8] = [
    "assault", "engineer", "marine", "officer", "pilot", "sniper", "soldier", "special",
];

/// Hint tags that need no site: any site, and the battle modes.
const HINT_MODES: [&str; 4] = ["any", "con", "ctf", "ass"];

/// The scripts the stock layer reads, digested in this order.
const SCRIPTS: [&str; 11] = [
    "ifs_freeform_ai",
    "ifs_freeform_fleet",
    "ifs_freeform_init_common",
    "ifs_freeform_init_cw",
    "ifs_freeform_init_gcw",
    "ifs_freeform_purchase_tech",
    "ifs_freeform_purchase_unit",
    "ifs_freeform_start_all",
    "ifs_freeform_start_cis",
    "ifs_freeform_start_imp",
    "ifs_freeform_start_rep",
];

/// The merged galaxy's lane graph, pinned: `(lanes in all, CW lanes, GCW lanes, sha-256 of
/// the lane list as `lanes_text` writes it)`. A copy whose stock lanes differ (an extra or a
/// missing lane) would bake another graph, so it is refused rather than warned about; the
/// openbf layer, not the copy, decides the graph. Change it with the layer, in one commit
/// (the test `known_copies_bake_the_pinned_graph` prints the new value).
pub const PINNED_LANES: (usize, usize, usize, &str) = (
    49,
    46,
    45,
    "8cd3c519be082a3d5dda48107022aeed31e92a942c11bec4faf0f581f99b9fb8",
);

/// sha-256 of the whole `galaxy.ron` every accepted copy bakes. The stock layer is read and
/// cross-checked, but a copy whose tables would bake anything else (a value, lane, name or
/// cost that differs, which a corrupted byte can also cause) is refused, so every player who
/// has Galactic Conquest has the same galaxy. Raised with the openbf layer or the schema, in
/// one commit (`known_copies_bake_the_pinned_graph` prints the new value).
pub const PINNED_GALAXY: &str = "402e5919f867737e2384c04581f03082ccc5a85e9862032c1fd3b3a3f25a9882";

/// Base-to-base hops the originals have, kept for every copy: `(era, from, to, hops)`.
pub const PINNED_HOPS: [(&str, &str, &str, usize); 2] =
    [("gcw", "hot", "end", 9), ("cw", "geo", "kam", 2)];

/// Where the shell came from (console disc extraction or PC loose LVL directory).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Console,
    PcLvlDir,
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Written {
        path: PathBuf,
        digest: String,
        /// The copy the digest names, when known.
        copy: Option<String>,
    },
    Skipped(String),
}

/// One era's stock tables, ids as the scripts spell them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EraStock {
    /// GC team number (1, 2) -> side code.
    pub team_code: BTreeMap<i64, String>,
    /// Node -> the nodes its list names.
    pub destinations: BTreeMap<String, Vec<String>>,
    pub planet_values: BTreeMap<String, SiteValues>,
    pub space_value: (u32, u32),
    pub space_missions: Vec<String>,
    /// Planet -> its Conquest mission.
    pub planet_missions: BTreeMap<String, String>,
    pub team_names: BTreeMap<i64, String>,
    pub base_names: BTreeMap<i64, String>,
    pub fleet_names: BTreeMap<i64, String>,
    pub fleet_classes: BTreeMap<i64, String>,
    pub fleet_icons: BTreeMap<i64, String>,
    pub fleet_strokes: BTreeMap<i64, String>,
    pub fleet_explosions: BTreeMap<i64, String>,
    pub bases: BTreeMap<i64, String>,
    pub starts: BTreeMap<i64, Vec<String>>,
    /// Scene entities the era's `Setup` deletes.
    pub deleted: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioStock {
    pub era: String,
    /// The team every controller is bound to.
    pub human_team: i64,
    /// Planet -> team.
    pub planet_team: BTreeMap<String, i64>,
    /// A `planetStart` the start script sets itself (stock: none; the era's is used).
    pub own_starts: Option<BTreeMap<i64, Vec<String>>>,
    /// `planetFleet` entries `Start` fixed to a planet (stock: none, each is a random pick
    /// from the era's `planetStart`).
    pub fixed_fleets: BTreeMap<i64, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardStock {
    pub name: String,
    pub bonus: String,
    pub mesh: String,
    /// `(pattern over the mission name, weight)`, first match wins.
    pub hints: Vec<(String, u32)>,
}

/// Everything the stock layer reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Stock {
    pub eras: BTreeMap<String, EraStock>,
    pub scenarios: BTreeMap<String, ScenarioStock>,
    pub cards: Vec<CardStock>,
    pub units: BTreeMap<String, u32>,
    /// By fleets owned.
    pub fleet_costs: Vec<u32>,
    pub start_credits: u32,
    pub ai: AiTuning,
}

/// The names the baked galaxy scene holds: every quoted string in `bf2_gal1`'s manifest,
/// classes and effects (instance names, classes, models, effect names).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SceneNames(pub BTreeSet<String>);

impl SceneNames {
    /// Read from a baked `bf2_gal1` directory.
    pub fn read(dir: &Path) -> Result<Self, String> {
        let mut names = BTreeSet::new();
        for file in ["manifest.ron", "classes.ron", "effects.ron"] {
            let path = dir.join(file);
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("no galaxy scene: cannot read {}: {e}", path.display()))?;
            names.extend(quoted_strings(&text));
        }
        Ok(Self(names))
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

/// Every `"..."` in RON text (no escapes in the names this looks for).
fn quoted_strings(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split('"').skip(1).step_by(2).map(str::to_owned)
}

/// openbf's layer, parsed.
pub fn openbf_layer() -> Result<GalaxyLayer, String> {
    ron::from_str(OPENBF_LAYER).map_err(|e| format!("openbf galaxy layer: {e}"))
}

/// Bake `out_dir/galaxy.ron` from `shell_lvl`, checking scene names against the baked
/// `scene_dir` (`bf2_gal1`). Never returns an error: a failure is the `Skipped` reason, and
/// leaves no `galaxy.ron` behind.
pub fn bake(shell_lvl: &Path, scene_dir: &Path, out_dir: &Path, source: Source) -> Outcome {
    let path = out_dir.join("galaxy.ron");
    // A stale galaxy from an earlier copy must not survive this run, whatever happens next.
    let _ = std::fs::remove_file(&path);
    let run = std::panic::catch_unwind(|| bake_inner(shell_lvl, scene_dir, &path, source));
    let outcome = match run {
        Ok(Ok((digest, copy))) => Outcome::Written { path, digest, copy },
        Ok(Err(reason)) => Outcome::Skipped(reason),
        Err(_) => Outcome::Skipped("the galaxy reader panicked".into()),
    };
    if let Outcome::Skipped(_) = &outcome {
        let _ = std::fs::remove_file(out_dir.join("galaxy.ron"));
    }
    match &outcome {
        Outcome::Written { path, digest, copy } => {
            match copy {
                Some(copy) => println!("galactic: shell scripts are the {copy} copy"),
                None => println!(
                    "galactic: warning: unknown shell scripts (digest {digest}); their tables validated"
                ),
            }
            println!("galactic: wrote {}", path.display());
        }
        Outcome::Skipped(reason) => {
            println!("galactic: no galaxy written ({reason}); Galactic Conquest stays unavailable")
        }
    }
    outcome
}

fn bake_inner(
    shell_lvl: &Path,
    scene_dir: &Path,
    path: &Path,
    _source: Source,
) -> Result<(String, Option<String>), String> {
    let scene = SceneNames::read(scene_dir)?;
    let bytes = std::fs::read(shell_lvl)
        .map_err(|e| format!("cannot read {}: {e}", shell_lvl.display()))?;
    let (def, digest, copy) = build(&bytes, &scene)?;
    let text = to_ron(&def)?;
    let dir = path.parent().ok_or("galaxy path has no directory")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(".galaxy.ron.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot write {}: {e}", path.display())
    })?;
    Ok((digest, copy))
}

/// The galaxy RON as the bake writes it: LF on every OS, so [`PINNED_GALAXY`] holds on Windows.
pub fn to_ron(def: &GalaxyDef) -> Result<String, String> {
    ron::ser::to_string_pretty(def, crate::pretty())
        .map(|mut s| {
            s.push('\n');
            s
        })
        .map_err(|e| format!("serialize galaxy: {e}"))
}

/// The galaxy from a shell LVL's bytes, with the scripts' digest and the copy it names.
pub fn build(
    shell_lvl: &[u8],
    scene: &SceneNames,
) -> Result<(GalaxyDef, String, Option<String>), String> {
    let scripts = shell_scripts(shell_lvl)?;
    let digest = scripts_digest(&scripts);
    let stock = read_stock(&scripts)?;
    validate_stock(&stock)?;
    let layer = openbf_layer()?;
    let def = merge(&stock, &layer)?;
    validate(&def)?;
    check_scene(&def, &stock, scene)?;
    check_pinned(&def)?;
    let got = sha256_hex(to_ron(&def)?.as_bytes());
    if got != PINNED_GALAXY {
        return Err(format!(
            "the copy's tables give another galaxy than openbf's (galaxy digest {got})"
        ));
    }
    let copy = layer.known_sources.get(&digest).cloned();
    Ok((def, digest, copy))
}

/// The lane list as one line per lane, `a-b:All` or `a-b:cw,gcw`, for `PINNED_LANES`.
pub fn lanes_text(def: &GalaxyDef) -> String {
    def.lanes
        .iter()
        .map(|l| {
            let eras = match &l.eras {
                LaneEras::All => "All".to_owned(),
                LaneEras::Only(e) => e.join(","),
            };
            format!("{}-{}:{eras}\n", l.a, l.b)
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The merged graph is the pinned one (`PINNED_LANES`, `PINNED_HOPS`).
pub fn check_pinned(def: &GalaxyDef) -> Result<(), String> {
    let (all, cw, gcw, digest) = PINNED_LANES;
    let got = (
        def.lanes.len(),
        era_lanes(def, "cw", &[]).len(),
        era_lanes(def, "gcw", &[]).len(),
    );
    if got != (all, cw, gcw) {
        return Err(format!(
            "lane graph differs from openbf's: {got:?} lanes (all, cw, gcw), want {:?}",
            (all, cw, gcw)
        ));
    }
    for (era, from, to, want) in PINNED_HOPS {
        let got = hops(def, era, &[], from, to);
        if got != Some(want) {
            return Err(format!("{era} {from}-{to} is {got:?} hops, want {want}"));
        }
    }
    let got = sha256_hex(lanes_text(def).as_bytes());
    if got != digest {
        return Err(format!(
            "lane graph differs from openbf's (lanes digest {got})"
        ));
    }
    Ok(())
}

/// A name read from a copy's scripts: lower-case letters, digits, `_` and `.` only, so a
/// corrupted byte in a string is refused rather than baked.
fn ident(s: &str, what: &str) -> Result<(), String> {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
    {
        Ok(())
    } else {
        Err(format!("{what} {s:?} is not a name"))
    }
}

/// Every scene name the galaxy uses is in the baked galaxy scene.
pub fn check_scene(def: &GalaxyDef, stock: &Stock, scene: &SceneNames) -> Result<(), String> {
    let need = |name: &str, what: &str| {
        if scene.has(name) {
            Ok(())
        } else {
            Err(format!("{what} {name} is not in the galaxy scene {SCENE}"))
        }
    };
    for (id, body) in &def.bodies {
        match &body.anchor {
            Anchor::Entity(e) | Anchor::Slot(e) => need(e, &format!("{id}'s anchor"))?,
            Anchor::Pos(_) => {}
        }
        if let Some(model) = &body.model {
            need(model, &format!("{id}'s model"))?;
        }
        for (site_id, site) in &body.sites {
            if let SiteMarker::Entity(e) = &site.marker {
                need(e, &format!("{site_id}'s marker"))?;
            }
        }
    }
    for (era_id, era) in &def.eras {
        for (side, d) in &era.side_defs {
            need(&d.fleet_class, &format!("{era_id} {side} fleet class"))?;
            need(
                &d.fleet_explosion,
                &format!("{era_id} {side} fleet explosion"),
            )?;
        }
    }
    for (id, card) in &def.economy.cards {
        need(&card.mesh, &format!("card {id}'s mesh"))?;
    }
    for (era_id, era) in &stock.eras {
        for e in &era.deleted {
            need(e, &format!("{era_id} deleted entity"))?;
        }
    }
    Ok(())
}

/// The GC scripts in a shell LVL, by name.
pub fn shell_scripts(shell_lvl: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let chunks =
        lua50::extract_scripts(shell_lvl).map_err(|e| format!("shell LVL is not readable: {e}"))?;
    let mut out = BTreeMap::new();
    for chunk in chunks {
        let name = chunk.name.to_ascii_lowercase();
        let name = name.strip_suffix(".luac").unwrap_or(&name).to_owned();
        if SCRIPTS.contains(&name.as_str()) {
            out.insert(name, chunk.body);
        }
    }
    if let Some(missing) = SCRIPTS.iter().find(|s| !out.contains_key(**s)) {
        return Err(format!("shell LVL has no {missing} script"));
    }
    Ok(out)
}

/// sha-256 over each read script's name and body, in `SCRIPTS` order.
pub fn scripts_digest(scripts: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hash = Sha256::new();
    for name in SCRIPTS {
        let body = scripts.get(name).map_or(&[][..], Vec::as_slice);
        hash.update(name.as_bytes());
        hash.update((body.len() as u64).to_le_bytes());
        hash.update(body);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ---------------------------------------------------------------- stock layer

pub(crate) fn env_for(scripts: &BTreeMap<String, Vec<u8>>, name: &str) -> Result<EvalEnv, String> {
    let body = scripts
        .get(name)
        .ok_or_else(|| format!("no {name} script"))?;
    let proto = lua50::undump(body).map_err(|e| format!("{name}: {e}"))?;
    let env = lua50::evaluate_toplevel(proto);
    finished(&env, name)?;
    Ok(env)
}

/// The evaluator ran to the end: a run cut short by a bound leaves truncated tables.
pub(crate) fn finished(env: &EvalEnv, script: &str) -> Result<(), String> {
    match &env.stopped {
        Some(why) => Err(format!("{script}: evaluator stopped: {why}")),
        None => Ok(()),
    }
}

/// Call global `func` with a fresh `this` (plus `extra`); returns `this`'s table id.
pub(crate) fn call_with_this(
    env: &mut EvalEnv,
    script: &str,
    func: &str,
    extra: &[LuaVal],
) -> Result<usize, String> {
    let f = env
        .globals
        .get(func)
        .cloned()
        .ok_or_else(|| format!("{script}: no function {func}"))?;
    let this = env
        .new_table()
        .ok_or_else(|| format!("{script}: table limit"))?;
    let mut args = vec![LuaVal::Table(this)];
    args.extend_from_slice(extra);
    if !env.call(&f, &args) {
        return Err(format!("{script}: {func} is not a function"));
    }
    finished(env, script)?;
    Ok(this)
}

/// Call `this.<field>(this)`.
pub(crate) fn call_field(
    env: &mut EvalEnv,
    script: &str,
    this: usize,
    field: &str,
) -> Result<(), String> {
    let f = table(env, &LuaVal::Table(this))
        .and_then(|t| t.get_str(field).cloned())
        .ok_or_else(|| format!("{script}: no {field} function"))?;
    if !env.call(&f, &[LuaVal::Table(this)]) {
        return Err(format!("{script}: {field} is not a function"));
    }
    finished(env, script)
}

pub(crate) fn table<'a>(env: &'a EvalEnv, v: &LuaVal) -> Option<&'a LuaTable> {
    match v {
        LuaVal::Table(id) => env.table(*id),
        _ => None,
    }
}

pub(crate) fn field<'a>(
    env: &'a EvalEnv,
    this: usize,
    name: &str,
    script: &str,
) -> Result<&'a LuaTable, String> {
    env.table(this)
        .and_then(|t| t.get_str(name))
        .and_then(|v| table(env, v))
        .ok_or_else(|| format!("{script}: no {name} table"))
}

fn global_table<'a>(env: &'a EvalEnv, name: &str, script: &str) -> Result<&'a LuaTable, String> {
    env.globals
        .get(name)
        .and_then(|v| table(env, v))
        .ok_or_else(|| format!("{script}: no {name} table"))
}

pub(crate) fn uint(v: &LuaVal, what: &str) -> Result<u32, String> {
    v.as_f64()
        .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
        .map(|n| n as u32)
        .ok_or_else(|| format!("{what} is not a whole number"))
}

pub(crate) fn int(v: &LuaVal, what: &str) -> Result<i64, String> {
    v.as_i64().ok_or_else(|| format!("{what} is not a number"))
}

/// A name: a string, identifier-shaped (`ident`).
fn string(v: &LuaVal, what: &str) -> Result<String, String> {
    let s = raw_string(v, what)?;
    ident(&s, what)?;
    Ok(s)
}

pub(crate) fn raw_string(v: &LuaVal, what: &str) -> Result<String, String> {
    v.as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{what} is not a string"))
}

pub(crate) fn strings(env: &EvalEnv, v: &LuaVal, what: &str) -> Result<Vec<String>, String> {
    let t = table(env, v).ok_or_else(|| format!("{what} is not a list"))?;
    t.array_items()
        .into_iter()
        .map(|s| string(s, what))
        .collect()
}

/// A `{name = value}` table, keys as strings.
pub(crate) fn by_name<'a>(
    t: &'a LuaTable,
    what: &str,
) -> Result<Vec<(&'a str, &'a LuaVal)>, String> {
    t.entries
        .iter()
        .map(|(k, v)| match k {
            LuaKey::Str(s) => ident(s, what).map(|()| (s.as_str(), v)),
            _ => Err(format!("{what} has a key that is not a name")),
        })
        .collect()
}

/// A `{[team] = value}` table (team numbers), skipping the `[0]` neutral entry.
pub(crate) fn by_team<'a>(t: &'a LuaTable, what: &str) -> Result<Vec<(i64, &'a LuaVal)>, String> {
    let mut out = Vec::new();
    for (k, v) in &t.entries {
        match k {
            LuaKey::Int(0) => {}
            LuaKey::Int(n) => out.push((*n, v)),
            _ => return Err(format!("{what} has a key that is not a team")),
        }
    }
    Ok(out)
}

fn team_strings(
    env: &EvalEnv,
    this: usize,
    name: &str,
    script: &str,
) -> Result<BTreeMap<i64, String>, String> {
    let t = field(env, this, name, script)?;
    by_team(t, name)?
        .into_iter()
        .map(|(team, v)| Ok((team, string(v, name)?)))
        .collect()
}

fn read_era(scripts: &BTreeMap<String, Vec<u8>>, era: &str) -> Result<EraStock, String> {
    read_era_spent(scripts, era, 0)
}

/// `read_era` with `spent` evaluator steps already used (a test lowers the budget this way).
fn read_era_spent(
    scripts: &BTreeMap<String, Vec<u8>>,
    era: &str,
    spent: usize,
) -> Result<EraStock, String> {
    let script = format!("ifs_freeform_init_{era}");
    let mut env = env_for(scripts, &script)?;
    env.steps += spent;
    let this = call_with_this(
        &mut env,
        &script,
        &script,
        &[LuaVal::Num(1.0), LuaVal::Num(2.0)],
    )?;
    call_field(&mut env, &script, this, "Setup")?;
    let mut out = EraStock {
        team_code: team_strings(&env, this, "teamCode", &script)?,
        ..EraStock::default()
    };
    for (node, list) in by_name(
        field(&env, this, "planetDestination", &script)?,
        "planetDestination",
    )? {
        out.destinations
            .insert(node.to_owned(), strings(&env, list, "planetDestination")?);
    }
    for (planet, v) in by_name(field(&env, this, "planetValue", &script)?, "planetValue")? {
        let t = table(&env, v).ok_or("planetValue entry is not a table")?;
        let get = |k: &str| {
            t.get_str(k)
                .ok_or_else(|| format!("planetValue.{planet} has no {k}"))
                .and_then(|v| uint(v, k))
        };
        out.planet_values.insert(
            planet.to_owned(),
            SiteValues {
                victory: get("victory")?,
                defeat: get("defeat")?,
                turn: get("turn")?,
            },
        );
    }
    let space = field(&env, this, "spaceValue", &script)?;
    let sv = |k: &str| {
        space
            .get_str(k)
            .ok_or_else(|| format!("spaceValue has no {k}"))
            .and_then(|v| uint(v, k))
    };
    out.space_value = (sv("victory")?, sv("defeat")?);
    let space_missions = field(&env, this, "spaceMission", &script)?
        .get_str("con")
        .ok_or("spaceMission has no con list")?;
    out.space_missions = strings(&env, space_missions, "spaceMission")?;
    for (planet, v) in by_name(
        field(&env, this, "planetMission", &script)?,
        "planetMission",
    )? {
        let t = table(&env, v).ok_or("planetMission entry is not a table")?;
        let con = t
            .get_str("con")
            .ok_or_else(|| format!("planetMission.{planet} has no con"))?;
        out.planet_missions
            .insert(planet.to_owned(), string(con, "planetMission")?);
    }
    out.team_names = team_strings(&env, this, "teamName", &script)?;
    out.base_names = team_strings(&env, this, "baseName", &script)?;
    out.fleet_names = team_strings(&env, this, "fleetName", &script)?;
    out.fleet_classes = team_strings(&env, this, "fleetClass", &script)?;
    out.fleet_icons = team_strings(&env, this, "fleetIcon", &script)?;
    out.fleet_strokes = team_strings(&env, this, "fleetStroke", &script)?;
    out.fleet_explosions = team_strings(&env, this, "fleetExplosion", &script)?;
    out.bases = team_strings(&env, this, "planetBase", &script)?;
    for (team, list) in by_team(field(&env, this, "planetStart", &script)?, "planetStart")? {
        out.starts.insert(team, strings(&env, list, "planetStart")?);
    }
    for c in env.calls.iter().filter(|c| c.func == "DeleteEntity") {
        let name = c
            .args
            .first()
            .ok_or_else(|| format!("{script}: DeleteEntity with no name"))?;
        out.deleted.push(string(name, "deleted entity")?);
    }
    Ok(out)
}

fn read_scenario(scripts: &BTreeMap<String, Vec<u8>>, id: &str) -> Result<ScenarioStock, String> {
    let script = format!("ifs_freeform_start_{id}");
    let mut env = env_for(scripts, &script)?;
    let this = call_with_this(&mut env, &script, &script, &[])?;
    let era = env
        .calls
        .iter()
        .find_map(|c| {
            c.func
                .strip_prefix("ifs_freeform_init_")
                .filter(|e| ERAS.contains(e))
        })
        .ok_or_else(|| format!("{script}: no era init call"))?
        .to_owned();
    let controllers = env
        .calls
        .iter()
        .find(|c| c.func == "ifs_freeform_controllers")
        .and_then(|c| c.args.get(1))
        .and_then(|v| table(&env, v))
        .ok_or_else(|| format!("{script}: no controller table"))?;
    let teams: BTreeSet<i64> = controllers
        .entries
        .iter()
        .map(|(_, v)| int(v, "controller team"))
        .collect::<Result<_, _>>()?;
    let [human_team] = teams.into_iter().collect::<Vec<_>>()[..] else {
        return Err(format!("{script}: controllers are not all on one side"));
    };
    call_field(&mut env, &script, this, "Start")?;
    let mut planet_team = BTreeMap::new();
    for (planet, team) in by_name(field(&env, this, "planetTeam", &script)?, "planetTeam")? {
        planet_team.insert(planet.to_owned(), int(team, "planetTeam")?);
    }
    // Stock `Start` picks each side's fleet at random from the era's `planetStart` (the init
    // script's, which this environment does not run); a copy that sets its own starts or
    // fixes a fleet is caught here and checked against the era in `validate_stock`.
    let own_starts = match field(&env, this, "planetStart", &script) {
        Ok(t) => {
            let mut starts = BTreeMap::new();
            for (team, list) in by_team(t, "planetStart")? {
                starts.insert(team, strings(&env, list, "planetStart")?);
            }
            Some(starts)
        }
        Err(_) => None,
    };
    let mut fixed_fleets = BTreeMap::new();
    if let Ok(t) = field(&env, this, "planetFleet", &script) {
        for (k, v) in &t.entries {
            // `planetFleet[planet] = team` or `[team] = planet`; a random pick stays unknown.
            match (k, v) {
                (LuaKey::Str(planet), v) if v.as_i64().is_some() => {
                    ident(planet, "planetFleet")?;
                    fixed_fleets.insert(int(v, "planetFleet")?, planet.clone());
                }
                (LuaKey::Int(team), v) if v.as_str().is_some() => {
                    fixed_fleets.insert(*team, string(v, "planetFleet")?);
                }
                _ => {}
            }
        }
    }
    Ok(ScenarioStock {
        era,
        human_team,
        planet_team,
        own_starts,
        fixed_fleets,
    })
}

pub(crate) fn read_cards(scripts: &BTreeMap<String, Vec<u8>>) -> Result<Vec<CardStock>, String> {
    let script = "ifs_freeform_purchase_tech";
    let env = env_for(scripts, script)?;
    let list = global_table(&env, "ifs_purchase_tech_table_freeform", script)?;
    let mut out = Vec::new();
    for item in list.array_items() {
        let t = table(&env, item).ok_or("card entry is not a table")?;
        let get = |k: &str| {
            t.get_str(k)
                .ok_or_else(|| format!("card has no {k}"))
                .and_then(|v| string(v, k))
        };
        let mut hints = Vec::new();
        let hint_list = t
            .get_str("hints")
            .and_then(|v| table(&env, v))
            .ok_or("card has no hints")?;
        for hint in hint_list.array_items() {
            let h = table(&env, hint).ok_or("card hint is not a pair")?;
            let pattern = h.get_int(1).ok_or("card hint has no pattern")?;
            let weight = h.get_int(2).ok_or("card hint has no weight")?;
            hints.push((
                raw_string(pattern, "hint pattern")?,
                uint(weight, "hint weight")?,
            ));
        }
        out.push(CardStock {
            name: get("name")?,
            bonus: get("bonus")?,
            mesh: get("mesh")?,
            hints,
        });
    }
    Ok(out)
}

fn read_stock(scripts: &BTreeMap<String, Vec<u8>>) -> Result<Stock, String> {
    let mut eras = BTreeMap::new();
    for era in ERAS {
        eras.insert(era.to_owned(), read_era(scripts, era)?);
    }
    let mut scenarios = BTreeMap::new();
    for id in SCENARIOS {
        scenarios.insert(id.to_owned(), read_scenario(scripts, id)?);
    }

    let script = "ifs_freeform_purchase_unit";
    let env = env_for(scripts, script)?;
    let units = by_name(
        global_table(&env, "ifs_purchase_unit_cost", script)?,
        "unit cost",
    )?
    .into_iter()
    .map(|(k, v)| Ok((k.to_owned(), uint(v, "unit cost")?)))
    .collect::<Result<BTreeMap<_, _>, String>>()?;

    let script = "ifs_freeform_fleet";
    let env = env_for(scripts, script)?;
    let mut fleet_costs: Vec<(i64, u32)> = Vec::new();
    for (k, v) in &global_table(&env, "ifs_freeform_fleet_cost", script)?.entries {
        let LuaKey::Int(n) = k else {
            return Err("fleet cost key is not a count".into());
        };
        fleet_costs.push((*n, uint(v, "fleet cost")?));
    }
    fleet_costs.sort_unstable();
    if fleet_costs
        .iter()
        .enumerate()
        .any(|(i, (n, _))| *n != i as i64)
    {
        return Err("fleet costs are not indexed 0, 1, 2, ...".into());
    }

    let script = "ifs_freeform_init_common";
    let mut env = env_for(scripts, script)?;
    let this = call_with_this(&mut env, script, "ifs_freeform_start_common", &[])?;
    let resources = field(&env, this, "teamResources", script)?;
    let credits: BTreeSet<u32> = by_team(resources, "teamResources")?
        .into_iter()
        .map(|(_, v)| uint(v, "teamResources"))
        .collect::<Result<_, _>>()?;
    let [start_credits] = credits.into_iter().collect::<Vec<_>>()[..] else {
        return Err("the sides start with different credits".into());
    };

    let script = "ifs_freeform_ai";
    let env = env_for(scripts, script)?;
    let ai = env
        .calls
        .iter()
        .filter(|c| c.func == "NewIFShellScreen")
        .filter_map(|c| c.args.first().and_then(|v| table(&env, v)))
        .find(|t| t.get_str("aggression").is_some())
        .ok_or("ifs_freeform_ai: no AI screen table")?;
    let get = |k: &str| ai.get_str(k).ok_or_else(|| format!("AI table has no {k}"));
    let num = |k: &str| {
        get(k)?
            .as_f64()
            .filter(|x| x.is_finite() && x.abs() <= 1.0e6)
            .ok_or_else(|| format!("AI {k} is not a number"))
    };
    let permille = |k: &str| num(k).map(|x| (x * 1000.0).round() as i32);
    let whole = |k: &str| {
        num(k).and_then(|x| {
            if x.fract() == 0.0 {
                Ok(x as i32)
            } else {
                Err(format!("AI {k} is not a whole number"))
            }
        })
    };
    let ai = AiTuning {
        turn_count: uint(get("turncount")?, "AI turncount")?,
        fleet_score: whole("fleetscore")?,
        enemy_value_scale_permille: permille("enemyvaluescale")?,
        threat_scale_permille: permille("threatscale")?,
        aggression_permille: permille("aggression")?,
    };

    Ok(Stock {
        eras,
        scenarios,
        cards: read_cards(scripts)?,
        units,
        fleet_costs: fleet_costs.into_iter().map(|(_, c)| c).collect(),
        start_credits,
        ai,
    })
}

/// The stock tables hang together: both eras' planets, lanes, values, missions, bases and
/// starts present and consistent.
pub fn validate_stock(stock: &Stock) -> Result<(), String> {
    for era in ERAS {
        let e = stock
            .eras
            .get(era)
            .ok_or_else(|| format!("no {era} tables"))?;
        let planets: BTreeSet<&String> = e.planet_values.keys().collect();
        if planets.len() < 2 {
            return Err(format!("{era}: too few planets"));
        }
        if e.planet_missions.keys().collect::<BTreeSet<_>>() != planets {
            return Err(format!(
                "{era}: planet missions and values name different planets"
            ));
        }
        if e.team_code.keys().copied().collect::<Vec<_>>() != [1, 2] {
            return Err(format!("{era}: team codes are not teams 1 and 2"));
        }
        for (node, list) in &e.destinations {
            for to in list {
                if !e.destinations.contains_key(to) {
                    return Err(format!("{era}: lane {node}-{to} leads nowhere"));
                }
            }
        }
        for p in &planets {
            if !e.destinations.contains_key(*p) {
                return Err(format!("{era}: planet {p} has no lanes"));
            }
        }
        for team in [1, 2] {
            let base = e
                .bases
                .get(&team)
                .ok_or_else(|| format!("{era}: team {team} has no base"))?;
            if !planets.contains(base) {
                return Err(format!("{era}: base {base} is not a planet"));
            }
            let starts = e
                .starts
                .get(&team)
                .ok_or_else(|| format!("{era}: team {team} has no starts"))?;
            if starts.is_empty() || starts.iter().any(|s| !planets.contains(s)) {
                return Err(format!("{era}: team {team}'s starts are not planets"));
            }
            for (what, m) in [
                ("teamName", &e.team_names),
                ("baseName", &e.base_names),
                ("fleetName", &e.fleet_names),
                ("fleetClass", &e.fleet_classes),
                ("fleetIcon", &e.fleet_icons),
                ("fleetStroke", &e.fleet_strokes),
                ("fleetExplosion", &e.fleet_explosions),
            ] {
                if !m.contains_key(&team) {
                    return Err(format!("{era}: team {team} has no {what}"));
                }
            }
        }
        if e.space_missions.is_empty() {
            return Err(format!("{era}: no space missions"));
        }
    }
    for (id, s) in &stock.scenarios {
        let e = &stock.eras[&s.era];
        if s.planet_team.keys().collect::<BTreeSet<_>>() != e.planet_values.keys().collect() {
            return Err(format!(
                "scenario {id}: holdings name other planets than its era"
            ));
        }
        if !e.team_code.contains_key(&s.human_team) {
            return Err(format!("scenario {id}: the human team is not a side"));
        }
        if s.own_starts.as_ref().is_some_and(|o| *o != e.starts) {
            return Err(format!(
                "scenario {id}: its start script sets other starts than its era"
            ));
        }
        for (team, planet) in &s.fixed_fleets {
            if !e.starts.get(team).is_some_and(|st| st.contains(planet)) {
                return Err(format!(
                    "scenario {id}: team {team}'s fleet at {planet} is not one of its era's starts"
                ));
            }
        }
    }
    if stock.cards.is_empty() || stock.units.is_empty() {
        return Err("no cards or units".into());
    }
    let step = stock.fleet_costs.get(1).copied().unwrap_or(0);
    if step == 0
        || stock
            .fleet_costs
            .iter()
            .enumerate()
            .any(|(i, c)| *c != step * i as u32)
    {
        return Err("fleet costs are not a linear table".into());
    }
    Ok(())
}

// ---------------------------------------------------------------- merge

/// `<code><era letter>_con` or `<code><era letter>_ass` -> `<code>`.
pub(crate) fn mission_code(mission: &str) -> Option<&str> {
    let stem = mission
        .strip_suffix("_con")
        .or_else(|| mission.strip_suffix("_ass"))?;
    let code = stem.strip_suffix('c').or_else(|| stem.strip_suffix('g'))?;
    (code.len() == 4).then_some(code)
}

/// The site on `body` playing BF2 map `code`.
fn bf2_site<'a>(body: &'a Body, code: &str) -> Option<&'a String> {
    body.sites
        .iter()
        .find(|(_, s)| s.map.game == "bf2" && s.map.code == code)
        .map(|(id, _)| id)
}

/// The stock hint pattern as a site tag: `^abc` a map-code prefix, `con$`/`ctf$` a mode,
/// `.*` any site.
fn hint_tag(pattern: &str) -> Result<String, String> {
    if pattern == ".*" {
        return Ok("any".into());
    }
    if let Some(prefix) = pattern.strip_prefix('^') {
        if prefix.len() == 3 && prefix.bytes().all(|b| b.is_ascii_lowercase()) {
            return Ok(format!("code:{prefix}"));
        }
    }
    if let Some(mode) = pattern.strip_suffix('$') {
        if mode.len() == 3 && mode.bytes().all(|b| b.is_ascii_lowercase()) {
            return Ok(mode.to_owned());
        }
    }
    Err(format!("card hint pattern {pattern:?} has no tag form"))
}

pub(crate) fn renamed<'a>(layer: &'a GalaxyLayer, id: &'a str) -> &'a str {
    layer.renames.get(id).map_or(id, String::as_str)
}

/// Merge `layer` over the stock tables.
pub fn merge(stock: &Stock, layer: &GalaxyLayer) -> Result<GalaxyDef, String> {
    let mut bodies = BTreeMap::new();
    apply_layer_bodies(&mut bodies, layer)?;

    // Stock planets keep their own sky world.
    for era in stock.eras.values() {
        for planet in era.planet_values.keys() {
            let id = renamed(layer, planet);
            let body = bodies
                .get_mut(id)
                .ok_or_else(|| format!("stock planet {planet} has no body in the openbf layer"))?;
            if !layer.bodies.get(id).is_some_and(|b| b.sky_world.is_some()) {
                body.sky_world = id.to_owned();
            }
        }
    }

    // Lanes: each era's stock pairs, then the layer's, eras unioned per pair. Site tags and
    // default links are derived when read (`manifest::galactic::{site_tags, site_links}`).
    let stock_lanes = stock.eras.iter().flat_map(|(era, e)| {
        e.destinations.iter().flat_map(move |(node, list)| {
            list.iter().map(move |to| Lane {
                a: renamed(layer, node).to_owned(),
                b: renamed(layer, to).to_owned(),
                eras: LaneEras::Only(vec![era.clone()]),
            })
        })
    });
    let all_eras: Vec<String> = stock.eras.keys().cloned().collect();
    let lanes = union_lanes(stock_lanes.chain(layer.lanes.iter().cloned()), &all_eras)?;

    // Eras.
    let mut eras = BTreeMap::new();
    for (era_id, e) in &stock.eras {
        let side = |team: i64| e.team_code[&team].clone();
        // openbf decides the sides and their text keys; a copy's own values must agree, so a
        // corrupted byte that still reads as a name is refused.
        let want_sides = match era_id.as_str() {
            "cw" => ["rep", "cis"],
            "gcw" => ["all", "imp"],
            other => return Err(format!("unknown stock era {other}")),
        };
        if [side(1), side(2)] != want_sides {
            return Err(format!(
                "{era_id}: sides are {} and {}, want {want_sides:?}",
                side(1),
                side(2)
            ));
        }
        for team in [1, 2] {
            let code = side(team);
            for (what, got, want) in [
                (
                    "teamName",
                    &e.team_names[&team],
                    format!("common.sides.{code}.name"),
                ),
                (
                    "fleetName",
                    &e.fleet_names[&team],
                    format!("ifs.freeform.fleet.{code}"),
                ),
                (
                    "baseName",
                    &e.base_names[&team],
                    format!("ifs.freeform.base.{code}"),
                ),
                (
                    "fleetIcon",
                    &e.fleet_icons[&team],
                    format!("{code}_fleet_normal_icon"),
                ),
                (
                    "fleetStroke",
                    &e.fleet_strokes[&team],
                    format!("{code}_fleet_normal_stroke"),
                ),
            ] {
                if *got != want {
                    return Err(format!("{era_id}: {code} {what} is {got}, want {want}"));
                }
            }
        }
        let mut side_defs = BTreeMap::new();
        let mut bases = BTreeMap::new();
        let mut starts = BTreeMap::new();
        for team in [1, 2] {
            side_defs.insert(
                side(team),
                SideDef {
                    name_key: e.team_names[&team].clone(),
                    fleet_name_key: e.fleet_names[&team].clone(),
                    base_name_key: e.base_names[&team].clone(),
                    fleet_class: e.fleet_classes[&team].clone(),
                    fleet_icon: e.fleet_icons[&team].clone(),
                    fleet_stroke: e.fleet_strokes[&team].clone(),
                    fleet_explosion: e.fleet_explosions[&team].clone(),
                },
            );
            let base_planet = &e.bases[&team];
            let code = mission_code(&e.planet_missions[base_planet]).ok_or_else(|| {
                format!("{era_id}: base mission of {base_planet} has no map code")
            })?;
            let body = &bodies[renamed(layer, base_planet)];
            let site = bf2_site(body, code).ok_or_else(|| {
                format!("{era_id}: base {base_planet} has no site for bf2 {code}")
            })?;
            bases.insert(side(team), site.clone());
            starts.insert(
                side(team),
                e.starts[&team]
                    .iter()
                    .map(|p| renamed(layer, p).to_owned())
                    .collect(),
            );
        }
        // Every stock mission plays one of the layer's sites on its own body, and that site
        // takes the planet's credits from this era's table (issue 215).
        let mut site_values = BTreeMap::new();
        for (planet, mission) in &e.planet_missions {
            let code = mission_code(mission)
                .ok_or_else(|| format!("{era_id}: mission {mission} has no map code"))?;
            let Some(site) = bf2_site(&bodies[renamed(layer, planet)], code) else {
                return Err(format!(
                    "{era_id}: {planet}'s mission {mission} has no site there"
                ));
            };
            site_values.insert(site.clone(), e.planet_values[planet]);
        }
        for mission in &e.space_missions {
            let code = mission_code(mission)
                .ok_or_else(|| format!("{era_id}: space mission {mission} has no map code"))?;
            let bound = bodies
                .values()
                .flat_map(|b| b.sites.values())
                .any(|s| s.role == SiteRole::Space && s.map.game == "bf2" && s.map.code == code);
            if !bound {
                return Err(format!(
                    "{era_id}: space mission {mission} has no space site"
                ));
            }
        }
        eras.insert(
            era_id.clone(),
            EraDef {
                sides: [side(1), side(2)],
                side_defs,
                bases,
                starts,
                site_values,
            },
        );
    }

    // Scenarios.
    let mut scenarios = BTreeMap::new();
    for (id, s) in &stock.scenarios {
        let e = &stock.eras[&s.era];
        let name_key = layer
            .scenario_names
            .get(id)
            .ok_or_else(|| format!("scenario {id} has no name in the openbf layer"))?
            .clone();
        let mut holds: Vec<String> = s
            .planet_team
            .iter()
            .filter(|(_, team)| **team == s.human_team)
            .map(|(p, _)| renamed(layer, p).to_owned())
            .collect();
        holds.sort();
        scenarios.insert(
            id.clone(),
            Scenario {
                era: s.era.clone(),
                name_key,
                human_side: e.team_code[&s.human_team].clone(),
                holds,
            },
        );
    }

    // Economy.
    let le = layer.economy.ok_or("the openbf layer has no economy")?;
    if let Some(unit) = stock
        .units
        .keys()
        .find(|u| !UNIT_CLASSES.contains(&u.as_str()))
    {
        return Err(format!("unit cost names {unit}, not a unit class"));
    }
    let site_tags: BTreeSet<String> = bodies
        .values()
        .flat_map(|b| b.sites.values())
        .flat_map(manifest::galactic::site_tags)
        .collect();
    let mut cards = BTreeMap::new();
    for c in &stock.cards {
        let order = layer
            .card_order
            .iter()
            .position(|id| *id == c.name)
            .ok_or_else(|| format!("card {} is not in the openbf card order", c.name))?;
        let cost = *layer
            .card_costs
            .get(&c.name)
            .ok_or_else(|| format!("card {} has no openbf cost", c.name))?;
        if !layer.bonuses.contains_key(&c.bonus) {
            return Err(format!(
                "card {}'s bonus {} has no parameters",
                c.name, c.bonus
            ));
        }
        let hints = c
            .hints
            .iter()
            .map(|(p, w)| {
                let tag = hint_tag(p)?;
                if !(HINT_MODES.contains(&tag.as_str()) || site_tags.contains(&tag)) {
                    return Err(format!("card {} hint {p:?} matches no site", c.name));
                }
                Ok(CardHint { tag, weight: *w })
            })
            .collect::<Result<_, String>>()?;
        cards.insert(
            c.name.clone(),
            Card {
                order: order as u32,
                bonus: c.bonus.clone(),
                cost,
                mesh: c.mesh.clone(),
                hints,
            },
        );
    }
    if let Some(extra) = layer.card_order.iter().find(|k| !cards.contains_key(*k)) {
        return Err(format!("openbf card order names {extra}, not a stock card"));
    }
    if let Some(extra) = layer.card_costs.keys().find(|k| !cards.contains_key(*k)) {
        return Err(format!("openbf card cost {extra} names no stock card"));
    }
    let space_values: BTreeSet<(u32, u32)> = stock.eras.values().map(|e| e.space_value).collect();
    let [(space_victory, space_defeat)] = space_values.into_iter().collect::<Vec<_>>()[..] else {
        return Err("the eras' space values differ".into());
    };
    let economy = manifest::galactic::Economy {
        start_credits: stock.start_credits,
        fleet_cost_step: stock.fleet_costs[1],
        units: stock.units.clone(),
        cards,
        card_slots: 3,
        site_values: le.site_values,
        base_values: le.base_values,
        space_values: SiteValues {
            victory: space_victory,
            defeat: space_defeat,
            turn: 0,
        },
        retired_hold_bonus: Retired::ABSENT,
        retired_base_hold_bonus: Retired::ABSENT,
    };

    Ok(GalaxyDef {
        format: GALAXY_FORMAT,
        scene: SCENE.into(),
        bodies,
        lanes,
        eras,
        scenarios,
        economy,
        bonuses: layer.bonuses.clone(),
        ai: stock.ai,
    })
}

#[cfg(test)]
mod tests;
