//! Which bake units setup must run again, and which it takes from the last build.
//!
//! Setup bakes in units (the bake groups of `bake format-versions`, with
//! `sounds` split into its banks and its cheap `sound-names` pass, and the
//! foliage check). Each unit has a key: its group's version, the extraction
//! version, the build target, [`PIPELINE_VERSION`], the identities of the
//! game files it reads ([`super::source_id`]), the ffmpeg build for the units
//! that encode audio, and the keys of the units whose output it reads.
//! Missions are not in any key: setup generates them on every run. The
//! bake's own code is not in it: a change to a group's output raises that
//! group's version (`cargo xtask bake-versions`).
//! Texture packs are not in it either: they are applied after the bake, and
//! the archive keeps the stock originals under `visual_stock/`.
//!
//! Where each unit writes in `assets_baked` (rebake.rs). Folders are shared,
//! so ownership is kept per file, recorded while the units run
//! ([`super::bake_reuse`]), not by folder:
//!
//! - tat1: tat1/ (map). tat2: tat2/ (map).
//! - common: common_bf1/, common_bf2/ (models, textures, fonts, hud, locl,
//!   shell, credits), bf2_gal1/ (map and its sounds/sounds.ron), galactic/.
//! - side: side_bf1/, side_bf2/ (soldiers, weapons, vehicles, fpm, effects,
//!   combos, heroes, pc_first_person, droid_chunks), droid_effects/,
//!   classes/droid_chunks.ron.
//! - dlc: side_bf2/dlc_heroes.ron, side_bf2/dlc_sounds, side_bf2/effects/dlc,
//!   dlch_ files in side_bf2/, classes/bf2_dlc.ron. It checks against side's
//!   output, so it reads side.
//! - classes: classes/bf1_*.ron, classes/bf2_*.ron, classes/load_order/.
//! - sounds: <map>/sounds/ for tat1, tat2 and every map, core_bf1/, core_bf2/.
//! - sound-names: <dir>/sounds/names.ron in every folder with sounds,
//!   bf2_gal1 included; reads classes, dlc, common and sounds.
//! - global-sound: audio/global_bf1/, audio/global_bf2/. beep: audio/beep*.
//! - load: tat1/load, tat2/load, common_bf1/load, common_bf2/load.
//! - maps: bf1_*/, bf2_* map folders (map and load/), donor hints in bf1_yav1.
//! - check-foliage: writes nothing; runs when tat1, tat2 or maps bake.
//! - catalog: the stock catalog; it lists every other unit's files, so it
//!   bakes again whenever any of them does.
//!
//! Two units that wrote the same file in a build are tied: from then on they
//! bake together, so every file has writers that are all reused or all baked.

use super::scan::BuildPlan;
use super::source_id::{digest_parts, ffmpeg_id, source_id, tree_id};
use crate::build_stamp::PIPELINE_VERSION;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Raised when the record's meaning changes; an old record is then ignored.
pub const SCHEMA: u32 = 1;
/// The record beside the built game.
pub const RECORD_FILE: &str = "bake_groups.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unit {
    Tat1,
    Tat2,
    Common,
    Side,
    Dlc,
    Classes,
    Sounds,
    SoundNames,
    GlobalSound,
    Load,
    Maps,
    Beep,
    Foliage,
    Catalog,
}

impl Unit {
    /// Run order: the order setup has always baked in.
    pub const ORDER: [Unit; 14] = [
        Unit::Tat1,
        Unit::Tat2,
        Unit::Common,
        Unit::Side,
        Unit::Dlc,
        Unit::Classes,
        Unit::Sounds,
        Unit::SoundNames,
        Unit::GlobalSound,
        Unit::Load,
        Unit::Maps,
        Unit::Beep,
        Unit::Foliage,
        Unit::Catalog,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Unit::Tat1 => "tat1",
            Unit::Tat2 => "tat2",
            Unit::Common => "common",
            Unit::Side => "side",
            Unit::Dlc => "dlc",
            Unit::Classes => "classes",
            Unit::Sounds => "sounds",
            Unit::SoundNames => "sound-names",
            Unit::GlobalSound => "global-sound",
            Unit::Load => "load",
            Unit::Maps => "maps",
            Unit::Beep => "beep",
            Unit::Foliage => "check-foliage",
            Unit::Catalog => "catalog",
        }
    }

    /// The `bake format-versions` group whose version covers this unit.
    pub fn group(self) -> &'static str {
        match self {
            Unit::SoundNames => "sounds",
            Unit::Foliage => "maps",
            other => other.name(),
        }
    }

    /// Units whose output this one reads: it bakes again when they do.
    pub fn reads(self) -> &'static [Unit] {
        match self {
            Unit::Dlc => &[Unit::Side],
            Unit::SoundNames => &[Unit::Common, Unit::Classes, Unit::Dlc, Unit::Sounds],
            Unit::Foliage => &[Unit::Tat1, Unit::Tat2, Unit::Maps],
            Unit::Catalog => &[
                Unit::Tat1,
                Unit::Tat2,
                Unit::Common,
                Unit::Side,
                Unit::Dlc,
                Unit::Classes,
                Unit::Sounds,
                Unit::SoundNames,
                Unit::GlobalSound,
                Unit::Load,
                Unit::Maps,
                Unit::Beep,
            ],
            _ => &[],
        }
    }

    /// Reads the donor copies (PC install, Xbox disc).
    fn reads_donors(self) -> bool {
        matches!(
            self,
            Unit::Tat1
                | Unit::Tat2
                | Unit::Common
                | Unit::Side
                | Unit::Sounds
                | Unit::Maps
                | Unit::Catalog
        )
    }

    /// Encodes audio, so the ffmpeg build changes its bytes. Beep writes
    /// only WAVs and restored music is encoded in Rust, so neither needs it.
    fn encodes_audio(self) -> bool {
        matches!(
            self,
            Unit::Common | Unit::Dlc | Unit::Sounds | Unit::GlobalSound
        )
    }
}

