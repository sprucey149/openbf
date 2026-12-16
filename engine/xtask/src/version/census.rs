//! Read-only Battlefront census: names and numbers, never assets or bytecode.
//!
//!     cargo xtask version census scan INPUT --out OUT [--no-geometry]
//!     cargo xtask version census compare LEFT RIGHT --out OUT

use super::geometry::{self, GeometrySection, ParsedGeometry};
use super::sky::{self, SkyVal};
use crate::json::{self, Style, Value};
use crate::util::{usage, Args};
use anyhow::{bail, Context, Result};
use missiongen::vm::{TableKey, Val};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceInfo {
    #[serde(default)]
    pub game: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_format_counts: Option<BTreeMap<String, i64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub bytes: i64,
    pub name: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContentRow {
    pub file: String,
    pub kind: String,
    pub name: String,
    pub ordinal: i64,
    pub scope: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityRow {
    pub base: Value,
    pub file: String,
    pub kind: String,
    pub name: String,
    pub ordinal: i64,
    pub properties: Vec<(i64, Value)>,
    pub scope: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaticCall {
    pub arguments: Vec<Value>,
    pub control_flow: String,
    pub function: String,
    pub prototype: Vec<i64>,
    pub verb: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MissionRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub facts: Value,
    pub file: String,
    pub kind: String,
    pub name: String,
    pub ordinal: i64,
    pub scope: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub static_calls: Option<Vec<StaticCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unresolved_arguments: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyRow {
    pub file: String,
    pub low_res_terrain: BTreeMap<String, SkyVal>,
    pub name: String,
    pub ordinal: i64,
    pub scope: Vec<i64>,
    pub sky_info: BTreeMap<String, SkyVal>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CensusError {
    Geometry {
        error: String,
        file: String,
        offset: i64,
        scope: Vec<i64>,
        tag: String,
    },
    NotUcfb {
        error: String,
        file: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CensusDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation_registry_sha256: Option<String>,
    #[serde(default)]
    pub content: Vec<ContentRow>,
    #[serde(default)]
    pub entities: Vec<EntityRow>,
    #[serde(default)]
    pub errors: Vec<CensusError>,
    #[serde(default)]
    pub files: Vec<FileEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<GeometrySection>,
    #[serde(default)]
    pub missions: Vec<MissionRow>,
    #[serde(default)]
    pub schema: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skies: Option<Vec<SkyRow>>,
    #[serde(default)]
    pub source: SourceInfo,
    #[serde(default)]
    pub unmeasured: Vec<String>,
}

const MAX_FILE: u64 = 2 << 30;

fn name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_./\\:<>+@*?=;|-]+$").unwrap())
}

fn num_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?$").unwrap())
}

fn split_ws_comma(s: &str) -> Vec<&str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"[\s,]+").unwrap());
    re.split(s).collect()
}

pub fn is_class_tag(tag: &[u8; 4]) -> bool {
    matches!(tag, b"entc" | b"wpnc" | b"ordc" | b"expc")
}

fn is_content_tag(tag: &[u8; 4]) -> bool {
    is_class_tag(tag)
        || matches!(
            tag,
            b"modl"
                | b"skel"
                | b"coll"
                | b"gmod"
                | b"tex_"
                | b"wrld"
                | b"tern"
                | b"zaa_"
                | b"zaf_"
                | b"scr_"
                | b"font"
                | b"plan"
                | b"path"
                | b"prim"
        )
}

fn is_all_resource_tag(tag: &[u8; 4]) -> bool {
    is_content_tag(tag)
        || matches!(
            tag,
            b"PATH"
                | b"lght"
                | b"Locl"
                | b"mcfg"
                | b"fx__"
                | b"snd_"
                | b"anim"
                | b"bnd_"
                | b"shdw"
                | b"CLTH"
                | b"comb"
                | b"sky_"
                | b"plnp"
        )
}

