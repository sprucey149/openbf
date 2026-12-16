//! Generate a PS2 reference table from version_census JSON, without asset payloads
//! (ported from scripts/gameplay_table.py).
//!
//!     cargo xtask gameplay table CENSUS.json ... --out DIRECTORY

use crate::json::{self, Style, Value};
use crate::util::usage;
use crate::version::geometry::{self, CountOrNm};
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const PRESENTATION_NAMES: &[&str] = &[
    "Label",
    "VOSound",
    "VOUnitType",
    "SoundProperty",
    "SoundName",
    "SoundOffset",
    "SoundPitchDev",
    "SoundWhenMoving",
    "AISCDriverGetInSound",
    "AISCFieldFollowSound",
    "AISCFieldMoveOutSound",
    "AISCResponseNoSirSound",
    "AISCResponseYesSirSound",
    "AcquiredTargetSound",
    "Ambient2Sound",
    "AmbientSound",
    "ApproachingTargetSound",
    "BoostSound",
    "BuildingSound",
    "CapturedSound",
    "ChangeModeSound",
    "ChargeSound",
    "ChargeSoundPitch",
    "CloseSound",
    "Cockpit1stPersonSound",
    "Cockpit3rdPersonSound",
    "CollisionFoliageSound",
    "CollisionOtherSound",
    "CollisionSound",
    "CollisionWaterSound",
    "DamageRegionSound",
    "DeathSound",
    "DeflectSound",
    "DischargeSound",
    "DisputeSound",
    "EngineSound",
    "FireEmptySound",
    "FireLoopSound",
    "FireSound",
    "FireSoundStop",
    "FleeSound",
    "Footstep0Sound",
    "Footstep2Sound",
    "FootstepSound0",
    "FootstepSound1",
    "FootstepSound2",
    "HeardEnemySound",
    "HidingSound",
    "HitSound",
    "HurtSound",
    "HydraulicSound",
    "HydraulicSoundHeight",
    "JumpSound",
    "LandSound",
    "LockedSound",
    "LostSound",
    "LowHealthSound",
    "OpenSound",
    "OrdnanceSound",
    "OverheatSound",
    "OverheatSoundPitch",
    "PowerupSound",
    "PreparingForDamageSound",
    "ProneSound",
    "ReloadSound",
    "RollSound",
    "SCDriverGetInSound",
    "SCFieldFollowSound",
    "SCFieldHoldSound",
    "SCFieldMoveOutSound",
    "SCGunnerAllClearSound",
    "SCGunnerGetInSound",
    "SCResponseYesSirSound",
    "ShieldSound",
    "SoldierMusic",
    "SquatSound",
    "StandSound",
    "StartMovementSound",
    "StopMovementSound",
    "TakeoffSound",
    "TickSound",
    "TickSoundPitch",
    "TurnOffSound",
    "TurnOnSound",
    "TurningOffSound",
    "TurretActivateSound",
    "TurretAmbientSound",
    "TurretDeactivateSound",
    "TurretPitchSound",
    "TurretPitchSoundPitch",
    "TurretStartSound",
    "TurretYawSound",
    "TurretYawSoundPitch",
    "VehicleCollisionSound",
    "WarmUpSound",
    "WeaponChangeSound",
    "FoleyFXClass",
    "FoleyFXGroup",
    "AddHitEffect",
    "AttachEffect",
    "ChargeUpEffect",
    "ChunkSmokeEffect",
    "ChunkSmokeNodeName",
    "ChunkTerrainEffect",
    "ChunkTrailEffect",
    "ContrailEffect",
    "DamageEffect",
    "DamageEffectScale",
    "DeathEffect",
    "DeflectEffect",
    "ExpireEffect",
    "FootWaterSplashEffect",
    "HitEffect",
    "ImpactEffect",
    "ImpactEffectRigid",
    "ImpactEffectShield",
    "ImpactEffectSoft",
    "ImpactEffectStatic",
    "ImpactEffectTerrain",
    "ImpactEffectWater",
    "JetEffect",
    "LightningEffect",
    "MuzzleFlashEffect",
    "OrdnanceEffect",
    "ShieldEffect",
    "StompEffect",
    "ThrustEffect",
    "TrailEffect",
    "WakeEffect",
    "WakeWaterSplashEffect",
    "WaterEffect",
    "WaterSplashEffect",
    "effect",
    "IconTexture",
    "LaserTexture",
    "LightSaberTexture",
    "MapTexture",
    "OverrideTexture",
    "OverrideTexture2",
    "ScopeTexture",
    "texture",
    "decal",
    "HUDTag",
    "HUDIndexDisplay",
    "HudModel",
    "BonusColor",
    "EndLaserGlowColor",
    "EndLightColor",
    "EnemyColor",
    "FadeLightColor",
    "FlashColor",
    "FlashLightColor",
    "FlashLightDuration",
    "FlashLightRadius",
    "FlareIntensity",
    "FriendlyColor",
    "GlowLength",
    "HoloLightIntensity",
    "HoloLightRadius",
    "LaserGlowColor",
    "LightColor",
    "LightDuration",
    "LightOdf",
    "LightRadius",
    "LightSaberTrailColor",
    "NeutralColor",
    "ShadowCaster",
    "color",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvertedClass {
    pub scope: Vec<i64>,
    pub ordinal: i64,
    pub kind: String,
    pub name: String,
    pub base: String,
    pub properties: Vec<(i64, Value)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvertedMission {
    pub scope: Vec<i64>,
    pub name: String,
    pub ordinal: i64,
    pub unresolved_arguments: CountOrNm,
    pub facts: Value,
}

#[derive(Clone, Debug, Default)]
pub struct ConvertedFile {
    pub classes: Vec<ConvertedClass>,
    pub missions: Vec<ConvertedMission>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PooledClassRecord {
    pub kind: String,
    pub name: String,
    pub base: String,
    pub properties: Vec<(i64, Value)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PooledFile {
    pub classes: Vec<(Vec<i64>, i64, i64)>,
    pub missions: Vec<ConvertedMission>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameplayTableDoc {
    pub schema: i64,
    pub game: String,
    pub class_pool: Vec<PooledClassRecord>,
    #[serde(with = "json::ordered_map")]
    pub files: Vec<(String, PooledFile)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableSourceSummary {
    pub game: String,
    pub platform: String,
    pub census_sha256: String,
    pub table: String,
    pub table_sha256: String,
    pub source_files: i64,
    pub class_definitions: i64,
    pub distinct_class_records: i64,
    pub missions: i64,
    pub presentation_values_left_out: i64,
    pub omitted_property_values: i64,
    pub unmeasured_mission_fields: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableManifest {
    pub schema: i64,
    pub status: String,
    pub sources: Vec<TableSourceSummary>,
}

pub fn presentation_hashes() -> &'static BTreeSet<u32> {
    static SET: OnceLock<BTreeSet<u32>> = OnceLock::new();
    SET.get_or_init(|| {
        PRESENTATION_NAMES
            .iter()
            .map(|n| fnv1a_lowercase(n))
            .collect()
    })
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_./\\:;<>+@*?=-]*$").unwrap())
}

fn ident_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_./\\:<>+@*?= -]*$").unwrap())
}

fn team_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^-?[0-9]+$").unwrap())
}

fn drive_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z]:").unwrap())
}

