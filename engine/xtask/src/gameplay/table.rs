//! Generate a PS2 reference table from version_census JSON, without asset payloads
//! (ported from scripts/gameplay_table.py).
//!
//!     cargo xtask gameplay table CENSUS.json ... --out DIRECTORY

use crate::util::usage;
use crate::version::geometry;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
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

fn name_json(value: &PyJson, spaces: bool) -> Result<String> {
    let Some(s) = value.as_str() else {
        bail!("invalid identifier in census");
    };
    validate_name(s, spaces)
}

fn integer(value: &PyJson, maximum: Option<i64>) -> Result<i64> {
    let PyJson::Int(n) = value else {
        bail!("invalid nonnegative integer in census");
    };
    if *n < 0 || maximum.is_some_and(|m| *n > m) {
        bail!("invalid nonnegative integer in census");
    }
    Ok(*n)
}

fn numeric(value: &PyJson) -> Result<PyJson> {
    match value {
        PyJson::Null => Ok(PyJson::Null),
        PyJson::Str(s) if s == "NM" => Ok(PyJson::Str("NM".into())),
        PyJson::Int(n) => Ok(PyJson::Int(*n)),
        PyJson::BigInt(s) => Ok(PyJson::BigInt(s.clone())),
        PyJson::Float(f) => {
            if !f.is_finite() {
                bail!("nonfinite number in census");
            }
            Ok(PyJson::Float(*f))
        }
        _ => bail!("expected numeric census value"),
    }
}

pub fn scalar(value: &PyJson) -> Result<PyJson> {
    match value {
        PyJson::Arr(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                if matches!(item, PyJson::Arr(_) | PyJson::Obj(_) | PyJson::ObjOrd(_)) {
                    bail!("nested ODF property value");
                }
                out.push(scalar(item)?);
            }
            Ok(PyJson::Arr(out))
        }
        PyJson::Str(s) => Ok(PyJson::Str(validate_name(s, false)?)),
        PyJson::Null => Ok(PyJson::Null),
        PyJson::Bool(b) => Ok(PyJson::Bool(*b)),
        _ => numeric(value),
    }
}

fn scope(value: &PyJson) -> Result<Vec<PyJson>> {
    let Some(items) = value.as_arr() else {
        bail!("scope must be a list of sublevel hashes");
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(PyJson::Int(integer(item, Some(0xFFFF_FFFF))?));
    }
    Ok(out)
}

fn count_or_nm(value: &PyJson) -> Result<PyJson> {
    if value.as_str() == Some("NM") {
        Ok(PyJson::Str("NM".into()))
    } else {
        Ok(PyJson::Int(integer(value, None)?))
    }
}