fn is_geometry_tag(tag: &[u8; 4]) -> bool {
    matches!(
        tag,
        b"coll" | b"prim" | b"wrld" | b"tern" | b"zaa_" | b"plan" | b"plnp" | b"path" | b"PATH"
    )
}

fn display_text_properties() -> &'static BTreeSet<u32> {
    static SET: OnceLock<BTreeSet<u32>> = OnceLock::new();
    SET.get_or_init(|| BTreeSet::from([fnv1a_lowercase("Label")]))
}

fn token_properties() -> &'static BTreeSet<u32> {
    static SET: OnceLock<BTreeSet<u32>> = OnceLock::new();
    SET.get_or_init(|| {
        [
            "VOSound",
            "ControlSpeed",
            "BoostSound",
            "AnimationTrigger",
            "ComboAnimationBank",
            "AmbientSound",
            "AttachToHardpoint",
            "HitLocation",
            "DamageLength",
            "SoundProperty",
            "OffhandFirePointName",
            "HoloImageGeometry",
            "PowerupSound",
            "BuildingCollisionPrim",
            "VehicleCollisionPrim",
            "TurretYawSound",
            "TurretPitchSound",
            "TurretActivateSound",
            "Emitter",
            "AttachedFirePoint",
            "ChargeSound",
            "CapturedSound",
            "DischargeSound",
            "LostSound",
            "DisputeSound",
            "TurretDeactivateSound",
            "CollisionOtherSound",
            "OrdnanceSound",
            "FireSound",
            "SkeletonName",
            "CustomAnimationBank",
        ]
        .into_iter()
        .map(fnv1a_lowercase)
        .collect()
    })
}

pub type RawChunk<'a> = ([u8; 4], &'a [u8], usize);

pub fn iter_chunks(buf: &[u8]) -> Result<Vec<RawChunk<'_>>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let end = buf.len();
    while pos < end {
        if end - pos < 8 {
            if buf[pos..end].iter().any(|&b| b != 0) {
                bail!("trailing chunk bytes at {pos}");
            }
            return Ok(out);
        }
        let tag: [u8; 4] = buf[pos..pos + 4].try_into().unwrap();
        let size = u32::from_le_bytes(buf[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let stop = pos + 8 + size;
        if stop > end {
            bail!("truncated {:?} chunk at {pos}", tag);
        }
        out.push((tag, &buf[pos + 8..stop], pos));
        let pad = (4 - (size % 4)) % 4;
        pos = stop + pad;
    }
    Ok(out)
}

pub struct Resource<'a> {
    pub scope: Vec<u32>,
    pub tag: [u8; 4],
    pub payload: &'a [u8],
    pub offset: usize,
}

pub fn walk_resources(buf: &[u8]) -> Result<Vec<Resource<'_>>> {
    if buf.len() < 4 || &buf[..4] != b"ucfb" {
        bail!("not a ucfb container");
    }
    let mut out = Vec::new();
    fn walk<'a>(
        data: &'a [u8],
        scope: &[u32],
        offset: usize,
        out: &mut Vec<Resource<'a>>,
    ) -> Result<()> {
        for (tag, payload, at) in iter_chunks(data)? {
            if tag == *b"ucfb" {
                walk(payload, scope, offset + at + 8, out)?;
            } else if tag == *b"lvl_" {
                for (subtag, subpayload, subat) in iter_chunks(payload)? {
                    if is_all_resource_tag(&subtag) {
                        out.push(Resource {
                            scope: scope.to_vec(),
                            tag: subtag,
                            payload: subpayload,
                            offset: offset + at + 8 + subat,
                        });
                    } else {
                        let key = u32::from_le_bytes(subtag);
                        let mut next_scope = scope.to_vec();
                        next_scope.push(key);
                        walk(subpayload, &next_scope, offset + at + 16 + subat, out)?;
                    }
                }
            } else {
                out.push(Resource {
                    scope: scope.to_vec(),
                    tag,
                    payload,
                    offset: offset + at,
                });
            }
        }
        Ok(())
    }
    walk(buf, &[], 0, &mut out)?;
    Ok(out)
}