pub fn validate_name(value: &str, spaces: bool) -> Result<String> {
    let re = if spaces { ident_re() } else { token_re() };
    if value.len() > 256 || !re.is_match(value) {
        bail!("invalid identifier in census");
    }
    Ok(value.to_owned())
}

fn name_val(value: &Value, spaces: bool) -> Result<String> {
    let Some(s) = value.as_str() else {
        bail!("invalid identifier in census");
    };
    validate_name(s, spaces)
}

fn integer(value: &Value, maximum: Option<i64>) -> Result<i64> {
    let Value::Int(n) = value else {
        bail!("invalid nonnegative integer in census");
    };
    if *n < 0 || maximum.is_some_and(|m| *n > m) {
        bail!("invalid nonnegative integer in census");
    }
    Ok(*n)
}

fn numeric(value: &Value) -> Result<Value> {
    match value {
        Value::Null => Ok(Value::Null),
        Value::Str(s) if s == "NM" => Ok(Value::Str("NM".into())),
        Value::Int(n) => Ok(Value::Int(*n)),
        Value::BigInt(s) => Ok(Value::BigInt(s.clone())),
        Value::Float(f) => {
            if !f.is_finite() {
                bail!("nonfinite number in census");
            }
            Ok(Value::Float(*f))
        }
        _ => bail!("expected numeric census value"),
    }
}