/// What a unit's key was made from, by field name.
pub type Fields = BTreeMap<String, String>;

/// Identities of everything outside the bake tool that a key covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// `bake format-versions` group versions.
    pub versions: BTreeMap<String, u64>,
    pub target: String,
    /// The primary copies of the games.
    pub games: String,
    pub donors: String,
    pub dlc: String,
    pub ffmpeg: String,
    /// "retail" when audio restoration is off; empty for the default.
    pub audio: String,
    /// The menu font source's digest; empty without one.
    pub menu_font: String,
}

impl Inputs {
    /// Parse `bake format-versions`; the other fields are filled by the caller.
    pub fn from_formats(formats: &str) -> Result<Self> {
        let value: serde_json::Value =
            serde_json::from_str(formats).context("bake format-versions output")?;
        let groups = value["groups"]
            .as_object()
            .context("bake format-versions has no groups")?;
        let mut versions = BTreeMap::new();
        for (name, v) in groups {
            versions.insert(name.clone(), v.as_u64().context("group version")?);
        }
        Ok(Self {
            versions,
            target: value["target"].as_str().unwrap_or_default().to_owned(),
            ..Self::default()
        })
    }

    /// Fill the file identities for `plan` (reads about 1 MB per disc image).
    pub fn identify(&mut self, plan: &BuildPlan, ffmpeg: &Path) {
        let ids = |list: &mut Vec<String>, tag: &str, s: &super::scan::GameSource| {
            list.push(format!("{tag} {}", source_id(s)));
        };
        let mut games = Vec::new();
        if let Some(bf1) = &plan.bf1 {
            ids(&mut games, "bf1", bf1);
        }
        ids(&mut games, "bf2", &plan.bf2);
        let mut donors = Vec::new();
        for d in &plan.bf1_donors {
            ids(&mut donors, "bf1", d);
        }
        for d in &plan.bf2_donors {
            ids(&mut donors, "bf2", d);
        }
        self.games = games.join("\n");
        self.donors = donors.join("\n");
        self.dlc = plan.dlc_dir.as_deref().map(tree_id).unwrap_or_default();
        self.ffmpeg = ffmpeg_id(ffmpeg);
    }

    /// The developer choices that change output. Both stay empty for the
    /// player's setup, so its keys do not change.
    pub fn choose(&mut self, restore_audio: bool, menu_font_core: Option<&Path>) {
        self.audio = if restore_audio { "" } else { "retail" }.to_owned();
        self.menu_font = menu_font_core
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| digest_parts([b.as_slice()]))
            .unwrap_or_default();
    }
}

/// One unit's key and what it was made from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub key: String,
    pub fields: Fields,
}