pub fn cstr(value: &[u8]) -> Result<String> {
    let raw = match value.iter().position(|&b| b == 0) {
        Some(i) => &value[..i],
        None => value,
    };
    if !raw.is_ascii() {
        bail!("non-ascii cstr");
    }
    Ok(std::str::from_utf8(raw)?.to_string())
}

pub fn safe_str(value: &str) -> Value {
    let s = value.trim().trim_matches('"');
    if s.is_empty() {
        return Value::Str(String::new());
    }
    if num_re().is_match(s) {
        if let Ok(n) = s.parse::<f64>() {
            if !n.is_finite() {
                return Value::Str("NM".into());
            }
            if n.fract() == 0.0 {
                return Value::int_from_f64(n);
            }
            return Value::Float(n);
        }
    }
    let parts = split_ws_comma(s);
    if parts.len() > 1 && parts.iter().all(|x| num_re().is_match(x)) {
        return Value::Arr(parts.into_iter().map(safe_str).collect());
    }
    if s.len() <= 256 && name_re().is_match(s) {
        Value::Str(s.to_string())
    } else {
        Value::Str("NM".into())
    }
}

pub fn safe_val(val: &Val) -> Value {
    match val {
        Val::Nil => Value::Null,
        Val::Bool(b) => Value::Bool(*b),
        Val::Num(n) => {
            if n.is_finite() {
                Value::Float(*n)
            } else {
                Value::Str("NM".into())
            }
        }
        Val::Str(s) => safe_str(s),
        Val::Table(t) => {
            let mut out = BTreeMap::new();
            for (k, v) in &t.borrow().entries {
                let key_str = match k {
                    TableKey::Str(s) => name_re().is_match(s).then(|| s.clone()),
                    TableKey::Num(n) => Some(crate::json::num::float_text(*n)),
                };
                if let Some(ks) = key_str {
                    out.insert(ks, safe_val(v));
                }
            }
            Value::Obj(out.into_iter().collect())
        }
        Val::Closure(_) | Val::Unknown(_) => Value::Str("NM".into()),
    }
}

pub fn property_value_val(key: u32, value: &str) -> Value {
    if display_text_properties().contains(&key) {
        return Value::Str("NM".into());
    }
    let result = safe_str(value);
    if result != Value::Str("NM".into()) || !token_properties().contains(&key) {
        return result;
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Value::Str("NM".into());
    }
    let tokens: Vec<Value> = split_ws_comma(trimmed).into_iter().map(safe_str).collect();
    if !tokens.is_empty() && !tokens.iter().any(|t| *t == Value::Str("NM".into())) {
        Value::Arr(tokens)
    } else {
        Value::Str("NM".into())
    }
}

pub fn resource_name(value: &[u8]) -> Result<String> {
    let name = cstr(value)?;
    if name.is_empty() || name.len() > 256 || name.bytes().any(|b| !(32..=126).contains(&b)) {
        bail!("invalid resource name");
    }
    Ok(name)
}

pub fn canonical_path(path: &str) -> String {
    let norm = path.replace('\\', "/").to_ascii_lowercase();
    let mut parts: Vec<&str> = norm.split('/').collect();
    for marker in ["_lvl_ps2", "_lvl_xbox", "_lvl_pc"] {
        if let Some(idx) = parts.iter().position(|&p| p == marker) {
            parts = parts[idx + 1..].to_vec();
            break;
        }
    }
    parts.join("/")
}

