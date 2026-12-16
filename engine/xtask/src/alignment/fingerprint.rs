//! Hash baked gameplay inputs, independently of texture/asset resolution
//! (port of scripts/world_fingerprint.py).
//!
//! Lives in xtask (not crates/bake) because fingerprinting hashes inputs across
//! multiple bake groups, missions/, side_<game>/vehicles/, side_bf2/heroes.ron,
//! and classes/*.ron for CI/alignment gates; player binaries never read it.

use crate::gameplay::table::presentation_hashes;
use crate::json::{self, Style, Value};
use crate::util::{sha256_hex, Args};
use crate::version::census::property_value_val;
use crate::version::terrain_play::in_polygon;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

pub const SCHEMA: i64 = 1;
pub const MAP_FIELDS: &[&str] = &[
    "map",
    "source_game",
    "classes",
    "regions",
    "instances",
    "paths",
    "layers",
    "nav",
    "terrain_cutters",
    "lighting",
    "sky",
    "water",
    "wind",
    "precipitation",
    "lightning",
];
const CLASS_VISUAL: &[&str] = &["attach", "lights", "effects"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TerrainQueryFrame {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_offset_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_offset_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_unit: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FingerprintCounts {
    pub boundary_paths: i64,
    pub class_files: i64,
    pub missions: i64,
    pub playable_vertices: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_offset_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_offset_z: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_unit: Option<f64>,
    pub vehicle_files: i64,
    pub vertices: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FingerprintDoc {
    pub algorithm: String,
    pub complete: bool,
    pub components: BTreeMap<String, String>,
    pub counts: FingerprintCounts,
    pub coverage: String,
    pub map: String,
    pub missing_inputs: Vec<String>,
    pub schema: i64,
    pub sha256: String,
    pub source_game: String,
    pub terrain_all_sha256: String,
}

/// Hash canonical compact sorted JSON (all-float-key objects sort numerically via Value::sorted).
pub fn digest_val(value: &Value) -> Result<String> {
    let text = value.text(Style::compact().sorted())?;
    Ok(sha256_hex(text.as_bytes()))
}

/// Hash a typed value whose keys are already in sorted order (or contains no unsorted maps).
pub fn digest_sorted<T: Serialize>(value: &T) -> Result<String> {
    let text = json::to_string(value, Style::compact().sorted())?;
    Ok(sha256_hex(text.as_bytes()))
}

/// Hash any Serialize value in canonical compact sorted JSON form.
pub fn digest_any<T: Serialize>(value: &T) -> Result<String> {
    let text = json::to_string(value, Style::compact())?;
    digest_val(&Value::parse(&text)?)
}

#[derive(Clone, Debug, PartialEq)]
enum RonTok {
    Str(String),
    Punct(char),
    Ident(String),
    Num(f64),
}

fn ron_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"\A\s*(?:(//[^\n]*)|("(?:[^"\\]|\\.)*")|([()\[\]{},:])|([-+]?(?:[0-9][0-9_]*(?:\.[0-9]*)?(?:[eE][-+]?[0-9]+)?|inf\b)|NaN\b)|([A-Za-z_][A-Za-z0-9_]*))"#,
        )
        .unwrap()
    })
}

/// Parse RON into Value preserving insertion order and exact float text, so the
/// fingerprint digests depend only on the RON input.
// Kept over ron::Value and manifest::Manifest because ron::Value drops unit
// variant names and unescapes strings, while manifest::Manifest narrows to f32.
pub fn parse_ron_value(text: &str) -> Result<Value> {
    let re = ron_token_re();
    let mut tokens = Vec::new();
    let mut at = 0usize;
    while at < text.len() {
        let rest = &text[at..];
        let Some(caps) = re.captures(rest) else {
            if rest.trim().is_empty() {
                break;
            }
            bail!("RON: unexpected text at {at}");
        };
        let m = caps.get(0).unwrap();
        if m.end() == 0 {
            bail!("RON: unexpected text at {at}");
        }
        at += m.end();
        if caps.get(1).is_some() {
            continue;
        }
        if let Some(s) = caps.get(2) {
            let raw = s.as_str();
            tokens.push(RonTok::Str(raw[1..raw.len() - 1].to_owned()));
        } else if let Some(p) = caps.get(3) {
            tokens.push(RonTok::Punct(p.as_str().chars().next().unwrap()));
        } else if let Some(n) = caps.get(4) {
            let cleaned = n.as_str().replace('_', "");
            let val: f64 = match cleaned.as_str() {
                "inf" | "+inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                "NaN" => f64::NAN,
                other => other.parse::<f64>()?,
            };
            tokens.push(RonTok::Num(val));
        } else if let Some(id) = caps.get(5) {
            tokens.push(RonTok::Ident(id.as_str().to_owned()));
        }
    }
    let mut pos = 0usize;
    parse_ron_val(&tokens, &mut pos)
}

fn ron_key_str(val: &Value) -> Result<String> {
    match val {
        Value::Str(s) => Ok(s.clone()),
        Value::Float(_) => json::to_string(val, Style::compact()),
        Value::Int(n) => Ok(n.to_string()),
        Value::Bool(b) => Ok(if *b { "true" } else { "false" }.to_string()),
        Value::Null => Ok("null".to_string()),
        _ => Ok(String::new()),
    }
}