pub fn scalar(value: &Value) -> Result<Value> {
    match value {
        Value::Arr(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                if matches!(item, Value::Arr(_) | Value::Obj(_)) {
                    bail!("nested ODF property value");
                }
                out.push(scalar(item)?);
            }
            Ok(Value::Arr(out))
        }
        Value::Str(s) => Ok(Value::Str(validate_name(s, false)?)),
        Value::Null => Ok(Value::Null),
        Value::Bool(b) => Ok(Value::Bool(*b)),
        _ => numeric(value),
    }
}

fn scope(value: &Value) -> Result<Vec<i64>> {
    let Some(items) = value.as_arr() else {
        bail!("scope must be a list of sublevel hashes");
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(integer(item, Some(0xFFFF_FFFF))?);
    }
    Ok(out)
}

fn count_or_nm(value: &Value) -> Result<CountOrNm> {
    if value.as_str() == Some("NM") {
        Ok(CountOrNm::Nm("NM".into()))
    } else {
        Ok(CountOrNm::Count(integer(value, None)?))
    }
}

pub fn count_nm(value: &Value) -> usize {
    match value {
        Value::Obj(v) => v.iter().map(|(_, val)| count_nm(val)).sum(),
        Value::Arr(items) => items.iter().map(count_nm).sum(),
        Value::Str(s) if s == "NM" => 1,
        _ => 0,
    }
}