fn read_at(file: &mut File, offset: u64, size: u64) -> Result<Vec<u8>> {
    if size > MAX_FILE {
        bail!("unreasonable file size");
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut data = vec![0u8; size as usize];
    if file.read_exact(&mut data).is_err() {
        bail!("truncated disc extent");
    }
    Ok(data)
}

pub fn disc_entries(path: &Path) -> Result<Vec<(String, u64, u64)>> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    for base in [0u64, 0x1830_0000, 0x0FD9_0000, 0x0208_0000] {
        let hdr_off = base + 0x10000;
        if hdr_off + 28 > file_len {
            continue;
        }
        f.seek(SeekFrom::Start(hdr_off))?;
        let mut magic = [0u8; 20];
        if f.read_exact(&mut magic).is_err() || &magic != b"MICROSOFT*XBOX*MEDIA" {
            continue;
        }
        let mut root_hdr = [0u8; 8];
        f.read_exact(&mut root_hdr)?;
        let sector = u32::from_le_bytes(root_hdr[0..4].try_into().unwrap());
        let size = u32::from_le_bytes(root_hdr[4..8].try_into().unwrap());
        let mut out = Vec::new();
        let mut todo = vec![(String::new(), sector, size)];
        let mut seen = BTreeSet::new();
        while let Some((prefix, sector, size)) = todo.pop() {
            if !seen.insert(sector) {
                bail!("cyclic XDVDFS directory");
            }
            if seen.len() > 4096 || size > (4 << 20) {
                bail!("XDVDFS directory limit");
            }
            let data = read_at(&mut f, base + u64::from(sector) * 2048, u64::from(size))?;
            let mut nodes = vec![0usize];
            let mut visited = BTreeSet::new();
            while let Some(off) = nodes.pop() {
                if !visited.insert(off) {
                    bail!("cyclic XDVDFS node");
                }
                if off + 14 > data.len() {
                    bail!("short XDVDFS node");
                }
                let left = u16::from_le_bytes(data[off..off + 2].try_into().unwrap());
                let right = u16::from_le_bytes(data[off + 2..off + 4].try_into().unwrap());
                let start = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
                let length = u32::from_le_bytes(data[off + 8..off + 12].try_into().unwrap());
                let attr = data[off + 12];
                let n = usize::from(data[off + 13]);
                if left == 0xFFFF && right == 0xFFFF {
                    continue;
                }
                if off + 14 + n > data.len() {
                    bail!("short XDVDFS name");
                }
                let raw_name = &data[off + 14..off + 14 + n];
                if !raw_name.is_ascii() {
                    bail!("non-ascii XDVDFS name");
                }
                let name = std::str::from_utf8(raw_name)?;
                let child = format!("{prefix}{name}");
                if (attr & 0x10) != 0 {
                    if length != 0 {
                        todo.push((format!("{child}/"), start, length));
                    }
                } else {
                    out.push((child, base + u64::from(start) * 2048, u64::from(length)));
                }
                if left != 0 {
                    nodes.push(usize::from(left) * 4);
                }
                if right != 0 {
                    nodes.push(usize::from(right) * 4);
                }
            }
        }
        return Ok(out);
    }

    let pvd = read_at(&mut f, 16 * 2048, 2048)?;
    if &pvd[0..7] != b"\x01CD001\x01" {
        bail!("unknown disc format: expected ISO9660 or XDVDFS");
    }
    let root_sector = u32::from_le_bytes(pvd[158..162].try_into().unwrap());
    let root_size = u32::from_le_bytes(pvd[166..170].try_into().unwrap());
    let mut out = Vec::new();
    let mut todo = vec![(String::new(), root_sector, root_size)];
    let mut seen = BTreeSet::new();
    while let Some((prefix, sector, size)) = todo.pop() {
        if !seen.insert(sector) {
            bail!("cyclic ISO9660 directory");
        }
        if seen.len() > 4096 || size > (4 << 20) {
            bail!("ISO9660 directory limit");
        }
        let data = read_at(&mut f, u64::from(sector) * 2048, u64::from(size))?;
        let mut off = 0usize;
        while off < data.len() {
            let n = usize::from(data[off]);
            if n == 0 {
                off = (off / 2048 + 1) * 2048;
                continue;
            }
            if n < 34 || off + n > data.len() {
                bail!("short ISO9660 record");
            }
            let rec = &data[off..off + n];
            let name_len = usize::from(rec[32]);
            if 33 + name_len > n {
                bail!("short ISO9660 record");
            }
            off += n;
            let raw = &rec[33..33 + name_len];
            if raw == b"\0" || raw == b"\x01" {
                continue;
            }
            if !raw.is_ascii() {
                bail!("non-ascii ISO9660 name");
            }
            let name = std::str::from_utf8(raw)?.split(';').next().unwrap_or("");
            let start = u32::from_le_bytes(rec[2..6].try_into().unwrap());
            let length = u32::from_le_bytes(rec[10..14].try_into().unwrap());
            if (rec[25] & 2) != 0 {
                todo.push((format!("{prefix}{name}/"), start, length));
            } else {
                out.push((
                    format!("{prefix}{name}"),
                    u64::from(start) * 2048,
                    u64::from(length),
                ));
            }
        }
    }
    Ok(out)
}