fn parse_ron_val(tokens: &[RonTok], pos: &mut usize) -> Result<Value> {
    if *pos >= tokens.len() {
        bail!("RON: unexpected end of input");
    }
    let tok = tokens[*pos].clone();
    *pos += 1;
    match tok {
        RonTok::Str(s) => Ok(Value::Str(s)),
        RonTok::Num(n) => Ok(Value::Float(n)),
        RonTok::Ident(v) => {
            if v == "true" {
                return Ok(Value::Bool(true));
            }
            if v == "false" {
                return Ok(Value::Bool(false));
            }
            if v == "None" {
                return Ok(Value::Null);
            }
            if tokens.get(*pos) == Some(&RonTok::Punct('(')) {
                *pos += 1;
                let body = parse_ron_seq(tokens, pos, ')')?;
                if v == "Some" {
                    if let Value::Arr(mut items) = body {
                        if items.len() == 1 {
                            return Ok(items.pop().unwrap());
                        }
                        return Ok(Value::Obj(vec![(v, Value::Arr(items))]));
                    }
                }
                return Ok(Value::Obj(vec![(v, body)]));
            }
            Ok(Value::Str(v))
        }
        RonTok::Punct(ch) => {
            let end = match ch {
                '[' => ']',
                '(' => ')',
                '{' => '}',
                _ => bail!("RON: unexpected punctuation {ch}"),
            };
            parse_ron_seq(tokens, pos, end)
        }
    }
}

fn parse_ron_seq(tokens: &[RonTok], pos: &mut usize, end: char) -> Result<Value> {
    let mut items = Vec::new();
    let mut fields: Vec<(String, Value)> = Vec::new();
    let mut set_field = |k: String, v: Value| {
        if let Some((_, slot)) = fields.iter_mut().find(|(ek, _)| ek == &k) {
            *slot = v;
        } else {
            fields.push((k, v));
        }
    };
    while tokens.get(*pos) != Some(&RonTok::Punct(end)) {
        if *pos >= tokens.len() {
            bail!("RON: unterminated sequence waiting for {end}");
        }
        let is_ident_colon = matches!(tokens.get(*pos), Some(RonTok::Ident(_)))
            && tokens.get(*pos + 1) == Some(&RonTok::Punct(':'));
        if is_ident_colon {
            let RonTok::Ident(key) = tokens[*pos].clone() else {
                unreachable!()
            };
            *pos += 2;
            let val = parse_ron_val(tokens, pos)?;
            set_field(key, val);
        } else {
            let item = parse_ron_val(tokens, pos)?;
            if tokens.get(*pos) == Some(&RonTok::Punct(':')) {
                *pos += 1;
                let val = parse_ron_val(tokens, pos)?;
                set_field(ron_key_str(&item)?, val);
            } else {
                items.push(item);
            }
        }
        if tokens.get(*pos) == Some(&RonTok::Punct(',')) {
            *pos += 1;
        }
    }
    *pos += 1;
    if !fields.is_empty() {
        Ok(Value::Obj(fields))
    } else {
        Ok(Value::Arr(items))
    }
}

pub fn read_ron_value(path: &Path) -> Result<Value> {
    if !path.is_file() {
        bail!("required gameplay input missing: {}", path.display());
    }
    let text = fs::read_to_string(path)?;
    parse_ron_value(&text)
}

pub fn safe_child(folder: &Path, relative: &str) -> Result<PathBuf> {
    let p = Path::new(relative);
    if p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!("unsafe baked relative path: {relative}");
    }
    let result = folder.join(p);
    if !result.is_file() {
        bail!("required gameplay input missing: {}", result.display());
    }
    Ok(result)
}

// Kept over gltf crate so JSON chunks parse via exact crate::json::Value without extra deps.
pub struct GlbFile {
    pub doc: Value,
    pub binary: Vec<u8>,
}

impl GlbFile {
    fn read_raw_json(path: &Path) -> Result<(Vec<u8>, Value, usize)> {
        let raw = fs::read(path)?;
        if raw.len() < 20 {
            bail!("invalid GLB: {}", path.display());
        }
        let magic = &raw[0..4];
        let version = u32::from_le_bytes(raw[4..8].try_into().unwrap());
        let total = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
        if magic != b"glTF" || version != 2 || total != raw.len() {
            bail!("invalid GLB: {}", path.display());
        }
        let size = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
        let tag = &raw[16..20];
        if tag != b"JSON" || 20 + size > raw.len() {
            bail!("missing GLB JSON: {}", path.display());
        }
        let doc_str = std::str::from_utf8(&raw[20..20 + size])?;
        let doc = Value::parse(doc_str)?;
        Ok((raw, doc, 20 + size))
    }

    pub fn read_json(path: &Path) -> Result<Value> {
        Ok(Self::read_raw_json(path)?.1)
    }

    pub fn read(path: &Path) -> Result<Self> {
        let (raw, doc, start) = Self::read_raw_json(path)?;
        if start + 8 > raw.len() {
            bail!("missing GLB binary: {}", path.display());
        }
        let bsize = u32::from_le_bytes(raw[start..start + 4].try_into().unwrap()) as usize;
        let btag = &raw[start + 4..start + 8];
        if btag != b"BIN\0" || start + 8 + bsize > raw.len() {
            bail!("missing GLB binary: {}", path.display());
        }
        let binary = raw[start + 8..start + 8 + bsize].to_vec();
        Ok(Self { doc, binary })
    }