pub fn count_nm(value: &PyJson) -> usize {
    match value {
        PyJson::Obj(m) => m.values().map(count_nm).sum(),
        PyJson::ObjOrd(v) => v.iter().map(|(_, val)| count_nm(val)).sum(),
        PyJson::Arr(items) => items.iter().map(count_nm).sum(),
        PyJson::Str(s) if s == "NM" => 1,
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

fn source_file(value: &PyJson) -> Result<String> {
    let s = name_json(value, true)?;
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

fn validate_sequence<F>(v: &PyJson, validate: F) -> Result<PyJson>
where
    F: Fn(&PyJson) -> Result<PyJson>,
{
    if v.as_str() == Some("NM") {
        return Ok(PyJson::Str("NM".into()));
    }
    let Some(items) = v.as_arr() else {
        bail!("expected mission list");
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(validate(item)?);
    }
    Ok(PyJson::Arr(out))
}

fn validate_mapping<F>(v: &PyJson, validate: F, capture: bool) -> Result<PyJson>
where
    F: Fn(&PyJson) -> Result<PyJson>,
{
    if v.as_str() == Some("NM") {
        return Ok(PyJson::Str("NM".into()));
    }
    let entries: Vec<(&String, &PyJson)> = match v {
        PyJson::Obj(m) => m.iter().collect(),
        PyJson::ObjOrd(o) => o.iter().map(|(k, v)| (k, v)).collect(),
        _ => bail!("expected mission map"),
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
    Ok(PyJson::ObjOrd(out))
}

fn validate_boolean(v: &PyJson) -> Result<PyJson> {
    if v.as_str() == Some("NM") {
        Ok(PyJson::Str("NM".into()))
    } else if let PyJson::Bool(b) = v {
        Ok(PyJson::Bool(*b))
    } else {
        bail!("expected mission boolean");
    }
}

fn validate_lua_team(v: &PyJson) -> Result<PyJson> {
    if v.as_str() == Some("NM") {
        return Ok(PyJson::Str("NM".into()));
    }
    if let PyJson::Int(n) = v {
        if (1..=255).contains(n) {
            return Ok(PyJson::Int(*n));
        }
    }
    bail!("invalid Lua team number");
}

pub fn mission_facts(value: &PyJson) -> Result<PyJson> {
    if value.as_str() == Some("NM") {
        return Ok(PyJson::Str("NM".into()));
    }
    let entries: Vec<(&String, &PyJson)> = match value {
        PyJson::Obj(m) => m.iter().collect(),
        PyJson::ObjOrd(o) => o.iter().map(|(k, v)| (k, v)).collect(),
        _ => bail!("mission facts must be an object or NM"),
    };
    let ident = |v: &PyJson| Ok(PyJson::Str(name_json(v, true)?));
    let mut out = Vec::with_capacity(entries.len());
    for (key, v) in entries {
        let converted = match key.as_str() {
            "attacking" | "numbots" | "ai_view" | "ai_snipe" | "fly" | "bird_count" | "fly_min"
            | "fly_ai_min" | "fly_ai_max" | "particle_lod_bias" => numeric(v)?,
            "units" | "tickets" | "ai_aggr" => validate_mapping(v, numeric, false)?,
            "names" | "heroes" => validate_mapping(v, ident, false)?,
            "death_regions" | "posts" | "killed" | "layers" => validate_sequence(v, ident)?,
            "spawn" => {
                if matches!(v, PyJson::Null) {
                    PyJson::Null
                } else if v.as_str() == Some("NM") {
                    PyJson::Str("NM".into())
                } else {
                    let Some(items) = v.as_arr() else {
                        bail!("invalid mission record shape");
                    };
                    if items.len() != 2 {
                        bail!("invalid mission record shape");
                    }
                    PyJson::Arr(vec![numeric(&items[0])?, numeric(&items[1])?])
                }
            }
            "classes" => validate_mapping(
                v,
                |rows| {
                    validate_sequence(rows, |r| {
                        if r.as_str() == Some("NM") {
                            return Ok(PyJson::Str("NM".into()));
                        }
                        let Some(items) = r.as_arr() else {
                            bail!("invalid mission record shape");
                        };
                        if items.len() != 3 {
                            bail!("invalid mission record shape");
                        }
                        Ok(PyJson::Arr(vec![
                            ident(&items[0])?,
                            numeric(&items[1])?,
                            numeric(&items[2])?,
                        ]))
                    })
                },
                false,
            )?,
            "bird_types" => validate_mapping(
                v,
                |r| {
                    if r.as_str() == Some("NM") {
                        return Ok(PyJson::Str("NM".into()));
                    }
                    let Some(items) = r.as_arr() else {
                        bail!("invalid mission record shape");
                    };
                    if items.len() != 2 {
                        bail!("invalid mission record shape");
                    }
                    Ok(PyJson::Arr(vec![numeric(&items[0])?, ident(&items[1])?]))
                },
                false,
            )?,
            "cps" | "ai_damage" => validate_sequence(v, |r| {
                if r.as_str() == Some("NM") {
                    return Ok(PyJson::Str("NM".into()));
                }
                let Some(items) = r.as_arr() else {
                    bail!("invalid mission record shape");
                };
                if items.len() != 2 {
                    bail!("invalid mission record shape");
                }
                Ok(PyJson::Arr(vec![ident(&items[0])?, numeric(&items[1])?]))
            })?,
            "local_team_relations" => validate_sequence(v, |r| {
                if r.as_str() == Some("NM") {
                    return Ok(PyJson::Str("NM".into()));
                }
                let Some(items) = r.as_arr() else {
                    bail!("invalid mission record shape");
                };
                if items.len() != 3 {
                    bail!("invalid mission record shape");
                }
                Ok(PyJson::Arr(vec![
                    validate_lua_team(&items[0])?,
                    validate_lua_team(&items[1])?,
                    validate_boolean(&items[2])?,
                ]))
            })?,
            "class_load_order" => validate_sequence(v, |r| {
                if r.as_str() == Some("NM") {
                    return Ok(PyJson::Str("NM".into()));
                }
                let Some(items) = r.as_arr() else {
                    bail!("invalid mission record shape");
                };
                if items.len() != 2 {
                    bail!("invalid mission record shape");
                }
                Ok(PyJson::Arr(vec![ident(&items[0])?, ident(&items[1])?]))
            })?,
            "ai_capture" => validate_mapping(v, validate_boolean, true)?,
            _ => bail!("unsupported mission fact field"),
        };
        out.push((key.clone(), converted));
    }
    Ok(PyJson::ObjOrd(out))
}

#[derive(Clone, Debug, Default)]
pub struct ConvertedFile {
    pub classes: Vec<PyJson>,
    pub missions: Vec<PyJson>,
}

pub fn convert(census: &PyJson) -> Result<(String, BTreeMap<String, ConvertedFile>, usize, usize)> {
    if census.get("schema").and_then(PyJson::as_i64) != Some(1) {
        bail!("unsupported census schema");
    }
    let source = census
        .get("source")
        .ok_or_else(|| anyhow::anyhow!("missing source"))?;
    let game = source
        .get("game")
        .and_then(PyJson::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing source.game"))?;
    let platform = source
        .get("platform")
        .and_then(PyJson::as_str)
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
        .and_then(PyJson::as_arr)
        .ok_or_else(|| anyhow::anyhow!("missing entities"))?;
    for row in entities {
        let kind = row
            .get("kind")
            .and_then(PyJson::as_str)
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
            .and_then(PyJson::as_arr)
            .ok_or_else(|| anyhow::anyhow!("missing properties"))?;
        let mut props = Vec::new();
        for pair in raw_props {
            let Some(arr) = pair.as_arr() else {
                bail!("invalid property entry");
            };
            if arr.len() != 2 {
                bail!("invalid property entry");
            }
            let PyJson::Int(key) = arr[0] else {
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
            props.push(PyJson::Arr(vec![PyJson::Int(key), scalar(&arr[1])?]));
        }
        target.classes.push(PyJson::obj_ord([
            (
                "scope",
                PyJson::Arr(scope(
                    row.get("scope")
                        .ok_or_else(|| anyhow::anyhow!("missing scope"))?,
                )?),
            ),
            (
                "ordinal",
                PyJson::Int(integer(
                    row.get("ordinal")
                        .ok_or_else(|| anyhow::anyhow!("missing ordinal"))?,
                    None,
                )?),
            ),
            ("kind", PyJson::Str(kind.to_owned())),
            (
                "name",
                PyJson::Str(name_json(
                    row.get("name")
                        .ok_or_else(|| anyhow::anyhow!("missing name"))?,
                    true,
                )?),
            ),
            (
                "base",
                PyJson::Str(name_json(
                    row.get("base")
                        .ok_or_else(|| anyhow::anyhow!("missing base"))?,
                    true,
                )?),
            ),
            ("properties", PyJson::Arr(props)),
        ]));
    }

    if let Some(missions) = census.get("missions").and_then(PyJson::as_arr) {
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
                None => PyJson::Str("NM".into()),
            };
            target.missions.push(PyJson::obj_ord([
                (
                    "scope",
                    PyJson::Arr(scope(
                        row.get("scope")
                            .ok_or_else(|| anyhow::anyhow!("missing scope"))?,
                    )?),
                ),
                (
                    "name",
                    PyJson::Str(name_json(
                        row.get("name")
                            .ok_or_else(|| anyhow::anyhow!("missing name"))?,
                        true,
                    )?),
                ),
                ("ordinal", PyJson::Int(ord)),
                ("unresolved_arguments", unres),
                (
                    "facts",
                    mission_facts(
                        row.get("facts")
                            .ok_or_else(|| anyhow::anyhow!("missing facts"))?,
                    )?,
                ),
            ]));
        }
    }

    Ok((game.to_owned(), files, omitted, dropped))
}

pub fn encoded(document: &PyJson) -> Result<Vec<u8>> {
    let mut s = document.dumps_compact()?;
    s.push('\n');
    Ok(s.into_bytes())
}

pub fn pooled(game: &str, files: &BTreeMap<String, ConvertedFile>) -> Result<PyJson> {
    let mut pool: Vec<PyJson> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut layout: Vec<(String, PyJson)> = Vec::new();
    for (file, rows) in files {
        let mut entries = Vec::with_capacity(rows.classes.len());
        for row in &rows.classes {
            let record = PyJson::obj_ord([
                ("kind", row.get("kind").unwrap().clone()),
                ("name", row.get("name").unwrap().clone()),
                ("base", row.get("base").unwrap().clone()),
                ("properties", row.get("properties").unwrap().clone()),
            ]);
            let key = record.dumps_sorted_default()?;
            let idx = match index.get(&key) {
                Some(&i) => i,
                None => {
                    let i = pool.len();
                    index.insert(key, i);
                    pool.push(record);
                    i
                }
            };
            entries.push(PyJson::Arr(vec![
                row.get("scope").unwrap().clone(),
                row.get("ordinal").unwrap().clone(),
                PyJson::Int(idx as i64),
            ]));
        }
        layout.push((
            file.clone(),
            PyJson::obj_ord([
                ("classes", PyJson::Arr(entries)),
                ("missions", PyJson::Arr(rows.missions.clone())),
            ]),
        ));
    }
    Ok(PyJson::obj_ord([
        ("schema", PyJson::Int(2)),
        ("game", PyJson::Str(game.to_owned())),
        ("class_pool", PyJson::Arr(pool)),
        ("files", PyJson::ObjOrd(layout)),
    ]))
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

pub fn generate(inputs: &[PathBuf], out: &Path) -> Result<PyJson> {
    let mut prepared: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut summaries: Vec<(String, PyJson)> = Vec::new();
    let mut games: BTreeSet<String> = BTreeSet::new();

    for path in inputs {
        let raw = std::fs::read(path)?;
        let text = std::str::from_utf8(&raw)?;
        let census = PyJson::parse(text)?;
        let (game, files, omitted, dropped) = convert(&census)?;
        if !games.insert(game.clone()) {
            bail!("only one reference source per game");
        }
        let document = pooled(&game, &files)?;
        let data = encoded(&document)?;
        let table_name = format!("{game}.json");
        let class_defs: usize = files.values().map(|r| r.classes.len()).sum();
        let distinct = document
            .get("class_pool")
            .and_then(PyJson::as_arr)
            .map_or(0, |a| a.len());
        let missions_count: usize = files.values().map(|r| r.missions.len()).sum();
        let unmeasured: usize = files
            .values()
            .flat_map(|r| r.missions.iter())
            .map(|m| count_nm(m.get("facts").unwrap_or(&PyJson::Null)))
            .sum();
        let table_sha = geometry::fingerprint(&data);
        prepared.insert(table_name.clone(), data);
        summaries.push((
            game.clone(),
            PyJson::obj_ord([
                ("game", PyJson::Str(game)),
                ("platform", PyJson::Str("ps2".into())),
                ("census_sha256", PyJson::Str(geometry::fingerprint(&raw))),
                ("table", PyJson::Str(table_name)),
                ("table_sha256", PyJson::Str(table_sha)),
                ("source_files", PyJson::Int(files.len() as i64)),
                ("class_definitions", PyJson::Int(class_defs as i64)),
                ("distinct_class_records", PyJson::Int(distinct as i64)),
                ("missions", PyJson::Int(missions_count as i64)),
                ("presentation_values_left_out", PyJson::Int(dropped as i64)),
                ("omitted_property_values", PyJson::Int(omitted as i64)),
                ("unmeasured_mission_fields", PyJson::Int(unmeasured as i64)),
            ]),
        ));
    }

    summaries.sort_by(|a, b| a.0.cmp(&b.0));
    let manifest = PyJson::obj_ord([
        ("schema", PyJson::Int(2)),
        (
            "status",
            PyJson::Str("reference_export_not_runtime_override".into()),
        ),
        (
            "sources",
            PyJson::Arr(summaries.into_iter().map(|(_, s)| s).collect()),
        ),
    ]);
    let mut manifest_text = manifest.dumps_indent(2)?;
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
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut out: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                if i >= args.len() {
                    return usage("--out needs a value");
                }
                out = Some(PathBuf::from(&args[i]));
                i += 1;
            }
            "-h" | "--help" => {
                println!("usage: cargo xtask gameplay table CENSUS.json ... --out DIRECTORY");
                return Ok(0);
            }
            s if s.starts_with('-') => return usage(format!("unknown flag {s}")),
            other => {
                inputs.push(PathBuf::from(other));
                i += 1;
            }
        }
    }
    let (Some(out), false) = (out, inputs.is_empty()) else {
        return usage("usage: cargo xtask gameplay table CENSUS.json ... --out DIRECTORY");
    };
    let manifest = generate(&inputs, &out)?;
    let mut summary = BTreeMap::new();
    if let Some(sources) = manifest.get("sources").and_then(PyJson::as_arr) {
        for s in sources {
            if let (Some(g), Some(d)) = (
                s.get("game").and_then(PyJson::as_str),
                s.get("distinct_class_records").and_then(PyJson::as_i64),
            ) {
                summary.insert(g.to_owned(), PyJson::Int(d));
            }
        }
    }
    println!("{}", PyJson::Obj(summary).dumps_sorted_default()?);
    Ok(0)
}