fn collect_lvl_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_dir() {
            collect_lvl_files(&p, out)?;
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lvl"))
        {
            out.push(p);
        }
    }
    Ok(())
}

fn has_addon_component(rel: &Path) -> bool {
    rel.components().any(|c| {
        c.as_os_str()
            .to_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("addon"))
    })
}

pub fn input_files(path: &Path, only: Option<&BTreeSet<String>>) -> Result<Vec<(String, Vec<u8>)>> {
    if path.is_dir() {
        let mut candidates = Vec::new();
        collect_lvl_files(path, &mut candidates)?;
        candidates.sort();
        let mut roots = BTreeSet::new();
        for p in &candidates {
            let fname_ok = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("mission.lvl"));
            if !fname_ok {
                continue;
            }
            let Some(parent) = p.parent() else {
                continue;
            };
            let parent_ok = parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| {
                    n.eq_ignore_ascii_case("_lvl_pc")
                        || n.eq_ignore_ascii_case("_lvl_ps2")
                        || n.eq_ignore_ascii_case("_lvl_xbox")
                });
            if !parent_ok {
                continue;
            }
            if let Ok(rel) = p.strip_prefix(path) {
                if !has_addon_component(rel) {
                    roots.insert(parent.to_path_buf());
                }
            }
        }
        if roots.len() > 1 {
            bail!("multiple base LVL trees: choose one install/disc");
        }
        let root = roots
            .into_iter()
            .next()
            .unwrap_or_else(|| path.to_path_buf());
        let mut out = Vec::new();
        for p in candidates {
            let Ok(rel) = p.strip_prefix(&root) else {
                continue;
            };
            if has_addon_component(rel) {
                continue;
            }
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let name = canonical_path(&rel_posix);
            if only.is_none_or(|s| s.contains(&name)) {
                out.push((name, std::fs::read(&p)?));
            }
        }
        Ok(out)
    } else if path.is_file() {
        let mut entries = disc_entries(path)?;
        entries.sort();
        let mut f = File::open(path)?;
        let mut out = Vec::new();
        for (raw_name, offset, size) in entries {
            let lower = raw_name.to_ascii_lowercase();
            if lower.ends_with(".lvl") && !lower.split('/').any(|part| part == "addon") {
                let name = canonical_path(&raw_name);
                if only.is_none_or(|s| s.contains(&name)) {
                    out.push((name, read_at(&mut f, offset, size)?));
                }
            }
        }
        Ok(out)
    } else {
        bail!("input does not exist: {}", path.display());
    }
}

#[path = "census_compare.rs"]
mod census_compare;
#[path = "census_missions.rs"]
mod census_missions;
pub use census_compare::*;
pub use census_missions::{mission_facts, parse_lua_header};