    pub fn accessor_values(&self, index: usize) -> Result<Vec<Value>> {
        let accessors = self
            .doc
            .get("accessors")
            .and_then(Value::as_arr)
            .ok_or_else(|| anyhow::anyhow!("missing GLB accessors"))?;
        let a = accessors
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("accessor index out of range"))?;
        if a.get("sparse").is_some() {
            bail!("sparse gameplay accessor is unsupported");
        }
        let bv_idx = a
            .get("bufferView")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow::anyhow!("missing bufferView"))? as usize;
        let bvs = self
            .doc
            .get("bufferViews")
            .and_then(Value::as_arr)
            .ok_or_else(|| anyhow::anyhow!("missing bufferViews"))?;
        let view = bvs
            .get(bv_idx)
            .ok_or_else(|| anyhow::anyhow!("bufferView index out of range"))?;
        if view.get("buffer").and_then(Value::as_i64).unwrap_or(0) != 0 {
            bail!("external gameplay buffer is unsupported");
        }
        let n: usize = match a.get("type").and_then(Value::as_str).unwrap_or("") {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            other => bail!("unsupported accessor type: {other}"),
        };
        let comp = a
            .get("componentType")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow::anyhow!("missing componentType"))?;
        let elem_sz: usize = match comp {
            5121 => 1,
            5123 => 2,
            5125 | 5126 => 4,
            other => bail!("unsupported componentType: {other}"),
        };
        let width = elem_sz * n;
        let stride = view
            .get("byteStride")
            .and_then(Value::as_i64)
            .map(|v| v as usize)
            .unwrap_or(width);
        let at = view.get("byteOffset").and_then(Value::as_i64).unwrap_or(0) as usize
            + a.get("byteOffset").and_then(Value::as_i64).unwrap_or(0) as usize;
        let count = a
            .get("count")
            .and_then(Value::as_i64)
            .ok_or_else(|| anyhow::anyhow!("missing count"))? as usize;
        if count > 0 && at + (count - 1) * stride + width > self.binary.len() {
            bail!("truncated gameplay accessor");
        }
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let base = at + i * stride;
            let mut row = Vec::with_capacity(n);
            for k in 0..n {
                let off = base + k * elem_sz;
                let val = match comp {
                    5121 => Value::Int(i64::from(self.binary[off])),
                    5123 => Value::Int(i64::from(u16::from_le_bytes(
                        self.binary[off..off + 2].try_into().unwrap(),
                    ))),
                    5125 => Value::Int(i64::from(u32::from_le_bytes(
                        self.binary[off..off + 4].try_into().unwrap(),
                    ))),
                    5126 => Value::Float(f64::from(f32::from_le_bytes(
                        self.binary[off..off + 4].try_into().unwrap(),
                    ))),
                    _ => unreachable!(),
                };
                row.push(val);
            }
            out.push(Value::Arr(row));
        }
        Ok(out)
    }

    pub fn accessor_vec3(&self, index: usize) -> Result<Vec<[f64; 3]>> {
        let rows = self.accessor_values(index)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let arr = row
                .as_arr()
                .ok_or_else(|| anyhow::anyhow!("expected vec3"))?;
            if arr.len() < 3 {
                bail!("expected vec3 accessor");
            }
            out.push([
                arr[0].as_f64().unwrap_or(0.0),
                arr[1].as_f64().unwrap_or(0.0),
                arr[2].as_f64().unwrap_or(0.0),
            ]);
        }
        Ok(out)
    }

    pub fn accessor_u32(&self, index: usize) -> Result<Vec<u32>> {
        let rows = self.accessor_values(index)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let arr = row
                .as_arr()
                .ok_or_else(|| anyhow::anyhow!("expected scalar"))?;
            out.push(arr[0].as_i64().unwrap_or(0) as u32);
        }
        Ok(out)
    }
}

pub fn glb_geometry(path: &Path) -> Result<(Vec<[f64; 3]>, Vec<u32>)> {
    let glb = GlbFile::read(path)?;
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
        for p in mesh
            .get("primitives")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
        {
            if p.get("mode").and_then(Value::as_i64).unwrap_or(4) != 4 {
                bail!("gameplay GLB must contain triangles");
            }
            let pos_acc = p
                .get("attributes")
                .and_then(|a| a.get("POSITION"))
                .and_then(Value::as_i64)
                .ok_or_else(|| anyhow::anyhow!("missing POSITION attribute"))?
                as usize;
            let vertices = glb.accessor_vec3(pos_acc)?;
            let base = positions.len() as u32;
            let ix: Vec<u32> = if let Some(idx_acc) = p.get("indices").and_then(Value::as_i64) {
                glb.accessor_u32(idx_acc as usize)?
            } else {
                (0..vertices.len() as u32).collect()
            };
            if ix.iter().any(|&i| (i as usize) >= vertices.len()) {
                bail!("out-of-range gameplay index");
            }
            positions.extend(vertices);
            indices.extend(ix.into_iter().map(|i| base + i));
        }
    }
    Ok((positions, indices))
}