fn normalize_posix_path(value: &str) -> String {
    let parts: Vec<&str> = value
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

fn source_file(value: &Value) -> Result<String> {
    let s = name_val(value, true)?;
    if s.is_empty()
        || s.starts_with('/')
        || s.contains('\\')
        || s.split('/').any(|p| p == "..")
        || drive_re().is_match(&s)
    {
        bail!("unsafe relative LVL path");
    }
    Ok(normalize_posix_path(&s))
}

fn validate_sequence<F>(v: &Value, validate: F) -> Result<Value>
where
    F: Fn(&Value) -> Result<Value>,
{
    if v.as_str() == Some("NM") {
        return Ok(Value::Str("NM".into()));
    }
    let Some(items) = v.as_arr() else {
        bail!("expected mission list");
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(validate(item)?);
    }
    Ok(Value::Arr(out))
}

fn validate_mapping<F>(v: &Value, validate: F, capture: bool) -> Result<Value>
where
    F: Fn(&Value) -> Result<Value>,
{
    if v.as_str() == Some("NM") {
        return Ok(Value::Str("NM".into()));
    }
    let Some(entries) = v.as_obj() else {
        bail!("expected mission map");
    };
    let mut out = Vec::with_capacity(entries.len());
    for (key, child) in entries {
        let team = if capture {
            let Some((cp, t)) = key.rsplit_once('/') else {
                bail!("invalid capture key");
            };
            validate_name(cp, true)?;
            t
        } else {
            key.as_str()
        };
        if !team_re().is_match(team) {
            bail!("invalid mission team index");
        }
        out.push((key.clone(), validate(child)?));
    }
    Ok(Value::Obj(out))
}

fn validate_boolean(v: &Value) -> Result<Value> {
    if v.as_str() == Some("NM") {
        Ok(Value::Str("NM".into()))
    } else if let Value::Bool(b) = v {
        Ok(Value::Bool(*b))
    } else {
        bail!("expected mission boolean");
    }
}

fn validate_lua_team(v: &Value) -> Result<Value> {
    if v.as_str() == Some("NM") {
        return Ok(Value::Str("NM".into()));
    }
    if let Value::Int(n) = v {
        if (1..=255).contains(n) {
            return Ok(Value::Int(*n));
        }
    }
    bail!("invalid Lua team number");
}

fn validate_tuple(v: &Value, checks: &[fn(&Value) -> Result<Value>]) -> Result<Value> {
    if v.as_str() == Some("NM") {
        return Ok(Value::Str("NM".into()));
    }
    let Some(items) = v.as_arr() else {
        bail!("invalid mission record shape");
    };
    if items.len() != checks.len() {
        bail!("invalid mission record shape");
    }
    let mut out = Vec::with_capacity(items.len());
    for (item, check) in items.iter().zip(checks) {
        out.push(check(item)?);
    }
    Ok(Value::Arr(out))
}

fn ident_val(v: &Value) -> Result<Value> {
    Ok(Value::Str(name_val(v, true)?))
}

pub fn mission_facts(value: &Value) -> Result<Value> {
    if value.as_str() == Some("NM") {
        return Ok(Value::Str("NM".into()));
    }
    let Some(entries) = value.as_obj() else {
        bail!("mission facts must be an object or NM");
    };
    let mut out = Vec::with_capacity(entries.len());
    for (key, v) in entries {
        let converted = match key.as_str() {
            "attacking" | "numbots" | "ai_view" | "ai_snipe" | "fly" | "bird_count" | "fly_min"
            | "fly_ai_min" | "fly_ai_max" | "particle_lod_bias" => numeric(v)?,
            "units" | "tickets" | "ai_aggr" => validate_mapping(v, numeric, false)?,
            "names" | "heroes" => validate_mapping(v, ident_val, false)?,
            "death_regions" | "posts" | "killed" | "layers" => validate_sequence(v, ident_val)?,
            "spawn" => {
                if matches!(v, Value::Null) {
                    Value::Null
                } else {
                    validate_tuple(v, &[numeric, numeric])?
                }
            }
            "classes" => validate_mapping(
                v,
                |rows| {
                    validate_sequence(rows, |r| validate_tuple(r, &[ident_val, numeric, numeric]))
                },
                false,
            )?,
            "bird_types" => {
                validate_mapping(v, |r| validate_tuple(r, &[numeric, ident_val]), false)?
            }
            "cps" | "ai_damage" => {
                validate_sequence(v, |r| validate_tuple(r, &[ident_val, numeric]))?
            }
            "local_team_relations" => validate_sequence(v, |r| {
                validate_tuple(r, &[validate_lua_team, validate_lua_team, validate_boolean])
            })?,
            "class_load_order" => {
                validate_sequence(v, |r| validate_tuple(r, &[ident_val, ident_val]))?
            }
            "ai_capture" => validate_mapping(v, validate_boolean, true)?,
            _ => bail!("unsupported mission fact field"),
        };
        out.push((key.clone(), converted));
    }
    Ok(Value::Obj(out))
}

pub fn convert(census: &Value) -> Result<(String, BTreeMap<String, ConvertedFile>, usize, usize)> {
    if census.get("schema").and_then(Value::as_i64) != Some(1) {
        bail!("unsupported census schema");
    }
    let source = census
        .get("source")
        .ok_or_else(|| anyhow::anyhow!("missing source"))?;
    let game = source
        .get("game")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing source.game"))?;
    let platform = source
        .get("platform")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing source.platform"))?;
    if platform != "ps2" || !matches!(game, "bf1" | "bf2") {
        bail!("reference tables require an identified PS2 census");
    }
    let pres = presentation_hashes();
    let mut files: BTreeMap<String, ConvertedFile> = BTreeMap::new();
    let mut omitted = 0usize;
    let mut dropped = 0usize;

    let entities = census
        .get("entities")
        .and_then(Value::as_arr)
        .ok_or_else(|| anyhow::anyhow!("missing entities"))?;
    for row in entities {
        let kind = row
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("missing kind"))?;
        if !matches!(kind, "entc" | "wpnc" | "ordc" | "expc") {
            bail!("unsupported class kind");
        }
        let file = source_file(
            row.get("file")
                .ok_or_else(|| anyhow::anyhow!("missing file"))?,
        )?;
        let target = files.entry(file).or_default();
        let raw_props = row
            .get("properties")
            .and_then(Value::as_arr)
            .ok_or_else(|| anyhow::anyhow!("missing properties"))?;
        let mut props = Vec::new();
        for pair in raw_props {
            let Some(arr) = pair.as_arr() else {
                bail!("invalid property entry");
            };
            if arr.len() != 2 {
                bail!("invalid property entry");
            }
            let Value::Int(key) = arr[0] else {
                bail!("invalid property hash");
            };
            if !(0..=0xFFFF_FFFF).contains(&key) {
                bail!("invalid property hash");
            }
            if pres.contains(&(key as u32)) {
                dropped += 1;
                continue;
            }
            if count_nm(&arr[1]) > 0 {
                omitted += 1;
            }
            props.push((key, scalar(&arr[1])?));
        }
        target.classes.push(ConvertedClass {
            scope: scope(
                row.get("scope")
                    .ok_or_else(|| anyhow::anyhow!("missing scope"))?,
            )?,
            ordinal: integer(
                row.get("ordinal")
                    .ok_or_else(|| anyhow::anyhow!("missing ordinal"))?,
                None,
            )?,
            kind: kind.to_owned(),
            name: name_val(
                row.get("name")
                    .ok_or_else(|| anyhow::anyhow!("missing name"))?,
                true,
            )?,
            base: name_val(
                row.get("base")
                    .ok_or_else(|| anyhow::anyhow!("missing base"))?,
                true,
            )?,
            properties: props,
        });
    }

    if let Some(missions) = census.get("missions").and_then(Value::as_arr) {
        for row in missions {
            let file = source_file(
                row.get("file")
                    .ok_or_else(|| anyhow::anyhow!("missing file"))?,
            )?;
            let target = files.entry(file).or_default();
            let ord = match row.get("ordinal") {
                Some(v) => integer(v, None)?,
                None => 0,
            };
            let unres = match row.get("unresolved_arguments") {
                Some(v) => count_or_nm(v)?,
                None => CountOrNm::Nm("NM".into()),
            };
            target.missions.push(ConvertedMission {
                scope: scope(
                    row.get("scope")
                        .ok_or_else(|| anyhow::anyhow!("missing scope"))?,
                )?,
                name: name_val(
                    row.get("name")
                        .ok_or_else(|| anyhow::anyhow!("missing name"))?,
                    true,
                )?,
                ordinal: ord,
                unresolved_arguments: unres,
                facts: mission_facts(
                    row.get("facts")
                        .ok_or_else(|| anyhow::anyhow!("missing facts"))?,
                )?,
            });
        }
    }

    Ok((game.to_owned(), files, omitted, dropped))
}