pub fn scan_doc(path: &Path, include_geometry: bool) -> Result<CensusDoc> {
    let mut files_out = Vec::new();
    let mut entities_out = Vec::new();
    let mut missions_out = Vec::new();
    let mut skies_out = Vec::new();
    let mut content_out = Vec::new();
    let mut errors_out = Vec::new();

    let mut texture_formats: BTreeMap<String, i64> = BTreeMap::new();
    let mut lua_versions: BTreeSet<String> = BTreeSet::new();
    let mut geometry_files: BTreeSet<String> = BTreeSet::new();

    for (file, buf) in input_files(path, None)? {
        files_out.push(FileEntry {
            bytes: buf.len() as i64,
            name: file.clone(),
            sha256: geometry::fingerprint(&buf),
        });
        if buf.len() < 4 || &buf[..4] != b"ucfb" {
            errors_out.push(CensusError::NotUcfb {
                error: "not_ucfb".into(),
                file,
            });
            continue;
        }
        let mut ordinals: BTreeMap<(Vec<u32>, [u8; 4], String), i64> = BTreeMap::new();
        for res in walk_resources(&buf)? {
            let scope_i64: Vec<i64> = res.scope.iter().map(|&s| i64::from(s)).collect();
            if res.tag == *b"sky_" {
                let parsed = sky::parse(res.payload)?;
                let key = (res.scope.clone(), res.tag, parsed.name.clone());
                let ordinal = *ordinals.get(&key).unwrap_or(&0);
                ordinals.insert(key, ordinal + 1);
                skies_out.push(SkyRow {
                    file: file.clone(),
                    low_res_terrain: parsed.low_res_terrain,
                    name: parsed.name,
                    ordinal,
                    scope: scope_i64,
                    sky_info: parsed.sky_info,
                });
                continue;
            }
            if is_geometry_tag(&res.tag) {
                geometry_files.insert(file.clone());
            }
            if !is_content_tag(&res.tag) {
                continue;
            }
            let children = iter_chunks(res.payload)?;
            let mut fields: BTreeMap<[u8; 4], &[u8]> = BTreeMap::new();
            for &(t, p, _) in &children {
                fields.insert(t, p);
            }
            let raw_name = fields
                .get(b"TYPE")
                .or_else(|| fields.get(b"NAME"))
                .copied()
                .unwrap_or(&[]);
            let name = match resource_name(raw_name) {
                Ok(n) => n,
                Err(_) => {
                    if raw_name.len() == 4 {
                        let mut h = String::from("hash_");
                        for b in raw_name {
                            h.push_str(&format!("{b:02x}"));
                        }
                        h
                    } else {
                        "NM".into()
                    }
                }
            };
            let id_key = (res.scope.clone(), res.tag, name.clone());
            let ordinal = *ordinals.get(&id_key).unwrap_or(&0);
            ordinals.insert(id_key, ordinal + 1);
            let kind_str = std::str::from_utf8(&res.tag).unwrap().to_string();

            content_out.push(ContentRow {
                file: file.clone(),
                kind: kind_str.clone(),
                name: name.clone(),
                ordinal,
                scope: scope_i64.clone(),
            });

            if res.tag == *b"tex_" {
                let plat = if fields.contains_key(b"FMT_") {
                    "pc"
                } else if fields.contains_key(b"BODY")
                    && fields.get(b"INFO").is_some_and(|i| i.len() == 20)
                {
                    "xbox"
                } else {
                    "ps2"
                };
                *texture_formats.entry(plat.to_string()).or_insert(0) += 1;
            }
            if is_class_tag(&res.tag) {
                let mut props = Vec::new();
                for &(t, p, _) in &children {
                    if t == *b"PROP" {
                        if p.len() < 5 {
                            bail!("short entity PROP");
                        }
                        let key = u32::from_le_bytes(p[0..4].try_into().unwrap());
                        let value = match cstr(&p[4..]) {
                            Ok(s) => property_value_val(key, &s),
                            Err(_) => Value::Str("NM".into()),
                        };
                        props.push((i64::from(key), value));
                    }
                }
                let base_s = cstr(fields.get(b"BASE").copied().unwrap_or(&[]))?;
                entities_out.push(EntityRow {
                    base: safe_str(&base_s),
                    file: file.clone(),
                    kind: kind_str.clone(),
                    name: name.clone(),
                    ordinal,
                    properties: props,
                    scope: scope_i64.clone(),
                });
            }
            if res.tag == *b"scr_" && file == "mission.lvl" {
                let body = fields.get(b"BODY").copied().unwrap_or(&[]);
                if let Some(hdr) = parse_lua_header(body) {
                    if hdr.version == "4.0" || hdr.version == "5.0" {
                        lua_versions.insert(hdr.version);
                    }
                }
                let row = match fields.get(b"BODY").copied().map(mission_facts) {
                    Some(Ok((facts, unknown, version, declarations))) => {
                        lua_versions.insert(version);
                        MissionRow {
                            error: None,
                            facts: Value::Obj(facts.into_iter().collect()),
                            file: file.clone(),
                            kind: kind_str,
                            name,
                            ordinal,
                            scope: scope_i64,
                            static_calls: Some(declarations),
                            unresolved_arguments: Some(unknown),
                        }
                    }
                    Some(Err(_)) | None => MissionRow {
                        error: Some("ValueError".into()),
                        facts: Value::Str("NM".into()),
                        file: file.clone(),
                        kind: kind_str,
                        name,
                        ordinal,
                        scope: scope_i64,
                        static_calls: None,
                        unresolved_arguments: None,
                    },
                };
                missions_out.push(row);
            }
        }
    }

    if files_out.is_empty() {
        bail!("no ucfb LVLs found");
    }
    if lua_versions.len() != 1 || texture_formats.len() != 1 {
        bail!("unknown/mixed source: Lua={lua_versions:?}, textures={texture_formats:?}");
    }
    let game = if lua_versions.contains("4.0") {
        "bf1"
    } else {
        "bf2"
    };
    let platform = texture_formats.keys().next().unwrap().clone();

    let (animation_registry_sha256, geometry, unmeasured) = if include_geometry {
        let mut geom = GeometrySection::default();
        for (file, buf) in input_files(path, Some(&geometry_files))? {
            if buf.len() < 4 || &buf[..4] != b"ucfb" {
                continue;
            }
            type GeomOrdinalKey = (Vec<u32>, [u8; 4], String, Option<i64>);
            let mut ordinals: BTreeMap<GeomOrdinalKey, i64> = BTreeMap::new();
            for res in walk_resources(&buf)? {
                if !is_geometry_tag(&res.tag) {
                    continue;
                }
                let scope_i64: Vec<i64> = res.scope.iter().map(|&s| i64::from(s)).collect();
                let mut next_ord = |row_name: String, name_crc: Option<i64>| -> i64 {
                    let key = (res.scope.clone(), res.tag, row_name, name_crc);
                    let ord = *ordinals.get(&key).unwrap_or(&0);
                    ordinals.insert(key, ord + 1);
                    ord
                };
                match geometry::parse_resource(&res.tag, res.payload, game) {
                    Ok(Some(ParsedGeometry::Animations(rows))) => {
                        for mut r in rows {
                            let ord = next_ord(r.name.clone(), Some(r.name_crc));
                            r.file = Some(file.clone());
                            r.scope = Some(scope_i64.clone());
                            r.ordinal = Some(ord);
                            geom.animations.push(r);
                        }
                    }
                    Ok(Some(ParsedGeometry::Collision(rows))) => {
                        for mut r in rows {
                            let ord = next_ord(r.name.clone(), None);
                            r.file = Some(file.clone());
                            r.scope = Some(scope_i64.clone());
                            r.ordinal = Some(ord);
                            geom.collision.push(r);
                        }
                    }
                    Ok(Some(ParsedGeometry::Primitives(rows))) => {
                        for mut r in rows {
                            let ord = next_ord(r.name.clone(), None);
                            r.file = Some(file.clone());
                            r.scope = Some(scope_i64.clone());
                            r.ordinal = Some(ord);
                            geom.primitives.push(r);
                        }
                    }
                    Ok(Some(ParsedGeometry::Routes(rows))) => {
                        for mut r in rows {
                            let ord = next_ord(r.name.clone(), None);
                            r.file = Some(file.clone());
                            r.scope = Some(scope_i64.clone());
                            r.ordinal = Some(ord);
                            geom.routes.push(r);
                        }
                    }
                    Ok(Some(ParsedGeometry::Terrain(rows))) => {
                        for mut r in rows {
                            let ord = next_ord(r.name.clone(), None);
                            r.file = Some(file.clone());
                            r.scope = Some(scope_i64.clone());
                            r.ordinal = Some(ord);
                            geom.terrain.push(r);
                        }
                    }
                    Ok(Some(ParsedGeometry::World(rows))) => {
                        for mut r in rows {
                            let ord = next_ord(r.name.clone(), None);
                            r.file = Some(file.clone());
                            r.scope = Some(scope_i64.clone());
                            r.ordinal = Some(ord);
                            geom.world.push(r);
                        }
                    }
                    Ok(None) => {}
                    Err(exc) => {
                        errors_out.push(CensusError::Geometry {
                            error: exc.to_string(),
                            file: file.clone(),
                            offset: res.offset as i64,
                            scope: scope_i64,
                            tag: std::str::from_utf8(&res.tag).unwrap().to_string(),
                        });
                    }
                }
            }
        }
        (
            Some(geometry::animation_registry_digest()),
            Some(geom),
            vec![
                "mission_dynamic_execution".into(),
                "world_animation_chunks".into(),
                "animation_full_pose".into(),
                "sanm_blends".into(),
                "animation_unresolved_names".into(),
            ],
        )
    } else {
        (
            None,
            None,
            vec![
                "mission_dynamic_execution".into(),
                "geometry".into(),
                "animation_root_motion".into(),
            ],
        )
    };

    Ok(CensusDoc {
        animation_registry_sha256,
        content: content_out,
        entities: entities_out,
        errors: errors_out,
        files: files_out,
        geometry,
        missions: missions_out,
        schema: 1,
        skies: Some(skies_out),
        source: SourceInfo {
            game: game.into(),
            platform: Some(platform),
            texture_format_counts: Some(texture_formats),
        },
        unmeasured,
    })
}