pub fn model_spheres(doc: &Value, folder: &Path) -> Result<Value> {
    let mut out = Vec::new();
    for geometry in doc.get("geometries").and_then(Value::as_arr).unwrap_or(&[]) {
        let model = geometry
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("geometry missing model"))?;
        let name = geometry.get("name").cloned().unwrap_or(Value::Null);
        let path = safe_child(folder, &format!("models/{model}.glb"))?;
        let glb = GlbFile::read(&path)?;
        let mut sphere = Value::Null;
        for mesh in glb.doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
            if let Some(s) = mesh.get("extras").and_then(|e| e.get("sphere")) {
                sphere = s.clone();
            }
        }
        out.push(Value::Arr(vec![
            name,
            Value::Str(model.to_string()),
            sphere,
        ]));
    }
    Ok(Value::Arr(out))
}

pub fn pose_hash(path: &Path) -> Result<String> {
    let glb = GlbFile::read(path)?;
    let keep = [
        "name",
        "matrix",
        "rotation",
        "translation",
        "scale",
        "children",
    ];
    let mut nodes = Vec::new();
    for node in glb.doc.get("nodes").and_then(Value::as_arr).unwrap_or(&[]) {
        if let Some(m) = node.as_obj() {
            let filtered: Vec<(String, Value)> = m
                .iter()
                .filter(|(k, _)| keep.contains(&k.as_str()))
                .cloned()
                .collect();
            nodes.push(Value::Obj(filtered));
        }
    }
    let mut skins = Vec::new();
    for skin in glb.doc.get("skins").and_then(Value::as_arr).unwrap_or(&[]) {
        if let Some(m) = skin.as_obj() {
            let mut out_skin = Vec::with_capacity(m.len());
            for (k, v) in m {
                if k == "inverseBindMatrices" {
                    let idx = v.as_i64().unwrap_or(0) as usize;
                    out_skin.push((k.clone(), Value::Arr(glb.accessor_values(idx)?)));
                } else {
                    out_skin.push((k.clone(), v.clone()));
                }
            }
            skins.push(Value::Obj(out_skin));
        }
    }
    let mut animations = Vec::new();
    for anim in glb
        .doc
        .get("animations")
        .and_then(Value::as_arr)
        .unwrap_or(&[])
    {
        let mut samplers = Vec::new();
        for row in anim.get("samplers").and_then(Value::as_arr).unwrap_or(&[]) {
            if let Some(m) = row.as_obj() {
                let mut out_s = Vec::with_capacity(m.len());
                for (k, v) in m {
                    if k == "input" || k == "output" {
                        let idx = v.as_i64().unwrap_or(0) as usize;
                        out_s.push((k.clone(), Value::Arr(glb.accessor_values(idx)?)));
                    } else {
                        out_s.push((k.clone(), v.clone()));
                    }
                }
                samplers.push(Value::Obj(out_s));
            }
        }
        animations.push(Value::obj([
            ("name", anim.get("name").cloned().unwrap_or(Value::Null)),
            (
                "channels",
                anim.get("channels")
                    .cloned()
                    .unwrap_or_else(|| Value::Arr(Vec::new())),
            ),
            ("samplers", Value::Arr(samplers)),
        ]));
    }
    digest_val(&Value::obj([
        ("nodes", Value::Arr(nodes)),
        ("skins", Value::Arr(skins)),
        ("animations", Value::Arr(animations)),
    ]))
}

fn sorted_ron_files(dir: &Path, prefix: Option<&str>, suffix: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if let Some(pre) = prefix {
            if !name.starts_with(pre) {
                continue;
            }
        }
        if name.ends_with(suffix) {
            out.push(p);
        }
    }
    out.sort();
    out
}

pub type SaberInputs = (Vec<(String, String)>, Vec<String>);