pub fn encoded<T: Serialize>(document: &T) -> Result<Vec<u8>> {
    let mut s = json::to_string(document, Style::compact())?;
    s.push('\n');
    Ok(s.into_bytes())
}

pub fn pooled(game: &str, files: &BTreeMap<String, ConvertedFile>) -> Result<GameplayTableDoc> {
    let mut pool: Vec<PooledClassRecord> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut layout: Vec<(String, PooledFile)> = Vec::new();
    for (file, rows) in files {
        let mut entries = Vec::with_capacity(rows.classes.len());
        for row in &rows.classes {
            let record = PooledClassRecord {
                kind: row.kind.clone(),
                name: row.name.clone(),
                base: row.base.clone(),
                properties: row.properties.clone(),
            };
            let key = Value::parse(&json::to_string(&record, Style::compact())?)?
                .text(Style::line().sorted())?;
            let idx = match index.get(&key) {
                Some(&i) => i,
                None => {
                    let i = pool.len();
                    index.insert(key, i);
                    pool.push(record);
                    i
                }
            };
            entries.push((row.scope.clone(), row.ordinal, idx as i64));
        }
        layout.push((
            file.clone(),
            PooledFile {
                classes: entries,
                missions: rows.missions.clone(),
            },
        ));
    }
    Ok(GameplayTableDoc {
        schema: 2,
        game: game.to_owned(),
        class_pool: pool,
        files: layout,
    })
}