pub fn run(mut args: Vec<String>) -> Result<i32> {
    if args.is_empty() {
        return usage("expected subcommand: scan or compare");
    }
    let sub = args.remove(0);
    let mut a = Args::new(args);
    let out_path = match a.value("--out")? {
        Some(v) => PathBuf::from(v),
        None => return usage("--out is required"),
    };
    let text = match sub.as_str() {
        "scan" => {
            let no_geom = a.flag("--no-geometry");
            let pos = a.positional(1, "INPUT")?;
            let doc = scan_doc(Path::new(&pos[0]), !no_geom)?;
            format!("{}\n", json::to_string(&doc, Style::indent(2).sorted())?)
        }
        "compare" => {
            let pos = a.positional(2, "LEFT RIGHT")?;
            let l_txt =
                std::fs::read_to_string(&pos[0]).with_context(|| format!("reading {}", pos[0]))?;
            let r_txt =
                std::fs::read_to_string(&pos[1]).with_context(|| format!("reading {}", pos[1]))?;
            let left: CensusDoc = json::from_str(&l_txt)?;
            let right: CensusDoc = json::from_str(&r_txt)?;
            let doc = compare_docs(&left, &right)?;
            format!("{}\n", json::to_string(&doc, Style::indent(2).sorted())?)
        }
        _ => {
            return usage(format!(
                "unknown census subcommand {sub} (expected scan or compare)"
            ))
        }
    };
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&out_path, text.as_bytes())?;
    Ok(0)
}

#[cfg(test)]
#[path = "census_tests.rs"]
mod tests;