pub fn saber_inputs(assets: &Path) -> Result<SaberInputs> {
    let side = assets.join("side_bf2");
    let hero_path = side.join("heroes.ron");
    if !hero_path.is_file() {
        return Ok((Vec::new(), vec!["side_bf2/heroes.ron".to_string()]));
    }
    let heroes = read_ron_value(&hero_path)?;
    let hero_rows = heroes.get("heroes").and_then(Value::as_arr).unwrap_or(&[]);
    let geometries: BTreeSet<String> = hero_rows
        .iter()
        .filter_map(|r| r.get("geometry").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    let mut missing: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<(String, String)> = vec![("heroes.ron".to_string(), digest_val(&heroes)?)];
    for geom in &geometries {
        let body = side.join("soldiers").join(format!("{geom}.glb"));
        if !body.is_file() {
            missing.insert(crate::alignment::fmath_exact::slash(
                body.strip_prefix(assets).unwrap(),
            ));
            continue;
        }
        out.push((
            crate::alignment::fmath_exact::slash(body.strip_prefix(assets).unwrap()),
            pose_hash(&body)?,
        ));
        for suffix in ["sets.ron", "motion.ron"] {
            let p = side.join("soldiers").join(format!("{geom}.{suffix}"));
            if !p.is_file() {
                missing.insert(crate::alignment::fmath_exact::slash(
                    p.strip_prefix(assets).unwrap(),
                ));
            }
        }
    }
    let mut definitions: HashMap<String, Value> = HashMap::new();
    for path in sorted_ron_files(&assets.join("classes"), Some("bf2_"), ".ron") {
        let list = read_ron_value(&path)?;
        for row in list.as_arr().unwrap_or(&[]) {
            if let Some(nm) = row.get("name").and_then(Value::as_str) {
                definitions
                    .entry(nm.to_ascii_lowercase())
                    .or_insert_with(|| row.clone());
            }
        }
    }
    let chain = |start: &str| -> Vec<&Value> {
        let mut res = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = start.to_ascii_lowercase();
        while let Some(row) = definitions.get(&cur) {
            if !seen.insert(cur.clone()) {
                break;
            }
            res.push(row);
            cur = row
                .get("base")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
        }
        res
    };
    let mut weapon_keys: HashSet<u32> = HashSet::new();
    weapon_keys.insert(fnv1a_lowercase("WeaponName"));
    for i in 1..9 {
        weapon_keys.insert(fnv1a_lowercase(&format!("WeaponName{i}")));
    }
    let combo_key = fnv1a_lowercase("ComboAnimationBank");
    for hero in hero_rows {
        let cls = hero.get("class").and_then(Value::as_str).unwrap_or("");
        let ancestors = chain(cls);
        if ancestors.is_empty() {
            missing.insert(format!("hero_class:{cls}"));
            continue;
        }
        let mut weapons = Vec::new();
        for row in &ancestors {
            for prop in row.get("props").and_then(Value::as_arr).unwrap_or(&[]) {
                if let Some(pair) = prop.as_arr() {
                    if pair.len() == 2 {
                        let k = pair[0].as_f64().unwrap_or(0.0) as u32;
                        if weapon_keys.contains(&k) {
                            if let Some(w) = pair[1].as_str() {
                                weapons.push(w.to_string());
                            }
                        }
                    }
                }
            }
        }
        let mut has_combo = false;
        for w in &weapons {
            for row in chain(w) {
                for prop in row.get("props").and_then(Value::as_arr).unwrap_or(&[]) {
                    if let Some(pair) = prop.as_arr() {
                        if pair.len() == 2 {
                            let k = pair[0].as_f64().unwrap_or(0.0) as u32;
                            if k == combo_key
                                && pair[1].as_str().is_some_and(|s| !s.trim().is_empty())
                            {
                                has_combo = true;
                            }
                        }
                    }
                }
            }
        }
        let geom = hero.get("geometry").and_then(Value::as_str).unwrap_or("");
        let combo = side.join("soldiers").join(format!("{geom}.combos.ron"));
        if has_combo && !combo.is_file() {
            missing.insert(crate::alignment::fmath_exact::slash(
                combo.strip_prefix(assets).unwrap(),
            ));
        }
    }
    for model in heroes.get("weapons").and_then(Value::as_arr).unwrap_or(&[]) {
        if let Some(m) = model.as_str() {
            let nodes = side.join("weapons").join(format!("{m}.nodes.ron"));
            if !nodes.is_file() {
                missing.insert(crate::alignment::fmath_exact::slash(
                    nodes.strip_prefix(assets).unwrap(),
                ));
            }
        }
    }
    let patterns: &[(&str, &str)] = &[
        ("soldiers", ".sets.ron"),
        ("soldiers", ".motion.ron"),
        ("soldiers", ".combos.ron"),
        ("weapons", ".nodes.ron"),
        ("combos", ".ron"),
    ];
    for &(sub, suf) in patterns {
        for p in sorted_ron_files(&side.join(sub), None, suf) {
            out.push((
                crate::alignment::fmath_exact::slash(p.strip_prefix(assets).unwrap()),
                digest_val(&read_ron_value(&p)?)?,
            ));
        }
    }
    Ok((out, missing.into_iter().collect()))
}

pub fn classes(rows: &[Value]) -> Value {
    let out: Vec<Value> = rows
        .iter()
        .map(|row| match row.as_obj() {
            Some(m) => Value::Obj(
                m.iter()
                    .filter(|(k, _)| !CLASS_VISUAL.contains(&k.as_str()))
                    .cloned()
                    .collect(),
            ),
            None => row.clone(),
        })
        .collect();
    Value::Arr(out)
}

pub fn world(doc: &Value, folder: &Path) -> Result<Value> {
    let mut out = Vec::new();
    if let Some(m) = doc.as_obj() {
        let map: HashMap<&str, &Value> = m.iter().map(|(k, v)| (k.as_str(), v)).collect();
        for &key in MAP_FIELDS {
            if let Some(v) = map.get(key) {
                out.push((key.to_string(), (*v).clone()));
            }
        }
    }
    let cls_rows = doc.get("classes").and_then(Value::as_arr).unwrap_or(&[]);
    let mut obj = Value::obj(out);
    obj.set("classes", classes(cls_rows));
    let mut nav_sidecars = Vec::new();
    fn collect_sidecars(val: Option<&Value>, folder: &Path, out: &mut Vec<Value>) -> Result<()> {
        let Some(val) = val else { return Ok(()) };
        if let Some(entries) = val.as_obj() {
            for (k, child) in entries {
                if (k == "routes" || k == "records") && child.as_str().is_some() {
                    let p = safe_child(folder, child.as_str().unwrap())?;
                    out.push(Value::Arr(vec![
                        Value::Str(k.clone()),
                        Value::Str(sha256_hex(&fs::read(&p)?)),
                    ]));
                } else {
                    collect_sidecars(Some(child), folder, out)?;
                }
            }
        } else if let Value::Arr(arr) = val {
            for child in arr {
                collect_sidecars(Some(child), folder, out)?;
            }
        }
        Ok(())
    }
    collect_sidecars(doc.get("nav"), folder, &mut nav_sidecars)?;
    collect_sidecars(doc.get("layers"), folder, &mut nav_sidecars)?;
    obj.set("nav_sidecars", Value::Arr(nav_sidecars));
    Ok(obj)
}

pub fn collisions(doc: &Value, folder: &Path) -> Result<Value> {
    let mut out: Vec<(String, Value)> = Vec::new();
    for row in doc.get("collision").and_then(Value::as_arr).unwrap_or(&[]) {
        let mut entry = Value::Obj(Vec::new());
        if let Some(m) = row.as_obj() {
            for (k, v) in m {
                if k != "glb" && k != "node" {
                    entry.set(k, v.clone());
                }
            }
        }
        let prims: Vec<Value> = row
            .get("prims")
            .and_then(Value::as_arr)
            .unwrap_or(&[])
            .iter()
            .map(|p| match p.as_obj() {
                Some(pm) => Value::Obj(
                    pm.iter()
                        .filter(|(k, _)| k != "mask_own")
                        .cloned()
                        .collect(),
                ),
                None => p.clone(),
            })
            .collect();
        entry.set("prims", Value::Arr(prims));
        let mesh = match row
            .get("glb")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(rel) => {
                let (pos, idx) = glb_geometry(&safe_child(folder, rel)?)?;
                let pos_j = Value::Arr(
                    pos.into_iter()
                        .map(|p| {
                            Value::Arr(vec![
                                Value::Float(p[0]),
                                Value::Float(p[1]),
                                Value::Float(p[2]),
                            ])
                        })
                        .collect(),
                );
                let idx_j = Value::Arr(idx.into_iter().map(|i| Value::Int(i64::from(i))).collect());
                Value::Arr(vec![pos_j, idx_j])
            }
            None => Value::Null,
        };
        entry.set("mesh", mesh);
        let key = row
            .get("geometry")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        out.push((key, entry));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Value::Arr(out.into_iter().map(|(_, v)| v).collect()))
}