fn collect_all_entries(
    dir: &Path,
    root: &Path,
    files: &mut BTreeSet<String>,
    symlinks: &mut bool,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            *symlinks = true;
        }
        if meta.is_dir() {
            collect_all_entries(&path, root, files, symlinks)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            files.insert(rel);
        }
    }
    Ok(())
}

pub fn generate(inputs: &[PathBuf], out: &Path) -> Result<TableManifest> {
    let mut prepared: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut summaries: Vec<TableSourceSummary> = Vec::new();
    let mut games: BTreeSet<String> = BTreeSet::new();

    for path in inputs {
        let raw = std::fs::read(path)?;
        let text = std::str::from_utf8(&raw)?;
        let census = Value::parse(text)?;
        let (game, files, omitted, dropped) = convert(&census)?;
        if !games.insert(game.clone()) {
            bail!("only one reference source per game");
        }
        let document = pooled(&game, &files)?;
        let data = encoded(&document)?;
        let table_name = format!("{game}.json");
        let class_defs: usize = files.values().map(|r| r.classes.len()).sum();
        let distinct = document.class_pool.len();
        let missions_count: usize = files.values().map(|r| r.missions.len()).sum();
        let unmeasured: usize = files
            .values()
            .flat_map(|r| r.missions.iter())
            .map(|m| count_nm(&m.facts))
            .sum();
        let table_sha = geometry::fingerprint(&data);
        prepared.insert(table_name.clone(), data);
        summaries.push(TableSourceSummary {
            game,
            platform: "ps2".into(),
            census_sha256: geometry::fingerprint(&raw),
            table: table_name,
            table_sha256: table_sha,
            source_files: files.len() as i64,
            class_definitions: class_defs as i64,
            distinct_class_records: distinct as i64,
            missions: missions_count as i64,
            presentation_values_left_out: dropped as i64,
            omitted_property_values: omitted as i64,
            unmeasured_mission_fields: unmeasured as i64,
        });
    }

    summaries.sort_by(|a, b| a.game.cmp(&b.game));
    let manifest = TableManifest {
        schema: 2,
        status: "reference_export_not_runtime_override".into(),
        sources: summaries,
    };
    let mut manifest_text = json::to_string(&manifest, Style::indent(2))?;
    manifest_text.push('\n');
    prepared.insert("manifest.json".into(), manifest_text.into_bytes());

    if std::fs::symlink_metadata(out)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        bail!("output must not be a symlink");
    }
    if out.exists() {
        let mut actual = BTreeSet::new();
        let mut has_symlink = false;
        collect_all_entries(out, out, &mut actual, &mut has_symlink)?;
        let expected: BTreeSet<String> = prepared.keys().cloned().collect();
        if actual.difference(&expected).next().is_some() {
            bail!("output has stale or foreign files; use an empty output directory");
        }
        if has_symlink {
            bail!("output contains a symlink");
        }
    }
    for (rel, data) in &prepared {
        let target = out.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, data)?;
    }
    Ok(manifest)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = crate::util::Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!("usage: cargo xtask gameplay table CENSUS.json ... --out DIRECTORY");
        return Ok(0);
    }
    let out = a.value("--out")?.map(PathBuf::from);
    let inputs: Vec<PathBuf> = a.rest()?.into_iter().map(PathBuf::from).collect();
    let (Some(out), false) = (out, inputs.is_empty()) else {
        return usage("usage: cargo xtask gameplay table CENSUS.json ... --out DIRECTORY");
    };
    let manifest = generate(&inputs, &out)?;
    let summary: BTreeMap<&str, i64> = manifest
        .sources
        .iter()
        .map(|s| (s.game.as_str(), s.distinct_class_records))
        .collect();
    println!("{}", json::to_string(&summary, Style::line().sorted())?);
    Ok(0)
}