/// Every unit's key, in [`Unit::ORDER`].
pub fn unit_keys(inputs: &Inputs) -> Result<BTreeMap<Unit, Key>> {
    let mut keys: BTreeMap<Unit, Key> = BTreeMap::new();
    for unit in Unit::ORDER {
        let version = |group: &str| -> Result<String> {
            match inputs.versions.get(group) {
                Some(v) => Ok(v.to_string()),
                None => bail!("bake format-versions has no {group} version"),
            }
        };
        let mut f = Fields::new();
        f.insert("schema".into(), SCHEMA.to_string());
        f.insert("unit".into(), unit.name().into());
        f.insert("version".into(), version(unit.group())?);
        f.insert("extract".into(), version("extract-iso")?);
        f.insert("target".into(), inputs.target.clone());
        f.insert("pipeline".into(), PIPELINE_VERSION.to_string());
        f.insert("games".into(), inputs.games.clone());
        if unit.reads_donors() {
            f.insert("donors".into(), inputs.donors.clone());
        }
        if unit == Unit::Dlc {
            f.insert("dlc".into(), inputs.dlc.clone());
        }
        if unit.encodes_audio() {
            f.insert("ffmpeg".into(), inputs.ffmpeg.clone());
            if !inputs.audio.is_empty() {
                f.insert("audio".into(), inputs.audio.clone());
            }
        }
        if unit == Unit::Common && !inputs.menu_font.is_empty() {
            f.insert("menu font".into(), inputs.menu_font.clone());
        }
        for read in unit.reads() {
            f.insert(format!("reads {}", read.name()), keys[read].key.clone());
        }
        let key = fields_key(&f);
        keys.insert(unit, Key { key, fields: f });
    }
    Ok(keys)
}

fn fields_key(f: &Fields) -> String {
    digest_parts(f.iter().flat_map(|(k, v)| [k.as_bytes(), v.as_bytes()]))
}

/// Field a key no longer carries. Records written before missiongen held a
/// digest of the Python mission scripts on common, though common never read
/// the missions.
const RETIRED_FIELDS: &[&str] = &["missions"];

/// The last build's keys remade without [`RETIRED_FIELDS`], with each
/// reader's key following, so such a record still matches unchanged units.
fn keys_without_retired(last: &Record) -> BTreeMap<Unit, String> {
    let mut out = BTreeMap::new();
    for unit in Unit::ORDER {
        let Some(rec) = last.units.get(unit.name()) else {
            continue;
        };
        let mut f = rec.fields.clone();
        for name in RETIRED_FIELDS {
            f.remove(*name);
        }
        for read in unit.reads() {
            let field = f.get_mut(&format!("reads {}", read.name()));
            if let (Some(v), Some(k)) = (field, out.get(read)) {
                *v = String::clone(k);
            }
        }
        out.insert(unit, fields_key(&f));
    }
    out
}

/// One unit as the last build left it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitRecord {
    pub key: String,
    pub fields: Fields,
    /// Files it wrote that the built game holds, relative to assets_baked,
    /// with their sizes.
    pub files: Vec<(String, u64)>,
    /// Empty folders it made (the archive keeps none).
    #[serde(default)]
    pub empty_dirs: Vec<String>,
}

/// The record of the last build's units, beside the game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub schema: u32,
    pub units: BTreeMap<String, UnitRecord>,
    /// Pairs of units that wrote the same file.
    pub ties: BTreeSet<(String, String)>,
}

pub fn record_path(game_out: &Path) -> PathBuf {
    game_out.with_file_name(RECORD_FILE)
}

/// The record of a baked tree kept with `--keep-baked`: in `<tree>.groups/`
/// beside it, never inside it. Bake only reuses units from that tree.
pub fn kept_record_path(tree: &Path) -> PathBuf {
    let mut name = tree.file_name().unwrap_or_default().to_os_string();
    name.push(".groups");
    tree.with_file_name(name).join(RECORD_FILE)
}

impl Record {
    /// Write the record and return the digest the build stamp keeps.
    pub fn save(&self, game_out: &Path) -> Result<String> {
        self.save_at(&record_path(game_out))
    }

    /// Write the record to `path` and return its digest.
    pub fn save_at(&self, path: &Path) -> Result<String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let bytes = serde_json::to_vec(self)?;
        let tmp = path.with_extension("json.new");
        std::fs::write(&tmp, &bytes).with_context(|| format!("writing {}", tmp.display()))?;
        crate::pipeline::replace_file(&tmp, path)?;
        Ok(digest_parts([bytes.as_slice()]))
    }

    /// The record at `path` with no stamp to vouch for it: setup removes a
    /// kept tree's record before it replaces the tree and writes it after.
    pub fn load_at(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let record: Self = serde_json::from_slice(&bytes).ok()?;
        (record.schema == SCHEMA).then_some(record)
    }

    /// The record of the game at `game_out`, only when its build stamp names
    /// exactly these bytes. A stamp from before per-unit records (v0.2.0)
    /// names none, so that game bakes in full once and records its units.
    /// No stamp (a build that stopped part way) also means no record.
    pub fn load_trusted(game_out: &Path) -> Option<Self> {
        let want = crate::build_stamp::BuildStamp::load(game_out)?.bake_groups?;
        let bytes = std::fs::read(record_path(game_out)).ok()?;
        if digest_parts([bytes.as_slice()]) != want {
            return None;
        }
        let record: Self = serde_json::from_slice(&bytes).ok()?;
        (record.schema == SCHEMA).then_some(record)
    }

    fn tied(&self, a: Unit, b: Unit) -> bool {
        let (a, b) = (a.name().to_owned(), b.name().to_owned());
        self.ties.contains(&(a.clone(), b.clone())) || self.ties.contains(&(b, a))
    }
}

