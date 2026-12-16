//! Generate absolute PS2 gameplay corrections for a fingerprinted donor
//! (ported from scripts/gameplay_corrections.py).
//!
//!     cargo xtask gameplay corrections REF DONOR --out TABLE.json --programs-out PROG.json
//!         [--reference-census C.json] [--donor-census C.json] [--report R.json]

pub use super::corrections_terrain::ResLoc;
use super::corrections_terrain::{
    exact, terrain_record, water_mask_record, TerrainRecord, TerrainSummary, WaterMaskRecord,
};
use super::programs::{
    self, digest, BankProgram, CollisionProgram, RouteProgram, SkeletonProgram,
};
use super::table::{self, ConvertedMission};
use crate::json::num::round_sigfigs;
use crate::json::{self, Style, Value};
use crate::util::{usage, Args};
use crate::version::census;
use crate::version::geometry::{self, AnimRoot};
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SCHEMA: i64 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ConfigArg {
    Str(String),
    Float(f64),
}

impl ConfigArg {
    fn as_str(&self) -> Option<&str> {
        match self {
            ConfigArg::Str(s) => Some(s.as_str()),
            ConfigArg::Float(_) => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            ConfigArg::Float(f) => Some(*f),
            ConfigArg::Str(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfigNode {
    pub hash: i64,
    pub arguments: Vec<ConfigArg>,
    pub children: Vec<ConfigNode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassRecord {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub kind: String,
    pub base: String,
    pub properties: Vec<(i64, Value)>,
    pub preserve_hashes: Vec<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrimitiveEntry {
    pub name: String,
    pub model: String,
    pub parent: String,
    pub mask_own: i64,
    pub transform: Vec<f64>,
    pub kind: i64,
    pub dimensions: Vec<f64>,
    pub mask: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrimitiveGroup {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub records: Vec<PrimitiveEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldEntry {
    pub kind: String,
    pub name: String,
    pub class: String,
    pub transform: Vec<f64>,
    pub properties: Vec<(i64, Value)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<i64>,
    pub ordinal: i64,
    pub preserve_hashes: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserve_name_from: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_setting: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldRecord {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub terrain_name: String,
    pub sky_name: String,
    pub records: Vec<WorldEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldPatch {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub terrain_name: String,
    pub sky_name: String,
    pub patch_records: bool,
    pub records: Vec<WorldEntry>,
    pub record_order: Vec<(String, i64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelBoundsRecord {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub sphere: Option<Vec<f64>>,
    pub vis_box: [Vec<f64>; 2],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkyRecord {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub nodes: Vec<ConfigNode>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResourceRef {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub kind: String,
    pub program: i64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollisionRef {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub program: i64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemovedRef {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub kind: String,
}

enum FileSection {
    Classes(Vec<ClassRecord>),
    World(Vec<WorldPatch>),
    Primitives(Vec<PrimitiveGroup>),
    Models(Vec<ModelBoundsRecord>),
    Sky(Vec<SkyRecord>),
    RemoveWater(Vec<ResLoc>),
    Terrain(Vec<TerrainRecord>),
    WaterMask(WaterMaskRecord),
    Resources(Vec<ResourceRef>),
    Collision(Vec<CollisionRef>),
    RemoveClasses(Vec<RemovedRef>),
    RemoveCollision(Vec<RemovedRef>),
    RemovePrimitives(Vec<RemovedRef>),
    RemoveResources(Vec<RemovedRef>),
    Missions(Vec<ConvertedMission>),
}

struct FileCorrectionRow {
    file: String,
    sha256: String,
    sections: Vec<FileSection>,
}

macro_rules! push_section {
    ($fn_name:ident, $variant:ident, $ty:ty) => {
        fn $fn_name(&mut self, item: $ty) {
            if let Some(FileSection::$variant(v)) = self
                .sections
                .iter_mut()
                .find(|s| matches!(s, FileSection::$variant(_)))
            {
                v.push(item);
            } else {
                self.sections.push(FileSection::$variant(vec![item]));
            }
        }
    };
}

impl FileCorrectionRow {
    fn new(file: String, sha256: String) -> Self {
        Self {
            file,
            sha256,
            sections: Vec::new(),
        }
    }

    push_section!(push_class, Classes, ClassRecord);
    push_section!(push_world, World, WorldPatch);
    push_section!(push_primitive, Primitives, PrimitiveGroup);
    push_section!(push_model, Models, ModelBoundsRecord);
    push_section!(push_sky, Sky, SkyRecord);
    push_section!(push_remove_water, RemoveWater, ResLoc);
    push_section!(push_terrain, Terrain, TerrainRecord);
    push_section!(push_resource, Resources, ResourceRef);
    push_section!(push_collision, Collision, CollisionRef);
    push_section!(push_remove_class, RemoveClasses, RemovedRef);
    push_section!(push_remove_collision, RemoveCollision, RemovedRef);
    push_section!(push_remove_primitive, RemovePrimitives, RemovedRef);
    push_section!(push_remove_resource, RemoveResources, RemovedRef);

    fn push_removed(&mut self, cat: &str, item: RemovedRef) {
        match cat {
            "remove_classes" => self.push_remove_class(item),
            "remove_collision" => self.push_remove_collision(item),
            "remove_primitives" => self.push_remove_primitive(item),
            "remove_resources" => self.push_remove_resource(item),
            _ => unreachable!("unexpected removal category"),
        }
    }
}

impl Serialize for FileCorrectionRow {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = s.serialize_map(Some(2 + self.sections.len()))?;
        map.serialize_entry("file", &self.file)?;
        map.serialize_entry("sha256", &self.sha256)?;
        for sec in &self.sections {
            match sec {
                FileSection::Classes(v) => map.serialize_entry("classes", v)?,
                FileSection::World(v) => map.serialize_entry("world", v)?,
                FileSection::Primitives(v) => map.serialize_entry("primitives", v)?,
                FileSection::Models(v) => map.serialize_entry("models", v)?,
                FileSection::Sky(v) => map.serialize_entry("sky", v)?,
                FileSection::RemoveWater(v) => map.serialize_entry("remove_water", v)?,
                FileSection::Terrain(v) => map.serialize_entry("terrain", v)?,
                FileSection::WaterMask(v) => map.serialize_entry("water_mask", v)?,
                FileSection::Resources(v) => map.serialize_entry("resources", v)?,
                FileSection::Collision(v) => map.serialize_entry("collision", v)?,
                FileSection::RemoveClasses(v) => map.serialize_entry("remove_classes", v)?,
                FileSection::RemoveCollision(v) => map.serialize_entry("remove_collision", v)?,
                FileSection::RemovePrimitives(v) => map.serialize_entry("remove_primitives", v)?,
                FileSection::RemoveResources(v) => map.serialize_entry("remove_resources", v)?,
                FileSection::Missions(v) => map.serialize_entry("missions", v)?,
            }
        }
        map.end()
    }
}

#[derive(Serialize)]
struct CorrectionsDoc {
    schema: i64,
    reference: String,
    game: String,
    platform: String,
    presentation_hashes: Vec<i64>,
    files: Vec<FileCorrectionRow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgramsDoc {
    pub schema: i64,
    pub reference: String,
    pub game: String,
    pub platform: String,
    pub collision: Vec<CollisionProgram>,
    pub skeleton: Vec<SkeletonProgram>,
    pub route: Vec<RouteProgram>,
    pub bank: Vec<BankProgram>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProgramCounts {
    pub collision: i64,
    pub skeleton: i64,
    pub route: i64,
    pub bank: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CorrectionsReport {
    pub game: String,
    pub platform: String,
    #[serde(with = "json::ordered_map")]
    pub maps: Vec<(String, TerrainSummary)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission_facts_added: Option<i64>,
    pub table_bytes: i64,
    pub table_sha256: String,
    pub program_bytes: i64,
    pub program_sha256: String,
    pub programs: ProgramCounts,
    pub program_bytes_by_kind: ProgramCounts,
    pub instructions: BTreeMap<String, i64>,
}

fn region_setting_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^shadow[0-9]* ?[a-z0-9 =,.]*$").unwrap())
}

fn world_name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_./\\:;<>+@*?=|() -]*$").unwrap())
}

fn long_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^_./\\:;<>+@*?=|() -]{32,}").unwrap())
}

fn known_property_tokens(key: u32, raw: &str) -> Option<Value> {
    if key == 0xC130_68B6 && raw == "turret_whir_end defer" {
        Some(Value::Arr(vec![
            Value::Str("turret_whir_end".into()),
            Value::Str("defer".into()),
        ]))
    } else {
        None
    }
}

/// Nine decimal digits preserve a decoded f32 exactly without f64 padding.
pub fn compact_numbers(value: &Value) -> Value {
    match value {
        Value::Obj(entries) => Value::Obj(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), compact_numbers(v)))
                .collect(),
        ),
        Value::Arr(items) => Value::Arr(items.iter().map(compact_numbers).collect()),
        Value::Float(f) if f.is_finite() => {
            let as_f32 = *f as f32;
            if as_f32.is_finite() && f64::from(as_f32) == *f {
                let shorter = round_sigfigs(*f, 9);
                let shorter_f32 = shorter as f32;
                if shorter_f32.is_finite() && f64::from(shorter_f32) == *f {
                    return Value::Float(shorter);
                }
            }
            Value::Float(*f)
        }
        other => other.clone(),
    }
}

pub fn encoded<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    let raw = json::to_string(value, Style::compact())?;
    let val = Value::parse(&raw)?;
    let mut s = json::to_string(&compact_numbers(&val), Style::compact())?;
    s.push('\n');
    Ok(s.into_bytes())
}

/// Equal down to the sign of a zero: -0.0 == 0.0 in Python, and the sim's first tick can tell them apart.
pub fn same<T: Serialize>(a: &T, b: &T) -> Result<bool> {
    Ok(encoded(a)? == encoded(b)?)
}

pub fn props(payload: &[u8]) -> Result<Vec<(i64, Value)>> {
    let pres = table::presentation_hashes();
    let mut out = Vec::new();
    for (tag, value) in geometry::chunks(payload, false)? {
        if &tag != b"PROP" {
            continue;
        }
        if value.len() < 5 {
            bail!("truncated PROP");
        }
        let key = u32::from_le_bytes(value[0..4].try_into().unwrap());
        if pres.contains(&key) {
            continue;
        }
        let raw = census::cstr(&value[4..])?;
        let parsed = known_property_tokens(key, &raw)
            .unwrap_or_else(|| census::property_value_val(key, &raw));
        if parsed.as_str() == Some("NM") {
            continue;
        }
        let stored = if matches!(parsed, Value::Arr(_)) {
            parsed
        } else {
            Value::Str(raw)
        };
        out.push((i64::from(key), stored));
    }
    Ok(out)
}

pub fn preserve_hashes(payload: &[u8]) -> Result<Vec<i64>> {
    let pres = table::presentation_hashes();
    let mut set = BTreeSet::new();
    for (tag, value) in geometry::chunks(payload, false)? {
        if &tag != b"PROP" || value.len() < 5 {
            continue;
        }
        let key = u32::from_le_bytes(value[0..4].try_into().unwrap());
        if pres.contains(&key) {
            continue;
        }
        let raw = census::cstr(&value[4..])?;
        if known_property_tokens(key, &raw).is_some() {
            continue;
        }
        if census::property_value_val(key, &raw).as_str() == Some("NM") {
            set.insert(key);
        }
    }
    Ok(set.into_iter().map(i64::from).collect())
}

pub fn config_nodes(payload: &[u8]) -> Result<Vec<ConfigNode>> {
    let mut out: Vec<ConfigNode> = Vec::new();
    for (tag, value) in geometry::chunks(payload, false)? {
        if &tag == b"DATA" {
            if value.len() < 9 {
                bail!("short config DATA");
            }
            let key = u32::from_le_bytes(value[0..4].try_into().unwrap());
            let count = value[4] as usize;
            let end = 5 + count * 4;
            if end + 4 > value.len() {
                bail!("short config arguments");
            }
            let size = u32::from_le_bytes(value[end..end + 4].try_into().unwrap()) as usize;
            if end + 4 + size > value.len() {
                bail!("short config string blob");
            }
            let blob = &value[end + 4..end + 4 + size];
            let mut args = Vec::with_capacity(count);
            for i in 0..count {
                let word = u32::from_le_bytes(value[5 + i * 4..9 + i * 4].try_into().unwrap());
                let offset = i64::from(word) - (count as i64) * 4;
                if offset >= 0 && (offset as usize) < blob.len() {
                    let raw = census::cstr(&blob[offset as usize..])?;
                    table::validate_name(&raw, true)?;
                    args.push(ConfigArg::Str(raw));
                } else {
                    let number = f32::from_bits(word);
                    if !number.is_finite() {
                        bail!("nonfinite config argument");
                    }
                    args.push(ConfigArg::Float(f64::from(number)));
                }
            }
            out.push(ConfigNode {
                hash: i64::from(key),
                arguments: args,
                children: Vec::new(),
            });
        } else if &tag == b"SCOP" {
            let Some(last) = out.last_mut() else {
                bail!("config scope without DATA");
            };
            last.children = config_nodes(value)?;
        }
    }
    Ok(out)
}

type ResIdentity = (Vec<u32>, [u8; 4], String, usize);
type ResItem<'a> = (ResLoc, [u8; 4], &'a [u8]);

fn is_tracked_tag(tag: &[u8; 4]) -> bool {
    census::is_class_tag(tag)
        || matches!(
            tag,
            b"wrld"
                | b"prim"
                | b"tern"
                | b"sky_"
                | b"coll"
                | b"PATH"
                | b"path"
                | b"plan"
                | b"plnp"
                | b"skel"
                | b"modl"
                | b"zaa_"
        )
}

fn resources(buf: &[u8]) -> Result<Vec<ResItem<'_>>> {
    let mut out = Vec::new();
    if !buf.starts_with(b"ucfb") {
        return Ok(out);
    }
    let mut counts: HashMap<(Vec<u32>, [u8; 4], String), usize> = HashMap::new();
    for res in census::walk_resources(buf)? {
        if !is_tracked_tag(&res.tag) {
            continue;
        }
        let raw = if &res.tag == b"plnp" {
            b"\0".as_slice()
        } else if matches!(&res.tag, b"prim" | b"skel") {
            geometry::child(res.payload, b"INFO")?.unwrap_or(b"\0")
        } else {
            match geometry::child(res.payload, b"NAME")? {
                Some(n) => n,
                None => geometry::child(res.payload, b"TYPE")?.unwrap_or(b"\0"),
            }
        };
        let title = match census::resource_name(raw) {
            Ok(t) => t,
            Err(_) => {
                if raw.len() == 4 {
                    format!(
                        "hash_{:02x}{:02x}{:02x}{:02x}",
                        raw[0], raw[1], raw[2], raw[3]
                    )
                } else {
                    String::new()
                }
            }
        };
        let key = (res.scope.clone(), res.tag, title.to_ascii_lowercase());
        let ordinal = *counts.get(&key).unwrap_or(&0);
        counts.insert(key, ordinal + 1);
        out.push((
            ResLoc {
                scope: res.scope,
                name: title,
                ordinal,
            },
            res.tag,
            res.payload,
        ));
    }
    Ok(out)
}

fn res_identity(item: &ResItem<'_>) -> ResIdentity {
    (
        item.0.scope.clone(),
        item.1,
        item.0.name.to_ascii_lowercase(),
        item.0.ordinal,
    )
}

fn boundaries(res_list: &[ResItem<'_>], game: &str) -> Result<Vec<Vec<(f64, f64)>>> {
    let h_path = i64::from(fnv1a_lowercase("Path"));
    let h_nodes = i64::from(fnv1a_lowercase("Nodes"));
    let h_pos = i64::from(fnv1a_lowercase("position"));
    let mut polygons = Vec::new();
    for (_, tag, payload) in res_list {
        let records: Vec<&[u8]> = if tag == b"PATH" {
            geometry::chunks(payload, false)?
                .into_iter()
                .filter_map(|(t, p)| (&t == b"path").then_some(p))
                .collect()
        } else if tag == b"path" {
            vec![*payload]
        } else {
            continue;
        };
        for record in records {
            let raw_name = geometry::child(record, b"NAME")?;
            let has_data = geometry::child(record, b"DATA")?.is_some();
            if raw_name.is_some() && !has_data {
                if !geometry::name(raw_name)?.starts_with("boundary") {
                    continue;
                }
                let points = geometry::child(record, b"PNTS")?.unwrap_or(b"");
                if !points.len().is_multiple_of(28) {
                    bail!("boundary PNTS size");
                }
                let mut poly = Vec::with_capacity(points.len() / 28);
                for i in (0..points.len()).step_by(28) {
                    let x = f64::from(f32::from_le_bytes(points[i..i + 4].try_into().unwrap()));
                    let z = f64::from(f32::from_le_bytes(
                        points[i + 8..i + 12].try_into().unwrap(),
                    ));
                    poly.push((x, z));
                }
                if poly.len() >= 3 {
                    polygons.push(poly);
                }
            } else {
                for node in config_nodes(record)? {
                    if node.hash != h_path {
                        continue;
                    }
                    let Some(first) = node.arguments.first().and_then(ConfigArg::as_str) else {
                        continue;
                    };
                    if !first.to_ascii_lowercase().starts_with("boundary") {
                        continue;
                    }
                    let mut poly = Vec::new();
                    for group in &node.children {
                        if group.hash != h_nodes {
                            continue;
                        }
                        for point in &group.children {
                            for field in &point.children {
                                if field.hash == h_pos {
                                    let x = field.arguments[0].as_f64().unwrap();
                                    let z = field.arguments[2].as_f64().unwrap();
                                    poly.push((x, if game == "bf2" { -z } else { z }));
                                }
                            }
                        }
                    }
                    if poly.len() >= 3 {
                        polygons.push(poly);
                    }
                }
            }
        }
    }
    Ok(polygons)
}

fn class_record(loc: &ResLoc, tag: &[u8; 4], payload: &[u8]) -> Result<ClassRecord> {
    Ok(ClassRecord {
        scope: loc.scope.clone(),
        name: loc.name.clone(),
        ordinal: loc.ordinal as i64,
        kind: std::str::from_utf8(tag)?.to_owned(),
        base: census::cstr(geometry::child(payload, b"BASE")?.unwrap_or(b"\0"))?,
        properties: props(payload)?,
        preserve_hashes: preserve_hashes(payload)?,
    })
}

fn primitive_records(payload: &[u8]) -> Result<Vec<PrimitiveEntry>> {
    let base_rows = geometry::parse_primitives(payload)?;
    let model = census::cstr(geometry::child(payload, b"INFO")?.unwrap_or(b"\0"))?;
    let mut rows: Vec<PrimitiveEntry> = base_rows
        .into_iter()
        .map(|r| PrimitiveEntry {
            name: r.name,
            model: r.model,
            parent: r.parent,
            mask_own: r.mask_own,
            transform: r.transform,
            kind: r.kind,
            dimensions: r.dimensions,
            mask: r.mask,
        })
        .collect();
    let mut index: isize = -1;
    for (tag, raw) in geometry::chunks(payload, false)? {
        if &tag == b"NAME" {
            index += 1;
            let row = &mut rows[index as usize];
            row.name = census::cstr(raw)?;
            row.model = model.clone();
        } else if &tag == b"PRNT" && index >= 0 {
            rows[index as usize].parent = census::cstr(raw)?;
        } else if &tag == b"XFRM" && index >= 0 {
            rows[index as usize].transform = exact(raw);
        } else if &tag == b"DATA" && index >= 0 {
            rows[index as usize].dimensions = exact(&raw[4..]);
        }
    }
    Ok(rows)
}

fn world_record(loc: &ResLoc, payload: &[u8]) -> Result<WorldRecord> {
    let base_rows = geometry::parse_world(payload)?;
    let raw_rows: Vec<&[u8]> = geometry::chunks(payload, false)?
        .into_iter()
        .filter_map(|(t, p)| matches!(&t, b"inst" | b"regn" | b"Hint" | b"BARR").then_some(p))
        .collect();
    let mut counts: HashMap<(String, String), i64> = HashMap::new();
    let mut rows = Vec::with_capacity(base_rows.len());
    for (row_data, raw) in base_rows.into_iter().zip(raw_rows) {
        let info = geometry::child(raw, b"INFO")?.unwrap_or(b"");
        let name = census::cstr(geometry::child(info, b"NAME")?.unwrap_or(b"\0"))?;
        let class = census::cstr(geometry::child(info, b"TYPE")?.unwrap_or(b"\0"))?;
        let key = (row_data.kind.clone(), name.clone());
        let ordinal = *counts.get(&key).unwrap_or(&0);
        counts.insert(key, ordinal + 1);
        let xfrm = geometry::child(info, b"XFRM")?
            .ok_or_else(|| anyhow::anyhow!("missing world record XFRM"))?;
        let size = geometry::child(info, b"SIZE")?.map(|size_raw| {
            let mut sz = exact(size_raw);
            sz.truncate(3);
            sz
        });
        rows.push(WorldEntry {
            kind: row_data.kind,
            name,
            class,
            transform: exact(xfrm),
            properties: props(raw)?,
            size,
            flags: row_data.flags,
            ordinal,
            preserve_hashes: preserve_hashes(raw)?,
            preserve_name_from: None,
            region_setting: None,
        });
    }
    Ok(WorldRecord {
        scope: loc.scope.clone(),
        name: loc.name.clone(),
        ordinal: loc.ordinal as i64,
        terrain_name: census::cstr(geometry::child(payload, b"TNAM")?.unwrap_or(b"\0"))?,
        sky_name: census::cstr(geometry::child(payload, b"SNAM")?.unwrap_or(b"\0"))?,
        records: rows,
    })
}

pub fn world_difference(
    target: &WorldRecord,
    existing: Option<&WorldRecord>,
) -> Result<Option<WorldPatch>> {
    let row_key = |r: &WorldEntry| -> (String, String, i64) {
        (r.kind.clone(), r.name.clone(), r.ordinal)
    };
    let existing_records: &[WorldEntry] = existing.map_or(&[], |e| e.records.as_slice());
    let mut before: HashMap<(String, String, i64), &WorldEntry> = HashMap::new();
    let mut donor_indexes: HashMap<(String, String, i64), usize> = HashMap::new();
    for (idx, row) in existing_records.iter().enumerate() {
        let k = row_key(row);
        before.insert(k.clone(), row);
        donor_indexes.insert(k, idx);
    }

    let mut records: Vec<WorldEntry> = Vec::new();
    let mut order: Vec<(String, i64)> = Vec::new();
    let mut identity_order = true;

    for (pos, row) in target.records.iter().enumerate() {
        let k = row_key(row);
        if let Some(&prev) = before.get(&k) {
            if same(row, prev)? {
                let di = donor_indexes[&k];
                if di != pos {
                    identity_order = false;
                }
                order.push(("donor".into(), di as i64));
                continue;
            }
        }
        identity_order = false;
        order.push(("target".into(), records.len() as i64));
        let mut patched = row.clone();
        let title = row.name.clone();
        if title.len() > 200
            || !world_name_re().is_match(&title)
            || title.split_whitespace().count() > 4
            || long_token_re().is_match(&title)
        {
            patched.name.clear();
            if let Some(&di) = donor_indexes.get(&k) {
                patched.preserve_name_from = Some(di as i64);
            } else if region_setting_re().is_match(&title) {
                patched.region_setting = Some(title);
            } else {
                bail!("unsupported new world name cannot pass public scrub");
            }
        }
        records.push(patched);
    }

    let same_meta = existing.is_none_or(|ex| {
        target.terrain_name == ex.terrain_name && target.sky_name == ex.sky_name
    });
    if records.is_empty() && identity_order && order.len() == existing_records.len() && same_meta {
        return Ok(None);
    }

    Ok(Some(WorldPatch {
        scope: target.scope.clone(),
        name: target.name.clone(),
        ordinal: target.ordinal,
        terrain_name: target.terrain_name.clone(),
        sky_name: target.sky_name.clone(),
        patch_records: true,
        records,
        record_order: order,
    }))
}

pub type RootMotionRow = (i64, usize, i64, Vec<AnimRoot>);

pub fn root_motion_signature(payload: &[u8], game: &str) -> Result<Vec<RootMotionRow>> {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    let mut rows = Vec::new();
    for clip in geometry::parse_animations(payload, game)? {
        let crc = clip.name_crc;
        let ordinal = *counts.get(&crc).unwrap_or(&0);
        counts.insert(crc, ordinal + 1);
        if !clip.roots.is_empty() {
            rows.push((crc, ordinal, clip.frames, clip.roots));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Ok(rows)
}

pub fn model_bounds(loc: &ResLoc, payload: &[u8]) -> Result<ModelBoundsRecord> {
    let Some(info) = geometry::child(payload, b"INFO")? else {
        bail!("short model INFO");
    };
    if info.len() < 68 {
        bail!("short model INFO");
    }
    let base = if info.len() >= 72 { 16 } else { 12 };
    let sphere = geometry::child(payload, b"SPHR")?
        .filter(|s| s.len() >= 16)
        .map(|s| exact(&s[..16]));
    Ok(ModelBoundsRecord {
        scope: loc.scope.clone(),
        name: loc.name.clone(),
        ordinal: loc.ordinal as i64,
        sphere,
        vis_box: [
            exact(&info[base + 24..base + 36]),
            exact(&info[base + 36..base + 48]),
        ],
    })
}

#[path = "corrections_missions.rs"]
mod missions;
use missions::mission_differences;

struct ProgramBook {
    game: String,
    collision: Vec<CollisionProgram>,
    skeleton: Vec<SkeletonProgram>,
    route: Vec<RouteProgram>,
    bank: Vec<BankProgram>,
    seen: HashMap<(String, String), usize>,
    stats: BTreeMap<String, i64>,
}

impl ProgramBook {
    fn new(game: String) -> Self {
        Self {
            game,
            collision: Vec::new(),
            skeleton: Vec::new(),
            route: Vec::new(),
            bank: Vec::new(),
            seen: HashMap::new(),
            stats: BTreeMap::new(),
        }
    }

    fn insert_dedup<T: Serialize>(
        seen: &mut HashMap<(String, String), usize>,
        kind: &str,
        list: &mut Vec<T>,
        program: T,
    ) -> Result<usize> {
        let sorted_key = Value::parse(&json::to_string(&program, Style::compact())?)?
            .text(Style::line().sorted())?;
        let key = (kind.to_owned(), sorted_key);
        if let Some(&idx) = seen.get(&key) {
            return Ok(idx);
        }
        let idx = list.len();
        list.push(program);
        seen.insert(key, idx);
        Ok(idx)
    }

    fn resource(
        &mut self,
        kind: &str,
        payload: &[u8],
        donor: Option<&[u8]>,
    ) -> Result<(usize, String)> {
        let tag: [u8; 4] = kind.as_bytes().try_into()?;
        let whole = programs::chunk(&tag, payload);
        match kind {
            "coll" => {
                let (program, built) = programs::collision(payload, donor, &mut self.stats)?;
                let idx =
                    Self::insert_dedup(&mut self.seen, "collision", &mut self.collision, program)?;
                Ok((idx, digest(&built)))
            }
            "skel" => {
                let (program, built) = programs::skeleton(payload, donor, &mut self.stats)?;
                if built != whole {
                    bail!("skeleton program does not reproduce the reference");
                }
                let idx =
                    Self::insert_dedup(&mut self.seen, "skeleton", &mut self.skeleton, program)?;
                Ok((idx, digest(&built)))
            }
            "zaa_" => {
                let (program, built) = programs::bank(payload, donor, &mut self.stats)?;
                let body_len = u32::from_le_bytes(built[4..8].try_into().unwrap()) as usize;
                let body = &built[8..8 + body_len];
                if root_motion_signature(body, &self.game)?
                    != root_motion_signature(payload, &self.game)?
                {
                    bail!("bank program does not reproduce the reference's root motion");
                }
                let idx = Self::insert_dedup(&mut self.seen, "bank", &mut self.bank, program)?;
                Ok((idx, digest(&built)))
            }
            _ => {
                let prog = programs::route(payload, donor, &mut self.stats)?;
                let idx = Self::insert_dedup(&mut self.seen, "route", &mut self.route, prog)?;
                Ok((idx, digest(&whole)))
            }
        }
    }
}

fn collect_donor_lvl_paths(
    dir: &Path,
    root: &Path,
    out: &mut HashMap<String, PathBuf>,
) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_donor_lvl_paths(&path, root, out)?;
        } else if path.is_file()
            && path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lvl"))
        {
            let rel = path.strip_prefix(root)?;
            if rel.components().any(|c| {
                c.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("addon")
            }) {
                continue;
            }
            let norm = census::canonical_path(&rel.to_string_lossy().replace('\\', "/"));
            out.insert(norm, path);
        }
    }
    Ok(())
}

fn scan_to_value(root: &Path) -> Result<Value> {
    let doc = census::scan_doc(root, false)?;
    Value::parse(&json::to_string(&doc, Style::compact().sorted())?)
}

pub fn generate(
    reference_root: &Path,
    donor_root: &Path,
    out: &Path,
    program_out: &Path,
    reference_census: Option<Value>,
    donor_census: Option<Value>,
) -> Result<CorrectionsReport> {
    let reference = match reference_census {
        Some(c) => c,
        None => scan_to_value(reference_root)?,
    };
    let donor = match donor_census {
        Some(c) => c,
        None => scan_to_value(donor_root)?,
    };
    let ref_src = reference
        .get("source")
        .ok_or_else(|| anyhow::anyhow!("missing reference source"))?;
    let donor_src = donor
        .get("source")
        .ok_or_else(|| anyhow::anyhow!("missing donor source"))?;
    let game = ref_src
        .get("game")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing game"))?
        .to_owned();
    let platform = donor_src
        .get("platform")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing platform"))?
        .to_owned();
    if ref_src.get("platform").and_then(Value::as_str) != Some("ps2")
        || donor_src.get("game").and_then(Value::as_str) != Some(game.as_str())
        || !matches!(platform.as_str(), "pc" | "xbox")
    {
        bail!("need a PS2 reference and a same-game PC/Xbox donor");
    }

    let ref_files: HashMap<String, String> = reference
        .get("files")
        .and_then(Value::as_arr)
        .unwrap_or(&[])
        .iter()
        .map(|r| {
            (
                r.get("name").unwrap().as_str().unwrap().to_owned(),
                r.get("sha256").unwrap().as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let mut donor_files_vec: Vec<(String, String)> = donor
        .get("files")
        .and_then(Value::as_arr)
        .unwrap_or(&[])
        .iter()
        .map(|r| {
            (
                r.get("name").unwrap().as_str().unwrap().to_owned(),
                r.get("sha256").unwrap().as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let donor_files: HashMap<String, String> = donor_files_vec.iter().cloned().collect();

    for p in [out, program_out] {
        if std::fs::symlink_metadata(p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            bail!("output may not be a symlink");
        }
    }

    let mut book = ProgramBook::new(game.clone());
    let mut files: Vec<FileCorrectionRow> = Vec::new();
    let mut report_maps: Vec<(String, TerrainSummary)> = Vec::new();

    let mut donor_paths: HashMap<String, PathBuf> = HashMap::new();
    if donor_root.is_dir() {
        collect_donor_lvl_paths(donor_root, donor_root, &mut donor_paths)?;
    }

    let donor_name_set: BTreeSet<String> = donor_files.keys().cloned().collect();
    for (file, raw_reference) in census::input_files(reference_root, Some(&donor_name_set))? {
        let donor_sha = donor_files[&file].clone();
        let mut row = FileCorrectionRow::new(file.clone(), donor_sha.clone());
        let raw_donor = if let Some(dp) = donor_paths.get(&file) {
            std::fs::read(dp)?
        } else {
            let one = BTreeSet::from([file.clone()]);
            census::input_files(donor_root, Some(&one))?
                .into_iter()
                .find(|(n, _)| n == &file)
                .map(|(_, b)| b)
                .ok_or_else(|| anyhow::anyhow!("missing donor file {file}"))?
        };
        if digest(&raw_donor) != donor_sha || digest(&raw_reference) != ref_files[&file] {
            bail!("census fingerprint changed for {file}");
        }
        let ar = resources(&raw_reference)?;
        let br = resources(&raw_donor)?;
        let bi: HashMap<ResIdentity, usize> = br
            .iter()
            .enumerate()
            .map(|(i, r)| (res_identity(r), i))
            .collect();
        let ai: HashMap<ResIdentity, usize> = ar
            .iter()
            .enumerate()
            .map(|(i, r)| (res_identity(r), i))
            .collect();
        let polygon = boundaries(&ar, &game)?;

        for item in &ar {
            let (loc, tag, payload) = item;
            let key = res_identity(item);
            let other = bi.get(&key).map(|&idx| &br[idx]);
            if census::is_class_tag(tag) {
                let target = class_record(loc, tag, payload)?;
                let existing = match other {
                    Some((ol, _, op)) => Some(class_record(ol, tag, op)?),
                    None => None,
                };
                if existing.as_ref() != Some(&target) {
                    row.push_class(target);
                }
            } else if tag == b"wrld" {
                let target = world_record(loc, payload)?;
                let existing = match other {
                    Some((ol, _, op)) => Some(world_record(ol, op)?),
                    None => None,
                };
                if let Some(patch) = world_difference(&target, existing.as_ref())? {
                    row.push_world(patch);
                }
            } else if tag == b"prim" {
                let target = PrimitiveGroup {
                    scope: loc.scope.clone(),
                    name: loc.name.clone(),
                    ordinal: loc.ordinal as i64,
                    records: primitive_records(payload)?,
                };
                let changed = match other {
                    None => true,
                    Some((ol, _, op)) => {
                        let ex = PrimitiveGroup {
                            scope: ol.scope.clone(),
                            name: ol.name.clone(),
                            ordinal: ol.ordinal as i64,
                            records: primitive_records(op)?,
                        };
                        !same(&target, &ex)?
                    }
                };
                if changed {
                    row.push_primitive(target);
                }
            } else if tag == b"modl" {
                if let Some((ol, _, op)) = other {
                    let target = model_bounds(loc, payload)?;
                    let ex = model_bounds(ol, op)?;
                    if !same(&target, &ex)? {
                        row.push_model(target);
                    }
                }
            } else if tag == b"sky_" {
                let target = SkyRecord {
                    scope: loc.scope.clone(),
                    name: loc.name.clone(),
                    ordinal: loc.ordinal as i64,
                    nodes: config_nodes(payload)?,
                };
                let existing = match other {
                    Some((ol, _, op)) => Some(SkyRecord {
                        scope: ol.scope.clone(),
                        name: ol.name.clone(),
                        ordinal: ol.ordinal as i64,
                        nodes: config_nodes(op)?,
                    }),
                    None => None,
                };
                if existing.as_ref() != Some(&target) {
                    row.push_sky(target);
                }
            } else if tag == b"tern" {
                if let Some((_, _, op)) = other {
                    if geometry::child(payload, b"WATR")?.is_none()
                        && geometry::child(op, b"WATR")?.is_some()
                    {
                        row.push_remove_water(loc.clone());
                    }
                    let (target, summary) = terrain_record(loc, payload, op, &polygon)?;
                    if let Some((_, slot)) = report_maps.iter_mut().find(|(k, _)| k == &file) {
                        *slot = summary;
                    } else {
                        report_maps.push((file.clone(), summary));
                    }
                    if let Some(t) = target {
                        row.push_terrain(t);
                    }
                    if game == "bf1" && matches!(file.as_str(), "kas/kas1.lvl" | "nab/nab2.lvl") {
                        if row
                            .sections
                            .iter()
                            .any(|s| matches!(s, FileSection::WaterMask(_)))
                        {
                            bail!("multiple {file} water corrections");
                        }
                        row.sections
                            .push(FileSection::WaterMask(water_mask_record(
                                payload, op, &polygon,
                            )?));
                    }
                }
            } else if matches!(
                tag,
                b"PATH" | b"path" | b"plan" | b"plnp" | b"skel" | b"zaa_"
            ) {
                if tag == b"zaa_" {
                    let ref_motion = root_motion_signature(payload, &game)?;
                    let donor_motion = match other {
                        Some((_, _, op)) => root_motion_signature(op, &game)?,
                        None => Vec::new(),
                    };
                    if ref_motion == donor_motion {
                        continue;
                    }
                } else if other.is_some_and(|(_, _, op)| *op == *payload) {
                    continue;
                }
                let kind = std::str::from_utf8(tag)?;
                let (prog_idx, sha) = book.resource(kind, payload, other.map(|(_, _, op)| *op))?;
                row.push_resource(ResourceRef {
                    scope: loc.scope.clone(),
                    name: loc.name.clone(),
                    ordinal: loc.ordinal as i64,
                    kind: kind.to_owned(),
                    program: prog_idx as i64,
                    sha256: sha,
                });
            } else if tag == b"coll" {
                if other.is_some_and(|(_, _, op)| *op == *payload) {
                    continue;
                }
                let (prog_idx, sha) =
                    book.resource("coll", payload, other.map(|(_, _, op)| *op))?;
                row.push_collision(CollisionRef {
                    scope: loc.scope.clone(),
                    name: loc.name.clone(),
                    ordinal: loc.ordinal as i64,
                    program: prog_idx as i64,
                    sha256: sha,
                });
            }
        }

        for item in &br {
            let (loc, tag, _) = item;
            if !ai.contains_key(&res_identity(item)) {
                let category = if census::is_class_tag(tag) {
                    Some("remove_classes")
                } else {
                    match tag {
                        b"coll" => Some("remove_collision"),
                        b"prim" => Some("remove_primitives"),
                        b"PATH" | b"path" | b"plan" | b"plnp" | b"skel" => Some("remove_resources"),
                        _ => None,
                    }
                };
                if let Some(cat) = category {
                    row.push_removed(
                        cat,
                        RemovedRef {
                            scope: loc.scope.clone(),
                            name: loc.name.clone(),
                            ordinal: loc.ordinal as i64,
                            kind: std::str::from_utf8(tag)?.to_owned(),
                        },
                    );
                }
            }
        }
        files.push(row);
    }

    let indexed: BTreeSet<String> = files.iter().map(|r| r.file.clone()).collect();
    for (file, sha) in donor_files_vec.drain(..) {
        if !indexed.contains(&file) {
            files.push(FileCorrectionRow::new(file, sha));
        }
    }

    let (_, target_files, _, _) = table::convert(&reference)?;
    let mut mission_facts_added: Option<i64> = None;
    for row in &mut files {
        if let Some(cf) = target_files.get(&row.file) {
            if !cf.missions.is_empty() {
                row.sections.push(FileSection::Missions(cf.missions.clone()));
            }
        }
    }
    if let Some(mission_row) = files.iter_mut().find(|r| r.file == "mission.lvl") {
        if let Some(FileSection::Missions(missions)) = mission_row
            .sections
            .iter_mut()
            .find(|s| matches!(s, FileSection::Missions(_)))
        {
            if !missions.is_empty() {
                let one = BTreeSet::from(["mission.lvl".to_owned()]);
                let ref_lvl = census::input_files(reference_root, Some(&one))?
                    .into_iter()
                    .find(|(n, _)| n == "mission.lvl")
                    .map(|(_, b)| b)
                    .ok_or_else(|| anyhow::anyhow!("missing reference mission.lvl"))?;
                let donor_lvl = census::input_files(donor_root, Some(&one))?
                    .into_iter()
                    .find(|(n, _)| n == "mission.lvl")
                    .map(|(_, b)| b)
                    .ok_or_else(|| anyhow::anyhow!("missing donor mission.lvl"))?;
                mission_facts_added =
                    Some(mission_differences(missions, &ref_lvl, &donor_lvl, &game)?);
            }
        }
    }

    files.sort_by(|a, b| a.file.cmp(&b.file));
    let pres_sorted: Vec<i64> = table::presentation_hashes()
        .iter()
        .map(|&h| i64::from(h))
        .collect();
    let document = CorrectionsDoc {
        schema: SCHEMA,
        reference: "ps2-v1".into(),
        game: game.clone(),
        platform: platform.clone(),
        presentation_hashes: pres_sorted,
        files,
    };
    let data = encoded(&document)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(out, &data)?;

    let prog_doc = ProgramsDoc {
        schema: SCHEMA,
        reference: "ps2-v1".into(),
        game: game.clone(),
        platform: platform.clone(),
        collision: book.collision,
        skeleton: book.skeleton,
        route: book.route,
        bank: book.bank,
    };
    let program_data = encoded(&prog_doc)?;
    if let Some(parent) = program_out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(program_out, &program_data)?;

    let programs = ProgramCounts {
        collision: prog_doc.collision.len() as i64,
        skeleton: prog_doc.skeleton.len() as i64,
        route: prog_doc.route.len() as i64,
        bank: prog_doc.bank.len() as i64,
    };
    let program_bytes_by_kind = ProgramCounts {
        collision: encoded(&prog_doc.collision)?.len() as i64,
        skeleton: encoded(&prog_doc.skeleton)?.len() as i64,
        route: encoded(&prog_doc.route)?.len() as i64,
        bank: encoded(&prog_doc.bank)?.len() as i64,
    };
    Ok(CorrectionsReport {
        game,
        platform,
        maps: report_maps,
        mission_facts_added,
        table_bytes: data.len() as i64,
        table_sha256: digest(&data),
        program_bytes: program_data.len() as i64,
        program_sha256: digest(&program_data),
        programs,
        program_bytes_by_kind,
        instructions: book.stats,
    })
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut p = Args::new(args);
    if p.flag("-h") || p.flag("--help") {
        println!(
            "usage: cargo xtask gameplay corrections REF DONOR --out OUT --programs-out PROG [--reference-census C] [--donor-census C] [--report R]"
        );
        return Ok(0);
    }
    let out = p.value("--out")?.map(PathBuf::from);
    let programs_out = p.value("--programs-out")?.map(PathBuf::from);
    let reference_census = p.value("--reference-census")?.map(PathBuf::from);
    let donor_census = p.value("--donor-census")?.map(PathBuf::from);
    let report_path = p.value("--report")?.map(PathBuf::from);
    let pos = p.positional(2, "REF DONOR")?;
    let reference = PathBuf::from(&pos[0]);
    let donor = PathBuf::from(&pos[1]);
    let (Some(out), Some(programs_out)) = (out, programs_out) else {
        return usage(
            "usage: cargo xtask gameplay corrections REF DONOR --out OUT --programs-out PROG [--reference-census C] [--donor-census C] [--report R]",
        );
    };
    let ref_c = match reference_census {
        Some(p) => Some(Value::parse(&std::fs::read_to_string(p)?)?),
        None => None,
    };
    let donor_c = match donor_census {
        Some(p) => Some(Value::parse(&std::fs::read_to_string(p)?)?),
        None => None,
    };
    let report = generate(&reference, &donor, &out, &programs_out, ref_c, donor_c)?;
    if let Some(rp) = report_path {
        if let Some(parent) = rp.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(&rp, encoded(&report)?)?;
    }
    let sorted = Value::parse(&json::to_string(&report, Style::compact())?)?
        .text(Style::line().sorted())?;
    println!("{sorted}");
    Ok(0)
}