pub fn intersects(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let cross = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| -> f64 {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let on = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| -> bool {
        cross(p, q, r) == 0.0
            && p.0.min(q.0) <= r.0
            && r.0 <= p.0.max(q.0)
            && p.1.min(q.1) <= r.1
            && r.1 <= p.1.max(q.1)
    };
    (cross(a, b, c) * cross(a, b, d) < 0.0 && cross(c, d, a) * cross(c, d, b) < 0.0)
        || on(a, b, c)
        || on(a, b, d)
        || on(c, d, a)
        || on(c, d, b)
}

pub fn cell_in_play(polygons: &[Vec<(f64, f64)>], x0: f64, z0: f64, x1: f64, z1: f64) -> bool {
    if polygons.is_empty() {
        return true;
    }
    let corners = [(x0, z0), (x1, z0), (x1, z1), (x0, z1)];
    for polygon in polygons {
        if corners.iter().any(|&(x, z)| in_polygon(polygon, x, z)) {
            return true;
        }
        if polygon
            .iter()
            .any(|&(x, z)| x0 <= x && x <= x1 && z0 <= z && z <= z1)
        {
            return true;
        }
        for ci in 0..4 {
            let a = corners[ci];
            let b = corners[(ci + 1) % 4];
            for pi in 0..polygon.len() {
                let c = polygon[pi];
                let d = polygon[(pi + 1) % polygon.len()];
                if intersects(a, b, c, d) {
                    return true;
                }
            }
        }
    }
    false
}

pub struct TerrainFingerprint {
    pub grid: Option<Vec<[f64; 3]>>,
    pub playable: Option<Vec<[f64; 3]>>,
    pub vertices: i64,
    pub playable_vertices: i64,
    pub boundary_paths: i64,
    pub query_frame: TerrainQueryFrame,
}

pub fn terrain(doc: &Value, folder: &Path) -> Result<TerrainFingerprint> {
    let Some(t_rel) = doc
        .get("terrain_glb")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(TerrainFingerprint {
            grid: None,
            playable: None,
            vertices: 0,
            playable_vertices: 0,
            boundary_paths: 0,
            query_frame: TerrainQueryFrame::default(),
        });
    };
    let (positions, _) = glb_geometry(&safe_child(folder, t_rel)?)?;
    let n = (1..positions.len())
        .find(|&i| positions[i][0] == positions[0][0])
        .unwrap_or(0);
    if n < 2 || n * n > positions.len() {
        bail!("terrain is not a square leading grid");
    }
    let grid = &positions[..n * n];
    let requested = doc
        .get("terrain_query_size")
        .filter(|v| !matches!(v, Value::Null));
    let query_n = if let Some(req) = requested {
        let Some(f) = req.as_f64() else {
            bail!("invalid terrain query size");
        };
        if !f.is_finite() || f.fract() != 0.0 || f < 0.0 {
            bail!("invalid terrain query size");
        }
        f as usize
    } else {
        n
    };
    if query_n < 2 || query_n > n || !(n - query_n).is_multiple_of(2) {
        bail!("terrain query grid is not a centered subwindow");
    }
    let start = (n - query_n) / 2;
    let mut query: Vec<[f64; 3]> = Vec::with_capacity(query_n * query_n);
    for z in start..start + query_n {
        for x in start..start + query_n {
            query.push(grid[z * n + x]);
        }
    }
    let unit = query[1][0] - query[0][0];
    if requested.is_some()
        && (query[0][0] != -((query_n as f64) / 2.0) * unit
            || query[0][2] != -((query_n as f64) / 2.0 - 1.0) * unit)
    {
        bail!("terrain query grid does not use the canonical world frame");
    }
    let mut polygons: Vec<Vec<(f64, f64)>> = Vec::new();
    for row in doc.get("paths").and_then(Value::as_arr).unwrap_or(&[]) {
        let nm = row.get("name").and_then(Value::as_str).unwrap_or("");
        let nodes = row.get("nodes").and_then(Value::as_arr).unwrap_or(&[]);
        if nm.to_ascii_lowercase().starts_with("boundary") && nodes.len() >= 3 {
            let mut poly = Vec::with_capacity(nodes.len());
            for node in nodes {
                if let Some(pair) = node.as_arr() {
                    if let Some(p) = pair.first().and_then(Value::as_arr) {
                        if p.len() >= 3 {
                            poly.push((p[0].as_f64().unwrap_or(0.0), p[2].as_f64().unwrap_or(0.0)));
                        }
                    }
                }
            }
            polygons.push(poly);
        }
    }
    let mut selected: BTreeSet<usize> = BTreeSet::new();
    for z in 0..query_n - 1 {
        for x in 0..query_n - 1 {
            let a = query[z * query_n + x];
            let b = query[(z + 1) * query_n + x + 1];
            if cell_in_play(&polygons, a[0], a[2], b[0], b[2]) {
                selected.insert(z * query_n + x);
                selected.insert(z * query_n + x + 1);
                selected.insert((z + 1) * query_n + x);
                selected.insert((z + 1) * query_n + x + 1);
            }
        }
    }
    let mut playable_pts: Vec<[f64; 3]> = selected.into_iter().map(|i| query[i]).collect();
    playable_pts.sort_by(|a, b| a[2].total_cmp(&b[2]).then_with(|| a[0].total_cmp(&b[0])));
    Ok(TerrainFingerprint {
        vertices: grid.len() as i64,
        playable_vertices: playable_pts.len() as i64,
        boundary_paths: polygons.len() as i64,
        grid: Some(grid.to_vec()),
        playable: Some(playable_pts),
        query_frame: TerrainQueryFrame {
            query_offset_x: Some(-query[0][0]),
            query_offset_z: Some(-query[0][2]),
            query_size: Some(query_n as i64),
            query_unit: Some(unit),
        },
    })
}