/// What to do with one unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub unit: Unit,
    pub bake: bool,
    pub why: String,
}

fn why_changed(old: &Fields, new: &Fields) -> String {
    if old.get("version") != new.get("version") {
        return format!(
            "version {} -> {}",
            old.get("version").map_or("?", String::as_str),
            new.get("version").map_or("?", String::as_str)
        );
    }
    let label = |k: &str| match k {
        "games" => "game files".to_owned(),
        "donors" => "donor copies".to_owned(),
        "dlc" => "DLC folder".to_owned(),
        "pipeline" => "setup pipeline".to_owned(),
        "missions" => "mission scripts".to_owned(),
        "extract" => "disc extraction".to_owned(),
        other => other.to_owned(),
    };
    let changed: Vec<String> = old
        .keys()
        .chain(new.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| label(k))
        .collect();
    if changed.is_empty() {
        "key changed".into()
    } else {
        format!("changed {}", changed.join(", "))
    }
}

/// Decide each unit in [`Unit::ORDER`]. `unusable` are units whose recorded
/// files the last build does not hold, or holds changed.
pub fn decide(
    keys: &BTreeMap<Unit, Key>,
    last: Option<&Record>,
    unusable: &BTreeSet<Unit>,
) -> Vec<Decision> {
    let retired = last.map(keys_without_retired).unwrap_or_default();
    let mut out: Vec<Decision> = Unit::ORDER
        .iter()
        .map(|&unit| {
            let key = &keys[&unit].key;
            let why = match last.map(|r| r.units.get(unit.name())) {
                None => Some("no record of the last build's groups".to_owned()),
                Some(None) => Some("not in the last build's record".to_owned()),
                Some(Some(rec)) if rec.key != *key && retired.get(&unit) != Some(key) => {
                    Some(why_changed(&rec.fields, &keys[&unit].fields))
                }
                Some(Some(_)) if unusable.contains(&unit) => {
                    Some("its files in the last build are missing or changed".to_owned())
                }
                Some(Some(_)) => None,
            };
            Decision {
                unit,
                bake: why.is_some(),
                why: why.unwrap_or_else(|| "unchanged".into()),
            }
        })
        .collect();
    // A reader of a baked unit, or a unit tied to one, bakes too.
    loop {
        let baking: Vec<Unit> = out.iter().filter(|d| d.bake).map(|d| d.unit).collect();
        let mut changed = false;
        for d in out.iter_mut().filter(|d| !d.bake) {
            let read = d.unit.reads().iter().find(|r| baking.contains(r));
            let tie = last.and_then(|r| baking.iter().find(|b| r.tied(d.unit, **b)));
            if let Some(r) = read {
                d.why = format!("reads {}", r.name());
            } else if let Some(t) = tie {
                d.why = format!("shares files with {}", t.name());
            } else {
                continue;
            }
            d.bake = true;
            changed = true;
        }
        if !changed {
            return out;
        }
    }
}

/// Short progress lines: what is reused and what bakes, and why.
pub fn summary(decisions: &[Decision]) -> (String, Vec<String>) {
    let reused: Vec<&str> = decisions
        .iter()
        .filter(|d| !d.bake)
        .map(|d| d.unit.name())
        .collect();
    let baked: Vec<String> = decisions
        .iter()
        .filter(|d| d.bake)
        .map(|d| format!("{} ({})", d.unit.name(), d.why))
        .collect();
    let label = format!(
        "baking game assets: {} to bake, {} reused",
        baked.len(),
        reused.len()
    );
    let mut lines = Vec::new();
    let first = decisions.first().map(|d| d.why.as_str());
    if reused.is_empty() && decisions.iter().all(|d| Some(d.why.as_str()) == first) {
        lines.push(format!("Baking every group ({})", first.unwrap_or("")));
        return (label, lines);
    }
    if !reused.is_empty() {
        lines.push(format!("Reused from the last build: {}", reused.join(", ")));
    }
    if !baked.is_empty() {
        lines.push(format!("Baking: {}", baked.join(", ")));
    }
    (label, lines)
}

#[cfg(test)]
#[path = "bake_units_tests.rs"]
mod tests;
