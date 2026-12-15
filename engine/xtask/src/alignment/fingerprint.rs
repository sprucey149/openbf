//! Hash baked gameplay inputs, independently of texture/asset resolution
//! (port of scripts/world_fingerprint.py).
//!
//! Lives in xtask (not crates/bake) because fingerprinting hashes inputs across
//! multiple bake groups, missions/, side_<game>/vehicles/, side_bf2/heroes.ron,
//! and classes/*.ron for CI/alignment gates; player binaries never read it.

use crate::gameplay::table::presentation_hashes;
use crate::version::census::property_value;
use crate::version::py_json::PyJson;
use crate::version::terrain_play::in_polygon;
use anyhow::{bail, Result};
use mungefs::fnv1a_lowercase;
use regex::Regex;
use sha2::{Digest, Sha256};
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

pub fn digest(value: &PyJson) -> Result<String> {
    let text = value.dumps_sorted_compact()?;
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    Ok(format!("{:x}", h.finalize()))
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

/// Parse RON into PyJson preserving insertion order (ObjOrd) and exact Python
/// float-key formatting so sha256 digests match scripts/world_fingerprint.py.
pub fn parse_ron_pyjson(text: &str) -> Result<PyJson> {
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

fn ron_key_str(val: &PyJson) -> Result<String> {
    match val {
        PyJson::Str(s) => Ok(s.clone()),
        PyJson::Float(_) => val.dumps_compact(),
        PyJson::Int(n) => Ok(n.to_string()),
        PyJson::Bool(b) => Ok(if *b { "true" } else { "false" }.to_string()),
        PyJson::Null => Ok("null".to_string()),
        _ => Ok(String::new()),
    }
}

fn parse_ron_val(tokens: &[RonTok], pos: &mut usize) -> Result<PyJson> {
    if *pos >= tokens.len() {
        bail!("RON: unexpected end of input");
    }
    let tok = tokens[*pos].clone();
    *pos += 1;
    match tok {
        RonTok::Str(s) => Ok(PyJson::Str(s)),
        RonTok::Num(n) => Ok(PyJson::Float(n)),
        RonTok::Ident(v) => {
            if v == "true" {
                return Ok(PyJson::Bool(true));
            }
            if v == "false" {
                return Ok(PyJson::Bool(false));
            }
            if v == "None" {
                return Ok(PyJson::Null);
            }
            if tokens.get(*pos) == Some(&RonTok::Punct('(')) {
                *pos += 1;
                let body = parse_ron_seq(tokens, pos, ')')?;
                if v == "Some" {
                    if let PyJson::Arr(mut items) = body {
                        if items.len() == 1 {
                            return Ok(items.pop().unwrap());
                        }
                        return Ok(PyJson::ObjOrd(vec![(v, PyJson::Arr(items))]));
                    }
                }
                return Ok(PyJson::ObjOrd(vec![(v, body)]));
            }
            Ok(PyJson::Str(v))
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

fn parse_ron_seq(tokens: &[RonTok], pos: &mut usize, end: char) -> Result<PyJson> {
    let mut items = Vec::new();
    let mut fields: Vec<(String, PyJson)> = Vec::new();
    let mut set_field = |k: String, v: PyJson| {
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
        Ok(PyJson::ObjOrd(fields))
    } else {
        Ok(PyJson::Arr(items))
    }
}

pub fn read_ron(path: &Path) -> Result<PyJson> {
    if !path.is_file() {
        bail!("required gameplay input missing: {}", path.display());
    }
    let text = fs::read_to_string(path)?;
    parse_ron_pyjson(&text)
}

pub fn obj_entries(val: &PyJson) -> Option<Vec<(&str, &PyJson)>> {
    match val {
        PyJson::Obj(m) => Some(m.iter().map(|(k, v)| (k.as_str(), v)).collect()),
        PyJson::ObjOrd(v) => Some(v.iter().map(|(k, v)| (k.as_str(), v)).collect()),
        _ => None,
    }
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

pub struct GlbDoc {
    pub doc: PyJson,
    pub binary: Vec<u8>,
}

impl GlbDoc {
    pub fn read(path: &Path) -> Result<Self> {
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
        let doc = PyJson::parse(doc_str)?;
        let start = 20 + size;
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

    pub fn accessor_json(&self, index: usize) -> Result<Vec<PyJson>> {
        let accessors = self
            .doc
            .get("accessors")
            .and_then(|v| v.as_arr())
            .ok_or_else(|| anyhow::anyhow!("missing GLB accessors"))?;
        let a = accessors
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("accessor index out of range"))?;
        if a.get("sparse").is_some() {
            bail!("sparse gameplay accessor is unsupported");
        }
        let bv_idx = a
            .get("bufferView")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| anyhow::anyhow!("missing bufferView"))? as usize;
        let bvs = self
            .doc
            .get("bufferViews")
            .and_then(|v| v.as_arr())
            .ok_or_else(|| anyhow::anyhow!("missing bufferViews"))?;
        let view = bvs
            .get(bv_idx)
            .ok_or_else(|| anyhow::anyhow!("bufferView index out of range"))?;
        if view.get("buffer").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
            bail!("external gameplay buffer is unsupported");
        }
        let n: usize = match a.get("type").and_then(|v| v.as_str()).unwrap_or("") {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            other => bail!("unsupported accessor type: {other}"),
        };
        let comp = a
            .get("componentType")
            .and_then(|v| v.as_i64())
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
            .and_then(|v| v.as_i64())
            .map(|v| v as usize)
            .unwrap_or(width);
        let at = view.get("byteOffset").and_then(|v| v.as_i64()).unwrap_or(0) as usize
            + a.get("byteOffset").and_then(|v| v.as_i64()).unwrap_or(0) as usize;
        let count = a
            .get("count")
            .and_then(|v| v.as_i64())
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
                    5121 => PyJson::Int(i64::from(self.binary[off])),
                    5123 => PyJson::Int(i64::from(u16::from_le_bytes(
                        self.binary[off..off + 2].try_into().unwrap(),
                    ))),
                    5125 => PyJson::Int(i64::from(u32::from_le_bytes(
                        self.binary[off..off + 4].try_into().unwrap(),
                    ))),
                    5126 => PyJson::Float(f64::from(f32::from_le_bytes(
                        self.binary[off..off + 4].try_into().unwrap(),
                    ))),
                    _ => unreachable!(),
                };
                row.push(val);
            }
            out.push(PyJson::Arr(row));
        }
        Ok(out)
    }

    pub fn accessor_vec3(&self, index: usize) -> Result<Vec<[f64; 3]>> {
        let rows = self.accessor_json(index)?;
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
        let rows = self.accessor_json(index)?;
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
    let glb = GlbDoc::read(path)?;
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for mesh in glb
        .doc
        .get("meshes")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        for p in mesh
            .get("primitives")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            if p.get("mode").and_then(|v| v.as_i64()).unwrap_or(4) != 4 {
                bail!("gameplay GLB must contain triangles");
            }
            let pos_acc = p
                .get("attributes")
                .and_then(|a| a.get("POSITION"))
                .and_then(|v| v.as_i64())
                .ok_or_else(|| anyhow::anyhow!("missing POSITION attribute"))?
                as usize;
            let vertices = glb.accessor_vec3(pos_acc)?;
            let base = positions.len() as u32;
            let ix: Vec<u32> = if let Some(idx_acc) = p.get("indices").and_then(|v| v.as_i64()) {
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

pub fn model_spheres(doc: &PyJson, folder: &Path) -> Result<PyJson> {
    let mut out = Vec::new();
    for geometry in doc
        .get("geometries")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        let model = geometry
            .get("model")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("geometry missing model"))?;
        let name = geometry.get("name").cloned().unwrap_or(PyJson::Null);
        let path = safe_child(folder, &format!("models/{model}.glb"))?;
        let glb = GlbDoc::read(&path)?;
        let mut sphere = PyJson::Null;
        for mesh in glb
            .doc
            .get("meshes")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            if let Some(s) = mesh.get("extras").and_then(|e| e.get("sphere")) {
                sphere = s.clone();
            }
        }
        out.push(PyJson::Arr(vec![
            name,
            PyJson::Str(model.to_string()),
            sphere,
        ]));
    }
    Ok(PyJson::Arr(out))
}

pub fn pose_hash(path: &Path) -> Result<String> {
    let glb = GlbDoc::read(path)?;
    let keep = [
        "name",
        "matrix",
        "rotation",
        "translation",
        "scale",
        "children",
    ];
    let mut nodes = Vec::new();
    for node in glb.doc.get("nodes").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        if let Some(m) = node.as_obj() {
            let mut filtered = BTreeMap::new();
            for (k, v) in m {
                if keep.contains(&k.as_str()) {
                    filtered.insert(k.clone(), v.clone());
                }
            }
            nodes.push(PyJson::Obj(filtered));
        }
    }
    let mut skins = Vec::new();
    for skin in glb.doc.get("skins").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        if let Some(m) = skin.as_obj() {
            let mut out_skin = BTreeMap::new();
            for (k, v) in m {
                if k == "inverseBindMatrices" {
                    let idx = v.as_i64().unwrap_or(0) as usize;
                    out_skin.insert(k.clone(), PyJson::Arr(glb.accessor_json(idx)?));
                } else {
                    out_skin.insert(k.clone(), v.clone());
                }
            }
            skins.push(PyJson::Obj(out_skin));
        }
    }
    let mut animations = Vec::new();
    for anim in glb
        .doc
        .get("animations")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        let mut samplers = Vec::new();
        for row in anim.get("samplers").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            if let Some(m) = row.as_obj() {
                let mut out_s = BTreeMap::new();
                for (k, v) in m {
                    if k == "input" || k == "output" {
                        let idx = v.as_i64().unwrap_or(0) as usize;
                        out_s.insert(k.clone(), PyJson::Arr(glb.accessor_json(idx)?));
                    } else {
                        out_s.insert(k.clone(), v.clone());
                    }
                }
                samplers.push(PyJson::Obj(out_s));
            }
        }
        animations.push(PyJson::obj([
            ("name", anim.get("name").cloned().unwrap_or(PyJson::Null)),
            (
                "channels",
                anim.get("channels")
                    .cloned()
                    .unwrap_or_else(|| PyJson::Arr(Vec::new())),
            ),
            ("samplers", PyJson::Arr(samplers)),
        ]));
    }
    digest(&PyJson::obj([
        ("nodes", PyJson::Arr(nodes)),
        ("skins", PyJson::Arr(skins)),
        ("animations", PyJson::Arr(animations)),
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

pub fn saber_inputs(assets: &Path) -> Result<(PyJson, Vec<String>)> {
    let side = assets.join("side_bf2");
    let hero_path = side.join("heroes.ron");
    if !hero_path.is_file() {
        return Ok((
            PyJson::Arr(Vec::new()),
            vec!["side_bf2/heroes.ron".to_string()],
        ));
    }
    let heroes = read_ron(&hero_path)?;
    let hero_rows = heroes.get("heroes").and_then(|v| v.as_arr()).unwrap_or(&[]);
    let geometries: BTreeSet<String> = hero_rows
        .iter()
        .filter_map(|r| r.get("geometry").and_then(|v| v.as_str()))
        .map(|s| s.to_string())
        .collect();
    let mut missing: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<PyJson> = vec![PyJson::Arr(vec![
        PyJson::Str("heroes.ron".to_string()),
        PyJson::Str(digest(&heroes)?),
    ])];
    for geom in &geometries {
        let body = side.join("soldiers").join(format!("{geom}.glb"));
        if !body.is_file() {
            missing.insert(
                body.strip_prefix(assets)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            continue;
        }
        out.push(PyJson::Arr(vec![
            PyJson::Str(
                body.strip_prefix(assets)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            ),
            PyJson::Str(pose_hash(&body)?),
        ]));
        for suffix in ["sets.ron", "motion.ron"] {
            let p = side.join("soldiers").join(format!("{geom}.{suffix}"));
            if !p.is_file() {
                missing.insert(
                    p.strip_prefix(assets)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    let mut definitions: HashMap<String, PyJson> = HashMap::new();
    for path in sorted_ron_files(&assets.join("classes"), Some("bf2_"), ".ron") {
        let list = read_ron(&path)?;
        for row in list.as_arr().unwrap_or(&[]) {
            if let Some(nm) = row.get("name").and_then(|v| v.as_str()) {
                definitions
                    .entry(nm.to_ascii_lowercase())
                    .or_insert_with(|| row.clone());
            }
        }
    }
    let chain = |start: &str| -> Vec<&PyJson> {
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
                .and_then(|v| v.as_str())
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
        let cls = hero.get("class").and_then(|v| v.as_str()).unwrap_or("");
        let ancestors = chain(cls);
        if ancestors.is_empty() {
            missing.insert(format!("hero_class:{cls}"));
            continue;
        }
        let mut weapons = Vec::new();
        for row in &ancestors {
            for prop in row.get("props").and_then(|v| v.as_arr()).unwrap_or(&[]) {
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
                for prop in row.get("props").and_then(|v| v.as_arr()).unwrap_or(&[]) {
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
        let geom = hero.get("geometry").and_then(|v| v.as_str()).unwrap_or("");
        let combo = side.join("soldiers").join(format!("{geom}.combos.ron"));
        if has_combo && !combo.is_file() {
            missing.insert(
                combo
                    .strip_prefix(assets)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    for model in heroes
        .get("weapons")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        if let Some(m) = model.as_str() {
            let nodes = side.join("weapons").join(format!("{m}.nodes.ron"));
            if !nodes.is_file() {
                missing.insert(
                    nodes
                        .strip_prefix(assets)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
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
            out.push(PyJson::Arr(vec![
                PyJson::Str(
                    p.strip_prefix(assets)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                ),
                PyJson::Str(digest(&read_ron(&p)?)?),
            ]));
        }
    }
    Ok((PyJson::Arr(out), missing.into_iter().collect()))
}

pub fn classes(rows: &[PyJson]) -> PyJson {
    let out: Vec<PyJson> = rows
        .iter()
        .map(|row| match obj_entries(row) {
            Some(m) => {
                let mut f = BTreeMap::new();
                for (k, v) in m {
                    if !CLASS_VISUAL.contains(&k) {
                        f.insert(k.to_string(), v.clone());
                    }
                }
                PyJson::Obj(f)
            }
            None => row.clone(),
        })
        .collect();
    PyJson::Arr(out)
}

pub fn world(doc: &PyJson, folder: &Path) -> Result<PyJson> {
    let mut out = BTreeMap::new();
    if let Some(m) = obj_entries(doc) {
        let map: HashMap<&str, &PyJson> = m.into_iter().collect();
        for &key in MAP_FIELDS {
            if let Some(v) = map.get(key) {
                out.insert(key.to_string(), (*v).clone());
            }
        }
    }
    let cls_rows = doc.get("classes").and_then(|v| v.as_arr()).unwrap_or(&[]);
    out.insert("classes".to_string(), classes(cls_rows));
    let mut nav_sidecars = Vec::new();
    fn collect_sidecars(val: Option<&PyJson>, folder: &Path, out: &mut Vec<PyJson>) -> Result<()> {
        let Some(val) = val else { return Ok(()) };
        if let Some(entries) = obj_entries(val) {
            for (k, child) in entries {
                if (k == "routes" || k == "records") && child.as_str().is_some() {
                    let p = safe_child(folder, child.as_str().unwrap())?;
                    let mut h = Sha256::new();
                    h.update(fs::read(&p)?);
                    out.push(PyJson::Arr(vec![
                        PyJson::Str(k.to_string()),
                        PyJson::Str(format!("{:x}", h.finalize())),
                    ]));
                } else {
                    collect_sidecars(Some(child), folder, out)?;
                }
            }
        } else if let PyJson::Arr(arr) = val {
            for child in arr {
                collect_sidecars(Some(child), folder, out)?;
            }
        }
        Ok(())
    }
    collect_sidecars(doc.get("nav"), folder, &mut nav_sidecars)?;
    collect_sidecars(doc.get("layers"), folder, &mut nav_sidecars)?;
    out.insert("nav_sidecars".to_string(), PyJson::Arr(nav_sidecars));
    Ok(PyJson::Obj(out))
}

pub fn collisions(doc: &PyJson, folder: &Path) -> Result<PyJson> {
    let mut out: Vec<(String, PyJson)> = Vec::new();
    for row in doc.get("collision").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        let mut entry = BTreeMap::new();
        if let Some(m) = obj_entries(row) {
            for (k, v) in m {
                if k != "glb" && k != "node" {
                    entry.insert(k.to_string(), v.clone());
                }
            }
        }
        let prims: Vec<PyJson> = row
            .get("prims")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
            .iter()
            .map(|p| match obj_entries(p) {
                Some(pm) => {
                    let mut fp = BTreeMap::new();
                    for (k, v) in pm {
                        if k != "mask_own" {
                            fp.insert(k.to_string(), v.clone());
                        }
                    }
                    PyJson::Obj(fp)
                }
                None => p.clone(),
            })
            .collect();
        entry.insert("prims".to_string(), PyJson::Arr(prims));
        let mesh = match row
            .get("glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(rel) => {
                let (pos, idx) = glb_geometry(&safe_child(folder, rel)?)?;
                let pos_j = PyJson::Arr(
                    pos.into_iter()
                        .map(|p| {
                            PyJson::Arr(vec![
                                PyJson::Float(p[0]),
                                PyJson::Float(p[1]),
                                PyJson::Float(p[2]),
                            ])
                        })
                        .collect(),
                );
                let idx_j =
                    PyJson::Arr(idx.into_iter().map(|i| PyJson::Int(i64::from(i))).collect());
                PyJson::Arr(vec![pos_j, idx_j])
            }
            None => PyJson::Null,
        };
        entry.insert("mesh".to_string(), mesh);
        let key = row
            .get("geometry")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        out.push((key, PyJson::Obj(entry)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(PyJson::Arr(out.into_iter().map(|(_, v)| v).collect()))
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
    pub grid: PyJson,
    pub playable: PyJson,
    pub counts: BTreeMap<String, PyJson>,
}

pub fn terrain(doc: &PyJson, folder: &Path) -> Result<TerrainFingerprint> {
    let Some(t_rel) = doc
        .get("terrain_glb")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        let mut counts = BTreeMap::new();
        counts.insert("vertices".into(), PyJson::Int(0));
        counts.insert("playable_vertices".into(), PyJson::Int(0));
        counts.insert("boundary_paths".into(), PyJson::Int(0));
        return Ok(TerrainFingerprint {
            grid: PyJson::Null,
            playable: PyJson::Null,
            counts,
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
        .filter(|v| !matches!(v, PyJson::Null));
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
    for row in doc.get("paths").and_then(|v| v.as_arr()).unwrap_or(&[]) {
        let nm = row.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let nodes = row.get("nodes").and_then(|v| v.as_arr()).unwrap_or(&[]);
        if nm.to_ascii_lowercase().starts_with("boundary") && nodes.len() >= 3 {
            let mut poly = Vec::with_capacity(nodes.len());
            for node in nodes {
                if let Some(pair) = node.as_arr() {
                    if let Some(p) = pair.first().and_then(|v| v.as_arr()) {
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
    let pt_to_json = |p: &[f64; 3]| -> PyJson {
        PyJson::Arr(vec![
            PyJson::Float(p[0]),
            PyJson::Float(p[1]),
            PyJson::Float(p[2]),
        ])
    };
    let grid_j = PyJson::Arr(grid.iter().map(pt_to_json).collect());
    let play_j = PyJson::Arr(playable_pts.iter().map(pt_to_json).collect());
    let mut counts = BTreeMap::new();
    counts.insert("vertices".into(), PyJson::Int(grid.len() as i64));
    counts.insert(
        "playable_vertices".into(),
        PyJson::Int(playable_pts.len() as i64),
    );
    counts.insert("boundary_paths".into(), PyJson::Int(polygons.len() as i64));
    counts.insert("query_size".into(), PyJson::Int(query_n as i64));
    counts.insert("query_unit".into(), PyJson::Float(unit));
    counts.insert("query_offset_x".into(), PyJson::Float(-query[0][0]));
    counts.insert("query_offset_z".into(), PyJson::Float(-query[0][2]));
    Ok(TerrainFingerprint {
        grid: grid_j,
        playable: play_j,
        counts,
    })
}

pub fn class_defs(path: &Path) -> Result<PyJson> {
    let doc = read_ron(path)?;
    let pres = presentation_hashes();
    fn filter_record(val: &PyJson, pres: &BTreeSet<u32>) -> PyJson {
        if let Some(m) = obj_entries(val) {
            let mut out = BTreeMap::new();
            for (k, v) in m {
                if k == "source" {
                    continue;
                }
                if k == "props" {
                    let props: Vec<PyJson> = v
                        .as_arr()
                        .unwrap_or(&[])
                        .iter()
                        .map(|pair| {
                            let arr = pair.as_arr().unwrap();
                            let h_val = &arr[0];
                            let s_val = arr[1].as_str().unwrap_or("");
                            let key_u32 = h_val.as_f64().unwrap_or(0.0) as u32;
                            if pres.contains(&key_u32) {
                                PyJson::Arr(vec![
                                    h_val.clone(),
                                    PyJson::obj([("presentation", PyJson::Bool(true))]),
                                ])
                            } else {
                                let parsed = property_value(key_u32, s_val);
                                let kept = match &parsed {
                                    PyJson::Str(s) if s == "NM" => PyJson::Str(s_val.to_string()),
                                    _ => parsed,
                                };
                                PyJson::Arr(vec![h_val.clone(), kept])
                            }
                        })
                        .collect();
                    out.insert(k.to_string(), PyJson::Arr(props));
                } else {
                    out.insert(k.to_string(), filter_record(v, pres));
                }
            }
            PyJson::Obj(out)
        } else if let PyJson::Arr(arr) = val {
            PyJson::Arr(arr.iter().map(|v| filter_record(v, pres)).collect())
        } else {
            val.clone()
        }
    }
    Ok(filter_record(&doc, pres))
}

pub fn fingerprint(assets: &Path, missions: &Path, key: &str) -> Result<PyJson> {
    let folder = assets.join(key);
    let doc = read_ron(&folder.join("manifest.ron"))?;
    let game = doc
        .get("source_game")
        .and_then(|v| v.as_str())
        .unwrap_or("bf1")
        .to_string();
    let common_dir = assets.join(format!("common_{game}"));
    let common = read_ron(&common_dir.join("common.ron"))?;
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
        class_defs_arr.push(PyJson::Arr(vec![PyJson::Str(nm), class_defs(p)?]));
    }
    let mut missions_arr = Vec::with_capacity(mission_paths.len());
    for p in &mission_paths {
        let nm = p.file_name().unwrap().to_string_lossy().into_owned();
        let mdoc = read_ron(p)?;
        let mut filtered = BTreeMap::new();
        if let Some(m) = obj_entries(&mdoc) {
            for (k, v) in m {
                if !matches!(k, "source" | "voice" | "music") {
                    filtered.insert(k.to_string(), v.clone());
                }
            }
        }
        missions_arr.push(PyJson::Arr(vec![PyJson::Str(nm), PyJson::Obj(filtered)]));
    }

    let terr = terrain(&doc, &folder)?;
    let mut query_frame = BTreeMap::new();
    for (k, v) in &terr.counts {
        if k.starts_with("query_") {
            query_frame.insert(k.clone(), v.clone());
        }
    }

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
            let vdoc = read_ron(&p)?;
            let mut filtered = BTreeMap::new();
            if let Some(m) = obj_entries(&vdoc) {
                for (k, v) in m {
                    if !matches!(
                        k,
                        "source" | "models" | "textures" | "geometries" | "collision"
                    ) {
                        filtered.insert(k.to_string(), v.clone());
                    }
                }
            }
            vehicles.push(PyJson::Arr(vec![
                PyJson::Str(parent.file_name().unwrap().to_string_lossy().into_owned()),
                PyJson::Obj(filtered),
                collisions(&vdoc, parent)?,
            ]));
        }
    }

    let (saber, missing) = saber_inputs(assets)?;

    let common_cls = common
        .get("classes")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[]);
    let mut sections: BTreeMap<&str, PyJson> = BTreeMap::new();
    sections.insert("map", world(&doc, &folder)?);
    sections.insert("common_classes", classes(common_cls));
    sections.insert("map_collision", collisions(&doc, &folder)?);
    sections.insert("common_collision", collisions(&common, &common_dir)?);
    sections.insert("map_blast_spheres", model_spheres(&doc, &folder)?);
    sections.insert("common_blast_spheres", model_spheres(&common, &common_dir)?);
    sections.insert("class_definitions", PyJson::Arr(class_defs_arr));
    sections.insert(
        "map_class_definitions",
        class_defs(&folder.join("classes.ron"))?,
    );
    sections.insert("missions", PyJson::Arr(missions_arr));
    sections.insert("terrain_playable", terr.playable);
    sections.insert("terrain_query_frame", PyJson::Obj(query_frame));
    sections.insert("vehicles", PyJson::Arr(vehicles.clone()));
    sections.insert("saber_inputs", saber);

    let mut hashes = BTreeMap::new();
    for (k, v) in &sections {
        hashes.insert((*k).to_string(), PyJson::Str(digest(v)?));
    }
    let hashes_j = PyJson::Obj(hashes);
    let top_sha = digest(&hashes_j)?;
    let terrain_all_sha = digest(&terr.grid)?;

    let mut counts = terr.counts;
    counts.insert("class_files".into(), PyJson::Int(definitions.len() as i64));
    counts.insert("missions".into(), PyJson::Int(mission_paths.len() as i64));
    counts.insert("vehicle_files".into(), PyJson::Int(vehicles.len() as i64));

    Ok(PyJson::obj([
        ("schema", PyJson::Int(SCHEMA)),
        ("algorithm", PyJson::Str("sha256".into())),
        ("map", PyJson::Str(key.into())),
        ("source_game", PyJson::Str(game)),
        ("sha256", PyJson::Str(top_sha)),
        ("components", hashes_j),
        ("complete", PyJson::Bool(missing.is_empty())),
        (
            "missing_inputs",
            PyJson::Arr(missing.into_iter().map(PyJson::Str).collect()),
        ),
        ("terrain_all_sha256", PyJson::Str(terrain_all_sha)),
        ("counts", PyJson::Obj(counts)),
        (
            "coverage",
            PyJson::Str("conservative_baked_gameplay_inputs_v1".into()),
        ),
    ]))
}

pub fn run(args: Vec<String>) -> Result<i32> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("Usage: cargo xtask alignment fingerprint ASSETS MISSIONS MAP [--out FILE]");
        return Ok(0);
    }
    let mut pos = Vec::new();
    let mut out_path: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--out" {
            i += 1;
            if i >= args.len() {
                eprintln!("world fingerprint: --out requires a path");
                return Ok(2);
            }
            out_path = Some(PathBuf::from(&args[i]));
        } else {
            pos.push(args[i].clone());
        }
        i += 1;
    }
    if pos.len() != 3 {
        eprintln!("world fingerprint: expected ASSETS MISSIONS MAP");
        return Ok(2);
    }
    match fingerprint(Path::new(&pos[0]), Path::new(&pos[1]), &pos[2]) {
        Ok(res) => {
            let text = format!("{}\n", res.dumps_sorted_indent2()?);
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
