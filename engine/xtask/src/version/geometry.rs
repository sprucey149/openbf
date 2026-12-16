//! Names/numbers-only geometry census using the shipped LVL schemas.
//!
//! No vertices, polygons, height grids or key streams are returned in census
//! rows: SHA-256 fingerprints identify decoded numeric streams.

use crate::json::{self, Style};
use crate::util::repo_root;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeometryError(pub String);

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for GeometryError {}

/// Numeric value preserving int vs float spelling, with numeric equality (1 == 1.0).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NumVal {
    Int(i64),
    Float(f64),
}

impl NumVal {
    pub fn as_f64(self) -> f64 {
        match self {
            NumVal::Int(i) => i as f64,
            NumVal::Float(f) => f,
        }
    }
}

impl PartialEq for NumVal {
    fn eq(&self, other: &Self) -> bool {
        match (*self, *other) {
            (NumVal::Int(a), NumVal::Int(b)) => a == b,
            (NumVal::Float(a), NumVal::Float(b)) => a == b,
            (NumVal::Int(a), NumVal::Float(b)) => (a as f64) == b,
            (NumVal::Float(a), NumVal::Int(b)) => a == (b as f64),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollisionRow {
    pub bounds: Vec<f64>,
    pub fan_triangles: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub name: String,
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<i64>,
    pub polygons: i64,
    pub positions_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<i64>>,
    pub surface_sha256: String,
    pub topology_sha256: String,
    pub vertex_set_sha256: String,
    pub vertices: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrimitiveRow {
    pub dimensions: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub kind: i64,
    pub mask: i64,
    pub mask_own: i64,
    pub model: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<i64>,
    pub parent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<i64>>,
    pub transform: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldRow {
    pub class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<i64>,
    pub kind: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<i64>,
    pub properties: Vec<(i64, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec<f64>>,
    pub transform: Vec<f64>,
    pub world: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainRow {
    // Leading underscore sorts before lowercase ASCII keys.
    #[serde(default, rename = "_samples", skip_serializing_if = "Option::is_none")]
    pub samples_data: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutters: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutters_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_unit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_scale: Option<f64>,
    pub heightfield: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heights_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_height: Option<f64>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<i64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimRoot {
    pub crc: i64,
    pub delta: Vec<f64>,
    pub name: String,
    pub samples: i64,
    pub translations_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimationRow {
    pub bank: String,
    pub bones: i64,
    pub duration_seconds: NumVal,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub frames: i64,
    pub name: String,
    pub name_crc: i64,
    pub name_resolution: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<i64>,
    pub roots: Vec<AnimRoot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<i64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteRow {
    pub bytes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<i64>>,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GeometrySection {
    #[serde(default)]
    pub animations: Vec<AnimationRow>,
    #[serde(default)]
    pub collision: Vec<CollisionRow>,
    #[serde(default)]
    pub primitives: Vec<PrimitiveRow>,
    #[serde(default)]
    pub routes: Vec<RouteRow>,
    #[serde(default)]
    pub terrain: Vec<TerrainRow>,
    #[serde(default)]
    pub world: Vec<WorldRow>,
}

pub enum ParsedGeometry {
    Animations(Vec<AnimationRow>),
    Collision(Vec<CollisionRow>),
    Primitives(Vec<PrimitiveRow>),
    Routes(Vec<RouteRow>),
    Terrain(Vec<TerrainRow>),
    World(Vec<WorldRow>),
}

fn hex_digest(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn fingerprint(buf: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(buf);
    hex_digest(&h.finalize())
}

pub fn digest_f32s(values: impl IntoIterator<Item = f32>) -> String {
    let mut h = Sha256::new();
    for v in values {
        h.update(v.to_le_bytes());
    }
    hex_digest(&h.finalize())
}

pub type ChunkSlice<'a> = ([u8; 4], &'a [u8]);

pub fn chunks(buf: &[u8], clipped_tail: bool) -> Result<Vec<ChunkSlice<'_>>, GeometryError> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= buf.len() {
        let tag: [u8; 4] = buf[at..at + 4].try_into().unwrap();
        let size = u32::from_le_bytes(buf[at + 4..at + 8].try_into().unwrap()) as usize;
        let end = at + 8 + size;
        if end > buf.len() && !clipped_tail {
            return Err(GeometryError("truncated chunk".into()));
        }
        out.push((tag, &buf[at + 8..end.min(buf.len())]));
        at = (end + 3) & !3;
    }
    if !clipped_tail && at < buf.len() && buf[at..].iter().any(|&b| b != 0) {
        return Err(GeometryError("nonzero trailing bytes".into()));
    }
    Ok(out)
}

pub fn child<'a>(buf: &'a [u8], tag: &[u8; 4]) -> Result<Option<&'a [u8]>, GeometryError> {
    for (t, body) in chunks(buf, false)? {
        if &t == tag {
            return Ok(Some(body));
        }
    }
    Ok(None)
}

pub fn name(buf: Option<&[u8]>) -> Result<String, GeometryError> {
    let Some(buf) = buf else {
        return Err(GeometryError("missing terminated name".into()));
    };
    let Some(nul) = buf.iter().position(|&b| b == 0) else {
        return Err(GeometryError("missing terminated name".into()));
    };
    let raw = &buf[..nul];
    if !raw.is_ascii() {
        return Err(GeometryError("non-ascii name".into()));
    }
    let value = std::str::from_utf8(raw).map_err(|_| GeometryError("invalid name".into()))?;
    if value.bytes().any(|b| b < 32) {
        return Err(GeometryError("invalid name".into()));
    }
    Ok(value.to_ascii_lowercase())
}

pub fn floats(buf: &[u8], count: Option<usize>) -> Result<Vec<f32>, GeometryError> {
    let n = match count {
        Some(c) => {
            if buf.len() < c * 4 {
                return Err(GeometryError("truncated float array".into()));
            }
            c
        }
        None => {
            if !buf.len().is_multiple_of(4) {
                return Err(GeometryError("unaligned float array".into()));
            }
            buf.len() / 4
        }
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let x = f32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap());
        if !x.is_finite() {
            return Err(GeometryError("nonfinite number".into()));
        }
        out.push(if x == 0.0 { 0.0 } else { x });
    }
    Ok(out)
}

fn to_f64s(vals: &[f32]) -> Vec<f64> {
    vals.iter().map(|&v| f64::from(v)).collect()
}

#[derive(Clone, Copy, Debug)]
struct OrdF32(f32);

impl PartialEq for OrdF32 {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for OrdF32 {}

impl PartialOrd for OrdF32 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrdF32 {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct OrdF64(pub f64);

impl PartialEq for OrdF64 {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for OrdF64 {}

impl PartialOrd for OrdF64 {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for OrdF64 {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

pub fn surface_digest(points: &[[f32; 3]], polys: &[Vec<usize>]) -> String {
    let mut canonical: Vec<Vec<[OrdF32; 3]>> = Vec::with_capacity(polys.len());
    for poly in polys {
        let corners: Vec<[OrdF32; 3]> = poly
            .iter()
            .map(|&i| {
                let p = points[i];
                [OrdF32(p[0]), OrdF32(p[1]), OrdF32(p[2])]
            })
            .collect();
        let start = if corners.is_empty() {
            0
        } else {
            let mut best = 0usize;
            for idx in 1..corners.len() {
                if corners[idx] < corners[best] {
                    best = idx;
                }
            }
            best
        };
        let mut rotated = Vec::with_capacity(corners.len());
        rotated.extend_from_slice(&corners[start..]);
        rotated.extend_from_slice(&corners[..start]);
        canonical.push(rotated);
    }
    canonical.sort();
    digest_f32s(
        canonical
            .iter()
            .flat_map(|c| c.iter())
            .flat_map(|p| [p[0].0, p[1].0, p[2].0]),
    )
}

pub fn parse_collision(buf: &[u8]) -> Result<Vec<CollisionRow>, GeometryError> {
    let Some(info) = child(buf, b"INFO")? else {
        return Err(GeometryError("collision INFO must be 40 bytes".into()));
    };
    if info.len() != 40 {
        return Err(GeometryError("collision INFO must be 40 bytes".into()));
    }
    let vertices = u32::from_le_bytes(info[0..4].try_into().unwrap()) as usize;
    let nodes = u32::from_le_bytes(info[4..8].try_into().unwrap()) as usize;
    let leaves = u32::from_le_bytes(info[8..12].try_into().unwrap()) as usize;
    let indices = u32::from_le_bytes(info[12..16].try_into().unwrap()) as usize;
    let Some(pos) = child(buf, b"POSI")? else {
        return Err(GeometryError("collision vertex count".into()));
    };
    if pos.len() != vertices * 12 {
        return Err(GeometryError("collision vertex count".into()));
    }
    let xyz = floats(pos, None)?;
    let Some(tree) = child(buf, b"TREE")? else {
        return Err(GeometryError("collision TREE absent".into()));
    };
    let mut polys: Vec<Vec<usize>> = Vec::new();
    let mut nn = 0usize;
    for (tag, payload) in chunks(tree, false)? {
        if tag == *b"NODE" {
            nn += 1;
        } else if tag == *b"LEAF" {
            if payload.is_empty() || payload.len() != 7 + usize::from(payload[0]) * 2 {
                return Err(GeometryError("collision LEAF size".into()));
            }
            let count = usize::from(payload[0]);
            let mut poly = Vec::with_capacity(count);
            for i in 0..count {
                let idx =
                    u16::from_le_bytes(payload[7 + i * 2..7 + (i + 1) * 2].try_into().unwrap())
                        as usize;
                if idx >= vertices {
                    return Err(GeometryError("collision index outside vertices".into()));
                }
                poly.push(idx);
            }
            polys.push(poly);
        }
    }
    let idx_sum: usize = polys.iter().map(Vec::len).sum();
    if (nn, polys.len(), idx_sum) != (nodes, leaves, indices) {
        return Err(GeometryError("collision tree counts".into()));
    }
    let mut topology = Vec::new();
    for p in &polys {
        topology.extend_from_slice(&(p.len() as u32).to_le_bytes());
        for &idx in p {
            topology.extend_from_slice(&(idx as u16).to_le_bytes());
        }
    }
    let mut points = Vec::with_capacity(vertices);
    let mut unique_points: BTreeSet<[OrdF32; 3]> = BTreeSet::new();
    for i in 0..vertices {
        let pt = [xyz[i * 3], xyz[i * 3 + 1], xyz[i * 3 + 2]];
        points.push(pt);
        unique_points.insert([OrdF32(pt[0]), OrdF32(pt[1]), OrdF32(pt[2])]);
    }
    let fan_triangles: usize = polys.iter().map(|p| p.len().saturating_sub(2)).sum();
    let bounds = floats(&info[16..], None)?;

    Ok(vec![CollisionRow {
        bounds: to_f64s(&bounds),
        fan_triangles: fan_triangles as i64,
        file: None,
        name: name(child(buf, b"NAME")?)?,
        node: name(Some(child(buf, b"NODE")?.unwrap_or(b"\0")))?,
        ordinal: None,
        polygons: leaves as i64,
        positions_sha256: digest_f32s(xyz.iter().copied()),
        scope: None,
        surface_sha256: surface_digest(&points, &polys),
        topology_sha256: fingerprint(&topology),
        vertex_set_sha256: digest_f32s(unique_points.iter().flat_map(|p| [p[0].0, p[1].0, p[2].0])),
        vertices: vertices as i64,
    }])
}

#[allow(dead_code)]
pub fn collision_positions(buf: &[u8]) -> Result<(String, String, Vec<[f32; 3]>), GeometryError> {
    let Some(pos) = child(buf, b"POSI")? else {
        return Err(GeometryError("collision vertex count".into()));
    };
    if !pos.len().is_multiple_of(12) {
        return Err(GeometryError("collision vertex count".into()));
    }
    let xyz = floats(pos, None)?;
    let pts = xyz.as_chunks::<3>().0.to_vec();
    Ok((
        name(child(buf, b"NAME")?)?,
        name(Some(child(buf, b"NODE")?.unwrap_or(b"\0")))?,
        pts,
    ))
}

pub fn parse_primitives(buf: &[u8]) -> Result<Vec<PrimitiveRow>, GeometryError> {
    let Some(info) = child(buf, b"INFO")? else {
        return Err(GeometryError("missing terminated name".into()));
    };
    let model = name(Some(info))?;
    let end = info.iter().position(|&b| b == 0).unwrap() + 1;
    if end + 4 > info.len() {
        return Err(GeometryError("truncated primitive INFO".into()));
    }
    let count = u32::from_le_bytes(info[end..end + 4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    let mut pending: Option<PrimitiveRow> = None;
    let mut mask = 0u8;
    for (tag, p) in chunks(buf, false)? {
        if tag == *b"NAME" {
            if pending.is_some() {
                return Err(GeometryError("unfinished primitive".into()));
            }
            pending = Some(PrimitiveRow {
                dimensions: Vec::new(),
                file: None,
                kind: 0,
                mask: 0,
                mask_own: 0,
                model: model.clone(),
                name: name(Some(p))?,
                ordinal: None,
                parent: String::new(),
                scope: None,
                transform: vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            });
        } else if tag == *b"MASK" {
            let Some(row) = pending.as_mut() else {
                return Err(GeometryError("primitive mask".into()));
            };
            if p.len() != 1 {
                return Err(GeometryError("primitive mask".into()));
            }
            mask = p[0];
            row.mask_own = 1;
        } else if tag == *b"PRNT" {
            if let Some(row) = pending.as_mut() {
                row.parent = name(Some(p))?;
            }
        } else if tag == *b"XFRM" {
            if let Some(row) = pending.as_mut() {
                if p.len() != 48 {
                    return Err(GeometryError("primitive transform".into()));
                }
                row.transform = to_f64s(&floats(p, None)?);
            }
        } else if tag == *b"DATA" {
            let Some(mut row) = pending.take() else {
                return Err(GeometryError("primitive DATA".into()));
            };
            if p.len() != 16 {
                return Err(GeometryError("primitive DATA".into()));
            }
            let kind = u32::from_le_bytes(p[0..4].try_into().unwrap());
            let dims = floats(&p[4..], None)?;
            row.kind = i64::from(kind);
            row.dimensions = to_f64s(&dims);
            row.mask = i64::from(mask);
            out.push(row);
        }
    }
    if pending.is_some() || out.len() != count {
        return Err(GeometryError("primitive count".into()));
    }
    Ok(out)
}

pub fn parse_world(buf: &[u8]) -> Result<Vec<WorldRow>, GeometryError> {
    let world_name = name(child(buf, b"NAME")?)?;
    let mut out = Vec::new();
    for (tag, rec) in chunks(buf, false)? {
        if !matches!(&tag, b"inst" | b"regn" | b"Hint" | b"BARR") {
            continue;
        }
        let Some(info) = child(rec, b"INFO")? else {
            return Err(GeometryError("world record INFO absent".into()));
        };
        let Some(xfrm) = child(info, b"XFRM")? else {
            return Err(GeometryError("world record transform".into()));
        };
        if xfrm.len() != 48 {
            return Err(GeometryError("world record transform".into()));
        }
        let mut props = Vec::new();
        for (pt, pv) in chunks(rec, false)? {
            if pt == *b"PROP" {
                if pv.len() < 5 || !pv[4..].contains(&0) {
                    return Err(GeometryError("world property".into()));
                }
                let key = u32::from_le_bytes(pv[0..4].try_into().unwrap());
                let nul = pv[4..].iter().position(|&b| b == 0).unwrap();
                props.push((i64::from(key), fingerprint(&pv[4..4 + nul])));
            }
        }
        let size = match child(info, b"SIZE")? {
            Some(s) => Some(to_f64s(&floats(s, Some(3))?)),
            None => None,
        };
        let flags = if tag == *b"BARR" {
            let flag = child(info, b"FLAG")?.unwrap_or(&[0; 4]);
            if flag.len() < 4 {
                return Err(GeometryError("short BARR FLAG".into()));
            }
            Some(i64::from(u32::from_le_bytes(
                flag[0..4].try_into().unwrap(),
            )))
        } else {
            None
        };
        out.push(WorldRow {
            class: name(Some(child(info, b"TYPE")?.unwrap_or(b"\0")))?,
            file: None,
            flags,
            kind: std::str::from_utf8(&tag).unwrap().to_string(),
            name: name(Some(child(info, b"NAME")?.unwrap_or(b"\0")))?,
            ordinal: None,
            properties: props,
            scope: None,
            size,
            transform: to_f64s(&floats(xfrm, None)?),
            world: world_name.clone(),
        });
    }
    Ok(out)
}

pub fn rle(buf: &[u8], expected: usize) -> Result<Vec<u8>, GeometryError> {
    let mut out = Vec::with_capacity(expected);
    let mut at = 0usize;
    while at < buf.len() {
        let c = buf[at];
        at += 1;
        let n = usize::from(c & 127) + 1;
        let is_run = (c & 128) != 0;
        let used = if is_run { 1 } else { n };
        if at + used > buf.len() || out.len() + n > expected {
            return Err(GeometryError("height RLE bounds".into()));
        }
        if is_run {
            let val = buf[at];
            out.resize(out.len() + n, val);
        } else {
            out.extend_from_slice(&buf[at..at + n]);
        }
        at += used;
    }
    if out.len() != expected {
        return Err(GeometryError("height RLE count".into()));
    }
    Ok(out)
}

pub fn parse_terrain(buf: &[u8], retain_samples: bool) -> Result<Vec<TerrainRow>, GeometryError> {
    let title = name(child(buf, b"NAME")?)?;
    let info = child(buf, b"INFO")?;
    let hgt = child(buf, b"HGT8")?;
    if info.is_none() && hgt.is_none() {
        return Ok(vec![TerrainRow {
            samples_data: None,
            cutters: None,
            cutters_sha256: None,
            file: None,
            grid_size: None,
            grid_unit: None,
            height_scale: None,
            heightfield: 0,
            heights_sha256: None,
            max_height: None,
            min_height: None,
            name: title,
            ordinal: None,
            samples: None,
            scope: None,
        }]);
    }
    let (Some(info), Some(hgt)) = (info, hgt) else {
        return Err(GeometryError("unsupported terrain height layout".into()));
    };
    if info.len() < 28 {
        return Err(GeometryError("unsupported terrain height layout".into()));
    }
    let hdr = floats(&info[..16], None)?;
    let (unit, scale) = (hdr[0], hdr[1]);
    let n = usize::from(u16::from_le_bytes(info[16..18].try_into().unwrap()));
    if n == 0 || !n.is_multiple_of(16) || n > 1024 {
        return Err(GeometryError("terrain grid size".into()));
    }
    let h8 = rle(hgt, n * n)?;
    let Some(hexp) = child(buf, b"HEXP")? else {
        return Err(GeometryError("terrain HEXP size".into()));
    };
    if hexp.len() != (n * n / 256) * 8 {
        return Err(GeometryError("terrain HEXP size".into()));
    }
    let patches_per_row = n / 16;
    let mut ys = Vec::with_capacity(n * n);
    let scale_f64 = f64::from(scale);
    for z in 0..n {
        for x in 0..n {
            let patch = (x >> 4) + (z >> 4) * patches_per_row;
            let shift = hexp[patch * 8];
            if shift > 24 {
                return Err(GeometryError("terrain shift".into()));
            }
            let offset = i16::from_le_bytes(hexp[patch * 8 + 2..patch * 8 + 4].try_into().unwrap());
            let sample = i64::from(h8[(x & 15) + ((z & 15) << 4) + (patch << 8)]);
            let raw = (sample << shift) + i64::from(offset);
            let y = (raw as f64 * scale_f64) as f32;
            ys.push(if y == 0.0 { 0.0 } else { y });
        }
    }
    let cuts = child(buf, b"CUTS")?.unwrap_or(&[]);
    let mut cut_count = 0usize;
    let mut cutter_values: Vec<f32> = Vec::new();
    for (t, rec) in chunks(cuts, false)? {
        if t != *b"CUTR" {
            continue;
        }
        cut_count += 1;
        let ci = child(rec, b"INFO")?;
        let planes = child(rec, b"PLNS")?;
        let (Some(ci), Some(planes)) = (ci, planes) else {
            return Err(GeometryError("terrain cutter metadata".into()));
        };
        if ci.len() < 20 {
            return Err(GeometryError("terrain cutter metadata".into()));
        }
        let count = u32::from_le_bytes(ci[0..4].try_into().unwrap()) as usize;
        if planes.len() != count * 16 {
            return Err(GeometryError("terrain cutter plane count".into()));
        }
        cutter_values.push(count as f32);
        cutter_values.extend(floats(&ci[4..20], None)?);
        cutter_values.extend(floats(planes, None)?);
    }
    let min_h = ys.iter().copied().fold(f32::INFINITY, f32::min);
    let max_h = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    Ok(vec![TerrainRow {
        samples_data: retain_samples.then(|| to_f64s(&ys)),
        cutters: Some(cut_count as i64),
        cutters_sha256: Some(digest_f32s(cutter_values.iter().copied())),
        file: None,
        grid_size: Some(n as i64),
        grid_unit: Some(f64::from(unit)),
        height_scale: Some(f64::from(scale)),
        heightfield: 1,
        heights_sha256: Some(digest_f32s(ys.iter().copied())),
        max_height: Some(f64::from(max_h)),
        min_height: Some(f64::from(min_h)),
        name: title,
        ordinal: None,
        samples: Some((n * n) as i64),
        scope: None,
    }])
}

pub fn crc32_lower(s: &str) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for b in s.to_ascii_lowercase().bytes() {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            if (crc & 0x8000_0000) != 0 {
                crc = (crc << 1) ^ 0x04C1_1DB7;
            } else {
                crc <<= 1;
            }
        }
    }
    !crc
}

pub fn stream(buf: &[u8], off: usize, count: usize) -> Result<Vec<i16>, GeometryError> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if off + 2 > buf.len() {
        return Err(GeometryError("animation stream start".into()));
    }
    let mut value = i16::from_le_bytes(buf[off..off + 2].try_into().unwrap());
    let mut at = off + 2;
    let mut out = Vec::with_capacity(count);
    out.push(value);
    while out.len() < count {
        if at >= buf.len() {
            return Err(GeometryError("animation stream truncated".into()));
        }
        let op = buf[at];
        at += 1;
        if op == 128 {
            if at >= buf.len() || buf[at] == 0 {
                return Err(GeometryError("animation hold".into()));
            }
            let n = usize::from(buf[at]).min(count - out.len());
            out.resize(out.len() + n, value);
            at += 1;
        } else if op == 129 {
            if at + 2 > buf.len() {
                return Err(GeometryError("animation absolute".into()));
            }
            value = i16::from_le_bytes(buf[at..at + 2].try_into().unwrap());
            at += 2;
            out.push(value);
        } else {
            let delta = op as i8;
            value = value.wrapping_add(i16::from(delta));
            out.push(value);
        }
    }
    Ok(out)
}

pub fn root_name(crc: u32) -> Option<&'static str> {
    static ROOTS: OnceLock<[(u32, &'static str); 3]> = OnceLock::new();
    let table = ROOTS.get_or_init(|| {
        [
            (crc32_lower("bone_root"), "bone_root"),
            (crc32_lower("DummyRoot"), "DummyRoot"),
            (crc32_lower("root"), "root"),
        ]
    });
    table.iter().find_map(|&(c, n)| (c == crc).then_some(n))
}

fn collect_files_with_ext(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_files_with_ext(&p, exts, out);
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
        {
            out.push(p);
        }
    }
}

pub fn known_animation_names() -> &'static BTreeMap<u32, String> {
    static CACHE: OnceLock<BTreeMap<u32, String>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let root = repo_root();
        let mut paths = Vec::new();
        for rel in [
            "engine/crates/bake/src",
            "engine/crates/manifest/src",
            "engine/crates/bake/tests/data",
        ] {
            collect_files_with_ext(&root.join(rel), &["rs", "json"], &mut paths);
        }
        if let Ok(entries) = std::fs::read_dir(root.join("analysis")) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(fname) = p.file_name().and_then(|n| n.to_str()) {
                    if fname.ends_with(".md")
                        && (fname.starts_with("re-anim") || fname.starts_with("re-soldier-anim"))
                    {
                        paths.push(p);
                    }
                }
            }
        }
        let re = Regex::new(r#"["'`]([A-Za-z0-9_]+)["'`]"#).unwrap();
        let mut candidates: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
        for path in paths {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for cap in re.captures_iter(&text) {
                let token = cap[1].to_ascii_lowercase();
                candidates
                    .entry(crc32_lower(&token))
                    .or_default()
                    .insert(token);
            }
        }
        candidates
            .into_iter()
            .filter_map(|(crc, mut names)| {
                (names.len() == 1).then(|| (crc, names.pop_first().unwrap()))
            })
            .collect()
    })
}

pub fn animation_registry_digest() -> String {
    let mut names: Vec<&str> = known_animation_names()
        .values()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    fingerprint(names.join("\n").as_bytes())
}

pub fn parse_animations(buf: &[u8], game: &str) -> Result<Vec<AnimationRow>, GeometryError> {
    let bank = name(child(buf, b"NAME")?)?;
    let Some(data) = child(buf, b"BIN_")? else {
        return Err(GeometryError("unsupported animation bank header".into()));
    };
    if data.len() < 24 || &data[..4] != b"SMNA" {
        return Err(GeometryError("unsupported animation bank header".into()));
    }
    let version = u32::from_le_bytes(data[8..12].try_into().unwrap());
    let tracks = u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
    let tada_size = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
    let count = usize::from(u16::from_le_bytes(data[20..22].try_into().unwrap()));
    if version != 8 {
        return Err(GeometryError("unsupported animation version".into()));
    }
    let mut mina: &[u8] = &[];
    let mut tnja: &[u8] = &[];
    let mut tada: &[u8] = &[];
    for (tag, payload) in chunks(&data[24..], true)? {
        match &tag {
            b"MINA" => mina = payload,
            b"TNJA" => tnja = payload,
            b"TADA" => tada = payload,
            _ => {}
        }
    }
    if mina.len() < count * 16 || tnja.len() < tracks * 48 || tada.len() < tada_size {
        return Err(GeometryError("animation section size".into()));
    }
    let tada = &tada[..tada_size];
    let known = known_animation_names();
    let mut out = Vec::with_capacity(count);
    let mut first = 0usize;
    for k in 0..count {
        let base_off = k * 16;
        let mask = u64::from_le_bytes(mina[base_off..base_off + 8].try_into().unwrap());
        let crc = u32::from_le_bytes(mina[base_off + 8..base_off + 12].try_into().unwrap());
        let frames = usize::from(u16::from_le_bytes(
            mina[base_off + 12..base_off + 14].try_into().unwrap(),
        ));
        let bones = usize::from(u16::from_le_bytes(
            mina[base_off + 14..base_off + 16].try_into().unwrap(),
        ));
        if first + bones > tracks {
            return Err(GeometryError("animation track count".into()));
        }
        let mut roots = Vec::new();
        for j in 0..bones {
            let rec = &tnja[(first + j) * 48..(first + j + 1) * 48];
            let bone = u32::from_le_bytes(rec[0..4].try_into().unwrap());
            let Some(rname) = root_name(bone) else {
                continue;
            };
            let offsets = [
                u32::from_le_bytes(rec[20..24].try_into().unwrap()) as usize,
                u32::from_le_bytes(rec[24..28].try_into().unwrap()) as usize,
                u32::from_le_bytes(rec[28..32].try_into().unwrap()) as usize,
            ];
            let base_v = floats(&rec[32..44], None)?;
            let base = [base_v[0], base_v[1], base_v[2]];
            let scale = floats(&rec[44..48], None)?[0];
            let scale_f64 = f64::from(scale);
            let positions: Vec<[f32; 3]> = if j < 64 && (mask & (1u64 << j)) != 0 {
                let chans = [
                    stream(tada, offsets[0], frames)?,
                    stream(tada, offsets[1], frames)?,
                    stream(tada, offsets[2], frames)?,
                ];
                (0..frames)
                    .map(|f| {
                        let mut p = [0.0f32; 3];
                        for a in 0..3 {
                            let scaled = (scale_f64 * f64::from(chans[a][f])) as f32;
                            p[a] = (f64::from(base[a]) + f64::from(scaled)) as f32;
                        }
                        p
                    })
                    .collect()
            } else {
                vec![base; frames]
            };
            let delta = if let (Some(first_p), Some(last_p)) = (positions.first(), positions.last())
            {
                [
                    (f64::from(last_p[0]) - f64::from(first_p[0])) as f32,
                    (f64::from(last_p[1]) - f64::from(first_p[1])) as f32,
                    (f64::from(last_p[2]) - f64::from(first_p[2])) as f32,
                ]
            } else {
                [0.0, 0.0, 0.0]
            };
            roots.push(AnimRoot {
                crc: i64::from(bone),
                delta: to_f64s(&delta),
                name: rname.to_string(),
                samples: frames as i64,
                translations_sha256: digest_f32s(positions.iter().flat_map(|p| [p[0], p[1], p[2]])),
            });
        }
        let resolved = known.get(&crc);
        let duration_seconds = if frames == 0 {
            NumVal::Int(0)
        } else {
            let num = frames as i64 - i64::from(game == "bf2");
            NumVal::Float(num as f64 / 30.0)
        };
        out.push(AnimationRow {
            bank: bank.clone(),
            bones: bones as i64,
            duration_seconds,
            file: None,
            frames: frames as i64,
            name: resolved.cloned().unwrap_or_else(|| "NM".into()),
            name_crc: i64::from(crc),
            name_resolution: if resolved.is_some() {
                "source_crc_match".into()
            } else {
                "NM".into()
            },
            ordinal: None,
            roots,
            scope: None,
        });
        first += bones;
    }
    if first != tracks {
        return Err(GeometryError("animation summed tracks".into()));
    }
    Ok(out)
}

pub fn parse_route(tag: &[u8; 4], buf: &[u8]) -> Vec<RouteRow> {
    vec![RouteRow {
        bytes: buf.len() as i64,
        file: None,
        name: std::str::from_utf8(tag).unwrap().to_string(),
        ordinal: None,
        scope: None,
        sha256: fingerprint(buf),
    }]
}

pub fn parse_resource(
    tag: &[u8; 4],
    payload: &[u8],
    game: &str,
) -> Result<Option<ParsedGeometry>, GeometryError> {
    match tag {
        b"zaa_" => Ok(Some(ParsedGeometry::Animations(parse_animations(
            payload, game,
        )?))),
        b"plan" | b"plnp" | b"path" | b"PATH" => {
            Ok(Some(ParsedGeometry::Routes(parse_route(tag, payload))))
        }
        b"coll" => Ok(Some(ParsedGeometry::Collision(parse_collision(payload)?))),
        b"prim" => Ok(Some(ParsedGeometry::Primitives(parse_primitives(payload)?))),
        b"wrld" => Ok(Some(ParsedGeometry::World(parse_world(payload)?))),
        b"tern" => Ok(Some(ParsedGeometry::Terrain(parse_terrain(
            payload, false,
        )?))),
        _ => Ok(None),
    }
}

#[path = "geometry_compare.rs"]
mod compare;
pub use compare::*;