pub fn class_defs(path: &Path) -> Result<Value> {
    let doc = read_ron_value(path)?;
    let pres = presentation_hashes();
    fn filter_record(val: &Value, pres: &BTreeSet<u32>) -> Value {
        if let Some(m) = val.as_obj() {
            let mut out = Vec::with_capacity(m.len());
            for (k, v) in m {
                if k == "source" {
                    continue;
                }
                if k == "props" {
                    let props: Vec<Value> = v
                        .as_arr()
                        .unwrap_or(&[])
                        .iter()
                        .map(|pair| {
                            let arr = pair.as_arr().unwrap();
                            let h_val = &arr[0];
                            let s_val = arr[1].as_str().unwrap_or("");
                            let key_u32 = h_val.as_f64().unwrap_or(0.0) as u32;
                            if pres.contains(&key_u32) {
                                Value::Arr(vec![
                                    h_val.clone(),
                                    Value::obj([("presentation", Value::Bool(true))]),
                                ])
                            } else {
                                let parsed = property_value_val(key_u32, s_val);
                                let kept = match &parsed {
                                    Value::Str(s) if s == "NM" => Value::Str(s_val.to_string()),
                                    _ => parsed,
                                };
                                Value::Arr(vec![h_val.clone(), kept])
                            }
                        })
                        .collect();
                    out.push((k.clone(), Value::Arr(props)));
                } else {
                    out.push((k.clone(), filter_record(v, pres)));
                }
            }
            Value::Obj(out)
        } else if let Value::Arr(arr) = val {
            Value::Arr(arr.iter().map(|v| filter_record(v, pres)).collect())
        } else {
            val.clone()
        }
    }
    Ok(filter_record(&doc, pres))
}

pub fn fingerprint(assets: &Path, missions: &Path, key: &str) -> Result<FingerprintDoc> {
    let folder = assets.join(key);
    let doc = read_ron_value(&folder.join("manifest.ron"))?;
    let game = doc
        .get("source_game")
        .and_then(Value::as_str)
        .unwrap_or("bf1")
        .to_string();
    let common_dir = assets.join(format!("common_{game}"));
    let common = read_ron_value(&common_dir.join("common.ron"))?;
    let definitions = sorted_ron_files(&assets.join("classes"), None, ".ron");
    if definitions.is_empty() {
        bail!("no baked class definitions");
    }
    let mission_paths = sorted_ron_files(missions, Some(&format!("{key}_")), ".ron");
    if mission_paths.is_empty() {
        bail!("no missions for {key}");
    }

    let mut class_defs_arr = Vec::with_capacity(definitions.len());
    for p in &definitions {
        let nm = p.file_name().unwrap().to_string_lossy().into_owned();
        class_defs_arr.push(Value::Arr(vec![Value::Str(nm), class_defs(p)?]));
    }
    let mut missions_arr = Vec::with_capacity(mission_paths.len());
    for p in &mission_paths {
        let nm = p.file_name().unwrap().to_string_lossy().into_owned();
        let mdoc = read_ron_value(p)?;
        let filtered: Vec<(String, Value)> = mdoc
            .as_obj()
            .unwrap_or(&[])
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "source" | "voice" | "music"))
            .cloned()
            .collect();
        missions_arr.push(Value::Arr(vec![Value::Str(nm), Value::Obj(filtered)]));
    }

    let terr = terrain(&doc, &folder)?;

    let mut vehicles = Vec::new();
    let veh_root = assets.join(format!("side_{game}/vehicles"));
    if veh_root.is_dir() {
        let mut subdirs = Vec::new();
        for entry in fs::read_dir(&veh_root)? {
            let p = entry?.path().join("vehicles.ron");
            if p.is_file() {
                subdirs.push(p);
            }
        }
        subdirs.sort();
        for p in subdirs {
            let parent = p.parent().unwrap();
            let vdoc = read_ron_value(&p)?;
            let filtered: Vec<(String, Value)> = vdoc
                .as_obj()
                .unwrap_or(&[])
                .iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "source" | "models" | "textures" | "geometries" | "collision"
                    )
                })
                .cloned()
                .collect();
            vehicles.push(Value::Arr(vec![
                Value::Str(parent.file_name().unwrap().to_string_lossy().into_owned()),
                Value::Obj(filtered),
                collisions(&vdoc, parent)?,
            ]));
        }
    }

    let (saber, missing) = saber_inputs(assets)?;

    let common_cls = common.get("classes").and_then(Value::as_arr).unwrap_or(&[]);
    let mut components: BTreeMap<String, String> = BTreeMap::new();
    components.insert("map".into(), digest_val(&world(&doc, &folder)?)?);
    components.insert("common_classes".into(), digest_val(&classes(common_cls))?);
    components.insert(
        "map_collision".into(),
        digest_val(&collisions(&doc, &folder)?)?,
    );
    components.insert(
        "common_collision".into(),
        digest_val(&collisions(&common, &common_dir)?)?,
    );
    components.insert(
        "map_blast_spheres".into(),
        digest_val(&model_spheres(&doc, &folder)?)?,
    );
    components.insert(
        "common_blast_spheres".into(),
        digest_val(&model_spheres(&common, &common_dir)?)?,
    );
    components.insert(
        "class_definitions".into(),
        digest_val(&Value::Arr(class_defs_arr))?,
    );
    components.insert(
        "map_class_definitions".into(),
        digest_val(&class_defs(&folder.join("classes.ron"))?)?,
    );
    components.insert("missions".into(), digest_val(&Value::Arr(missions_arr))?);
    components.insert("terrain_playable".into(), digest_sorted(&terr.playable)?);
    components.insert(
        "terrain_query_frame".into(),
        digest_sorted(&terr.query_frame)?,
    );
    components.insert(
        "vehicles".into(),
        digest_val(&Value::Arr(vehicles.clone()))?,
    );
    components.insert("saber_inputs".into(), digest_sorted(&saber)?);

    let top_sha = digest_sorted(&components)?;
    let terrain_all_sha = digest_sorted(&terr.grid)?;

    Ok(FingerprintDoc {
        algorithm: "sha256".into(),
        complete: missing.is_empty(),
        components,
        counts: FingerprintCounts {
            boundary_paths: terr.boundary_paths,
            class_files: definitions.len() as i64,
            missions: mission_paths.len() as i64,
            playable_vertices: terr.playable_vertices,
            query_offset_x: terr.query_frame.query_offset_x,
            query_offset_z: terr.query_frame.query_offset_z,
            query_size: terr.query_frame.query_size,
            query_unit: terr.query_frame.query_unit,
            vehicle_files: vehicles.len() as i64,
            vertices: terr.vertices,
        },
        coverage: "conservative_baked_gameplay_inputs_v1".into(),
        map: key.into(),
        missing_inputs: missing,
        schema: SCHEMA,
        sha256: top_sha,
        source_game: game,
        terrain_all_sha256: terrain_all_sha,
    })
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!("Usage: cargo xtask alignment fingerprint ASSETS MISSIONS MAP [--out FILE]");
        return Ok(0);
    }
    let out_path = match a.value("--out") {
        Ok(v) => v.map(PathBuf::from),
        Err(_) => {
            eprintln!("world fingerprint: --out requires a path");
            return Ok(2);
        }
    };
    let pos = match a.positional(3, "ASSETS MISSIONS MAP") {
        Ok(p) => p,
        Err(_) => {
            eprintln!("world fingerprint: expected ASSETS MISSIONS MAP");
            return Ok(2);
        }
    };
    match fingerprint(Path::new(&pos[0]), Path::new(&pos[1]), &pos[2]) {
        Ok(res) => {
            let text = format!("{}\n", json::to_string(&res, Style::indent(2).sorted())?);
            if let Some(p) = out_path {
                if let Some(parent) = p.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(p, text)?;
            } else {
                print!("{text}");
            }
            Ok(0)
        }
        Err(e) => {
            eprintln!("world fingerprint: {e}");
            Ok(2)
        }
    }
}
