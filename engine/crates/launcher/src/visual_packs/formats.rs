//! Payload checks for texture packs: strict JSON, native KTX2 textures and
//! rigid GLB meshes. Same rules as the old scripts/visual_pack_formats.py,
//! plus the BC7 KTX2 the launcher writes for HD packs (see hd.rs).
//!
//! JSON values compare the way the Python checker compares them (1 == 1.0,
//! true == 1), so a pack accepted there is accepted here.

use anyhow::{anyhow, bail, ensure, Result};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

pub const KTX_MAGIC: &[u8; 12] = b"\xabKTX 20\xbb\r\n\x1a\n";
/// The renderer asks wgpu for its default 2D texture limit.
pub const MAX_KTX_EDGE: u32 = 8192;

// ---------- strict JSON ----------

/// Parse JSON text, refusing duplicate keys (Python json with a unique-key hook).
pub fn json_text(text: &str) -> Result<Value> {
    let mut de = serde_json::Deserializer::from_str(text);
    let value = Strict.deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// Parse JSON bytes. Like Python's json.loads on bytes, a UTF-8 BOM is skipped.
pub fn json_bytes(raw: &[u8]) -> Result<Value> {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    json_text(std::str::from_utf8(raw)?)
}

struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::from(v))
    }
    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(v)
            .map(Value::Number)
            .ok_or_else(|| E::custom(format!("invalid JSON number {v}")))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(Strict)? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if out.contains_key(&key) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate JSON key {key:?}"
                )));
            }
            let value = map.next_value_seed(Strict)?;
            out.insert(key, value);
        }
        Ok(Value::Object(out))
    }
}

// ---------- Python value semantics ----------

#[derive(Clone, Copy)]
enum Num {
    Int(i128),
    Float(f64),
}

fn num(v: &Value) -> Option<Num> {
    match v {
        Value::Bool(b) => Some(Num::Int(*b as i128)),
        Value::Number(n) => Some(if let Some(i) = n.as_i64() {
            Num::Int(i as i128)
        } else if let Some(u) = n.as_u64() {
            Num::Int(u as i128)
        } else {
            Num::Float(n.as_f64().unwrap_or(f64::NAN))
        }),
        _ => None,
    }
}

fn num_eq(a: Num, b: Num) -> bool {
    match (a, b) {
        (Num::Int(x), Num::Int(y)) => x == y,
        (Num::Float(x), Num::Float(y)) => x == y,
        (Num::Int(i), Num::Float(f)) | (Num::Float(f), Num::Int(i)) => {
            f.is_finite() && f.fract() == 0.0 && f.abs() < 1e38 && f as i128 == i
        }
    }
}

/// Python == on JSON values: numbers by value, bools as 0 and 1.
pub fn py_eq(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (num(a), num(b)) {
        return num_eq(x, y);
    }
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| py_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| py_eq(v, w)))
        }
        _ => false,
    }
}

/// Python dict.get comparison: a missing key is None, unequal to anything present.
pub fn py_eq_opt(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => py_eq(x, y),
        _ => false,
    }
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(_) => !num(v).is_some_and(|n| num_eq(n, Num::Int(0))),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn eq_int(v: &Value, want: i128) -> bool {
    num(v).is_some_and(|n| num_eq(n, Num::Int(want)))
}

fn eq_str(v: &Value, want: &str) -> bool {
    v.as_str() == Some(want)
}

/// A JSON int (not bool, not float), as Python's `type(v) is int`.
pub fn strict_int(v: &Value) -> Option<i128> {
    match v {
        Value::Number(n) if n.is_i64() || n.is_u64() => {
            n.as_i64().map(i128::from).or(n.as_u64().map(i128::from))
        }
        _ => None,
    }
}

// ---------- KTX2 ----------

/// A validated native texture.
pub struct Ktx2 {
    pub size: (u32, u32),
    /// Every alpha sample of every mip, level by level.
    pub alpha: Vec<Vec<u8>>,
    pub dfd: Vec<u8>,
    /// BC7 blocks (written by the launcher for HD packs), not RGBA8.
    pub bc7: bool,
}

fn u32_at(raw: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(raw[at..at + 4].try_into().unwrap())
}

fn u64_at(raw: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(raw[at..at + 8].try_into().unwrap())
}

fn channel(i: usize, channel: u8) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..2].copy_from_slice(&((i * 8) as u16).to_le_bytes());
    out[2] = 7;
    out[3] = channel;
    out[12..16].copy_from_slice(&255u32.to_le_bytes());
    out
}

/// Check the RGBA8 sRGB descriptor the bake writes.
fn rgba8_dfd(dfd: &[u8]) -> Result<()> {
    let head_ok = u32_at(dfd, 0) == 92
        && u32_at(dfd, 4) == 0
        && u16::from_le_bytes([dfd[8], dfd[9]]) == 2
        && u16::from_le_bytes([dfd[10], dfd[11]]) == 88;
    if !head_ok || dfd[12..28] != [1, 1, 2, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0] {
        bail!("KTX2 must describe straight-alpha RGBA8 sRGB / BT709");
    }
    for (i, c) in [0u8, 1, 2, 15].into_iter().enumerate() {
        if dfd[28 + i * 16..44 + i * 16] != channel(i, c) {
            bail!("unsupported KTX2 channel descriptor");
        }
    }
    Ok(())
}

/// Accept the runtime's RGBA8 sRGB, 2D, full mip chain bake format, or
/// BC7 sRGB in the layout the launcher writes for HD packs (whole 4x4
/// blocks at the top level, the same full chain).
pub fn ktx2(raw: &[u8]) -> Result<Ktx2> {
    if raw.len() < 80 || &raw[..12] != KTX_MAGIC {
        bail!("invalid KTX2 header");
    }
    let h: Vec<u32> = (0..9).map(|i| u32_at(raw, 12 + i * 4)).collect();
    let (fmt, unit, w, hgt, depth, layers, faces, levels, compression) =
        (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], h[8]);
    let bc7 = fmt == super::hd::VK_BC7_SRGB;
    if !(fmt == 43 || bc7) || (unit, depth, layers, faces, compression) != (1, 0, 0, 1, 0) {
        bail!("KTX2 must be uncompressed 2D RGBA8 sRGB (vkFormat 43) or BC7 sRGB (vkFormat 146), one face, no layers");
    }
    if !(0 < w && w <= MAX_KTX_EDGE && 0 < hgt && hgt <= MAX_KTX_EDGE) {
        bail!("KTX2 dimensions must be between 1 and {MAX_KTX_EDGE} pixels");
    }
    if bc7 && !(w % 4 == 0 && hgt % 4 == 0) {
        bail!("BC7 KTX2 must be whole 4x4 blocks at the top level");
    }
    if levels != 32 - w.max(hgt).leading_zeros() {
        bail!("KTX2 needs a complete mip chain");
    }
    let (doff, dlen, koff, klen) = (
        u32_at(raw, 48) as u128,
        u32_at(raw, 52) as u128,
        u32_at(raw, 56) as u128,
        u32_at(raw, 60) as u128,
    );
    let (soff, slen) = (u64_at(raw, 64) as u128, u64_at(raw, 72) as u128);
    let len = raw.len() as u128;
    let end = 80 + levels as u128 * 24;
    let want_dlen = if bc7 { 44 } else { 92 };
    if end > len || dlen != want_dlen || doff < end || doff + dlen > len {
        bail!("invalid KTX2 data format descriptor");
    }
    let dfd = &raw[doff as usize..(doff + dlen) as usize];
    if bc7 {
        if dfd != super::hd::bc7_dfd() {
            bail!("KTX2 must describe straight-alpha BC7 sRGB / BT709");
        }
    } else {
        rgba8_dfd(dfd)?;
    }
    if klen != 0 || slen != 0 || soff != 0 || !(koff == 0 || koff == doff + dlen) {
        bail!("KTX2 orientation/swizzle metadata or supercompression is unsupported; use native bake layout");
    }
    let mut spans = vec![(0u128, end), (doff, doff + dlen)];
    let mut alpha = Vec::with_capacity(levels as usize);
    for level in 0..levels {
        let at = 80 + level as usize * 24;
        let (off, length, unpacked) = (
            u64_at(raw, at) as u128,
            u64_at(raw, at + 8) as u128,
            u64_at(raw, at + 16) as u128,
        );
        let (lw, lh) = ((w >> level).max(1), (hgt >> level).max(1));
        let (expected, align, what) = if bc7 {
            (super::hd::level_bytes(lw, lh) as u128, 16, "BC7")
        } else {
            (lw as u128 * lh as u128 * 4, 4, "RGBA8")
        };
        if length != expected || unpacked != expected || off % align != 0 || off + length > len {
            bail!("invalid KTX2 mip {level}: expected {expected} {what} bytes");
        }
        spans.push((off, off + length));
        let bytes = &raw[off as usize..(off + length) as usize];
        let pixels = if bc7 {
            std::borrow::Cow::Owned(super::hd::decode_level(bytes, lw, lh))
        } else {
            std::borrow::Cow::Borrowed(bytes)
        };
        alpha.push(pixels.iter().skip(3).step_by(4).copied().collect());
    }
    spans.sort();
    if spans.windows(2).any(|p| p[0].1 > p[1].0) {
        bail!("overlapping KTX2 sections");
    }
    Ok(Ktx2 {
        size: (w, hgt),
        alpha,
        dfd: dfd.to_vec(),
        bc7,
    })
}

/// Primaries, transfer and alpha flags: what the colours mean, whatever
/// the storage (RGBA8 or BC7).
fn colour(t: &Ktx2) -> &[u8] {
    &t.dfd[13..16]
}

/// A replacement keeps aspect and color meaning; an alpha texture keeps its
/// size and every alpha sample at every mip.
pub fn compatible_texture(stock: &Ktx2, replacement: &Ktx2) -> Result<()> {
    let (w, h) = stock.size;
    let (rw, rh) = replacement.size;
    if w as u64 * rh as u64 != rw as u64 * h as u64 || colour(stock) != colour(replacement) {
        bail!("KTX2 replacement must preserve aspect ratio and color/alpha interpretation");
    }
    let opaque = |t: &Ktx2| t.alpha.iter().all(|a| a.iter().all(|&x| x == 255));
    if !(opaque(stock) && opaque(replacement))
        && (stock.size != replacement.size || stock.alpha != replacement.alpha)
    {
        bail!("nonopaque KTX2 must preserve dimensions and every mip alpha sample");
    }
    Ok(())
}

// ---------- GLB ----------

/// A validated rigid mesh: its JSON and position bounds.
pub struct Glb {
    pub doc: Value,
    pub bounds: [[f64; 3]; 2],
}

fn obj(v: &Value) -> Result<&Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| anyhow!("GLB JSON entry must be an object"))
}

/// `doc.get(key, [])` used as a list.
fn list<'a>(doc: &'a Map<String, Value>, key: &str) -> Result<&'a [Value]> {
    match doc.get(key) {
        None => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => bail!("GLB {key} must be an array"),
    }
}

fn integer(v: Option<&Value>) -> Result<u128> {
    match v.and_then(strict_int) {
        Some(i) if i >= 0 => Ok(i as u128),
        _ => bail!("invalid GLB nonnegative integer"),
    }
}

fn row<'a>(rows: &'a [Value], index: Option<&Value>) -> Result<&'a Value> {
    let index = integer(index)?;
    rows.get(usize::try_from(index).unwrap_or(usize::MAX))
        .ok_or_else(|| anyhow!("out-of-range GLB index"))
}

/// Decoded accessor values: `count` rows of `width` numbers.
struct Decoded {
    width: usize,
    values: Vec<f64>,
}

impl Decoded {
    fn len(&self) -> usize {
        self.values.len() / self.width
    }
    fn get(&self, i: usize, c: usize) -> f64 {
        self.values[i * self.width + c]
    }
}

const COMPONENT_TYPES: [(i128, usize); 4] = [(5121, 1), (5123, 2), (5125, 4), (5126, 4)];

fn component(v: Option<&Value>) -> Option<(i128, usize)> {
    let v = v?;
    COMPONENT_TYPES
        .into_iter()
        .find(|(code, _)| eq_int(v, *code))
}

fn components(v: Option<&Value>) -> Option<usize> {
    match v?.as_str()? {
        "SCALAR" => Some(1),
        "VEC2" => Some(2),
        "VEC3" => Some(3),
        "VEC4" => Some(4),
        _ => None,
    }
}

struct GlbReader<'a> {
    binary: &'a [u8],
    views: &'a [Value],
    accessors: &'a [Value],
    decoded: Vec<Option<Decoded>>,
}

impl GlbReader<'_> {
    fn accessor(&mut self, index: Option<&Value>) -> Result<usize> {
        let index = integer(index)?;
        let i = usize::try_from(index).unwrap_or(usize::MAX);
        if i < self.decoded.len() && self.decoded[i].is_some() {
            return Ok(i);
        }
        let a = obj(row(self.accessors, index_value(index).as_ref())?)?;
        if a.contains_key("sparse") || a.contains_key("extensions") {
            bail!("GLB sparse/extended accessors are unsupported");
        }
        let view = obj(row(self.views, a.get("bufferView"))?)?;
        let (Some(n), Some((code, size))) =
            (components(a.get("type")), component(a.get("componentType")))
        else {
            bail!("unsupported GLB accessor type");
        };
        let width = n * size;
        let stride = match view.get("byteStride") {
            None => width as u128,
            v => integer(v)?,
        };
        let offset = match a.get("byteOffset") {
            None => 0,
            v => integer(v)?,
        };
        let count = integer(a.get("count"))?;
        let view_len = integer(view.get("byteLength"))?;
        if count == 0
            || stride < width as u128
            || offset + (count - 1) * stride + width as u128 > view_len
        {
            bail!("GLB accessor exceeds its view or is empty");
        }
        let view_off = match view.get("byteOffset") {
            None => 0,
            v => integer(v)?,
        };
        let mut values = Vec::with_capacity((count as usize).saturating_mul(n));
        for k in 0..count {
            let base = view_off + offset + k * stride;
            for c in 0..n {
                let at = (base + (c * size) as u128) as usize;
                let bytes = self
                    .binary
                    .get(at..at + size)
                    .ok_or_else(|| anyhow!("GLB accessor reads past the binary chunk"))?;
                let v = match code {
                    5121 => bytes[0] as f64,
                    5123 => u16::from_le_bytes([bytes[0], bytes[1]]) as f64,
                    5125 => u32::from_le_bytes(bytes.try_into().unwrap()) as f64,
                    _ => f32::from_le_bytes(bytes.try_into().unwrap()) as f64,
                };
                if !v.is_finite() {
                    bail!("nonfinite GLB vertex data");
                }
                values.push(v);
            }
        }
        if self.decoded.len() <= i {
            self.decoded.resize_with(i + 1, || None);
        }
        self.decoded[i] = Some(Decoded { width: n, values });
        Ok(i)
    }

    fn values(&self, i: usize) -> &Decoded {
        self.decoded[i].as_ref().unwrap()
    }
}

fn index_value(i: u128) -> Option<Value> {
    u64::try_from(i).ok().map(Value::from)
}

/// Validate a self-contained, rigid triangle mesh and every binary range it reads.
pub fn glb(raw: &[u8]) -> Result<Glb> {
    let len = raw.len();
    if len < 28 || &raw[..4] != b"glTF" || u32_at(raw, 4) != 2 || u32_at(raw, 8) as usize != len {
        bail!("invalid GLB header");
    }
    let length = u32_at(raw, 12) as usize;
    let at = 20 + length;
    if &raw[16..20] != b"JSON" || !length.is_multiple_of(4) || at + 8 > len {
        bail!("invalid GLB JSON chunk");
    }
    let doc = json_bytes(&raw[20..at])?;
    let size = u32_at(raw, at) as usize;
    let binary = &raw[at + 8..];
    if &raw[at + 4..at + 8] != b"BIN\0" || size != binary.len() || !size.is_multiple_of(4) {
        bail!("invalid GLB binary chunk");
    }
    let d = doc
        .as_object()
        .ok_or_else(|| anyhow!("GLB must be glTF 2.0"))?;
    let version = match d.get("asset") {
        None => None,
        Some(Value::Object(a)) => a.get("version"),
        Some(_) => bail!("GLB asset must be an object"),
    };
    if !version.is_some_and(|v| eq_str(v, "2.0")) {
        bail!("GLB must be glTF 2.0");
    }
    let banned = [
        "skins",
        "animations",
        "images",
        "textures",
        "samplers",
        "extensionsUsed",
        "extensionsRequired",
        "extensions",
    ];
    if banned.iter().any(|k| d.get(*k).is_some_and(truthy)) {
        bail!("GLB skins, animations, embedded images and extensions are unsupported; use baked material bindings");
    }
    let buffers = list(d, "buffers")?;
    let buffer_len = match buffers {
        [Value::Object(b)] if b.len() == 1 => b.get("byteLength").and_then(strict_int),
        _ => None,
    };
    let Some(buffer_len) = buffer_len.filter(|bl| {
        let slack = size as i128 - bl;
        (0..=3).contains(&slack)
    }) else {
        bail!("GLB must use one internal buffer without external references");
    };
    let views = list(d, "bufferViews")?;
    for view in views {
        let view = obj(view)?;
        if !view.get("buffer").is_some_and(|b| eq_int(b, 0)) || view.contains_key("extensions") {
            bail!("GLB external buffers/extensions are unsupported");
        }
        let off = match view.get("byteOffset") {
            None => 0,
            v => integer(v)?,
        };
        let length = integer(view.get("byteLength"))?;
        if (off + length) as i128 > buffer_len {
            bail!("GLB buffer view exceeds binary buffer");
        }
    }
    let accessors = list(d, "accessors")?;
    let mut r = GlbReader {
        binary,
        views,
        accessors,
        decoded: Vec::new(),
    };
    for index in 0..accessors.len() {
        r.accessor(Some(&Value::from(index as u64)))?;
    }
    let meshes = list(d, "meshes")?;
    let mesh = match meshes {
        [m] => obj(m)?,
        _ => bail!("GLB needs one static mesh with draw primitives"),
    };
    if !mesh.get("primitives").is_some_and(truthy) {
        bail!("GLB needs one static mesh with draw primitives");
    }
    if mesh
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "extras" | "primitives"))
    {
        bail!("GLB morph targets or mesh extensions are unsupported");
    }
    let materials = list(d, "materials")?;
    let prims = mesh["primitives"]
        .as_array()
        .ok_or_else(|| anyhow!("GLB primitives must be an array"))?;
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for prim in prims {
        let prim = obj(prim)?;
        if prim
            .keys()
            .any(|k| !matches!(k.as_str(), "attributes" | "indices" | "material" | "mode"))
            || !prim.get("mode").is_none_or(|m| eq_int(m, 4))
        {
            bail!("GLB requires indexed triangles without morph targets/extensions");
        }
        let attrs = prim
            .get("attributes")
            .ok_or_else(|| anyhow!("GLB primitive has no attributes"))?;
        let attrs = obj(attrs)?;
        let allowed = ["POSITION", "NORMAL", "TEXCOORD_0", "COLOR_0"];
        if attrs.keys().any(|k| !allowed.contains(&k.as_str()))
            || !["POSITION", "NORMAL", "TEXCOORD_0"]
                .iter()
                .all(|k| attrs.contains_key(*k))
        {
            bail!("GLB requires rigid POSITION, NORMAL and TEXCOORD_0 attributes");
        }
        let p = r.accessor(attrs.get("POSITION"))?;
        let count = r.values(p).len();
        {
            let pv = r.values(p);
            for i in 0..count {
                for c in 0..3 {
                    // A non-VEC3 POSITION fails the shape check below.
                    if c < pv.width {
                        lo[c] = lo[c].min(pv.get(i, c));
                        hi[c] = hi[c].max(pv.get(i, c));
                    }
                }
            }
        }
        for (key, index) in attrs {
            let a = obj(row(accessors, Some(index))?)?;
            let k = r.accessor(Some(index))?;
            let expected = match key.as_str() {
                "POSITION" | "NORMAL" => Some("VEC3"),
                "TEXCOORD_0" => Some("VEC2"),
                _ => None,
            };
            let bad_shape = expected.is_some_and(|t| {
                !a.get("type").is_some_and(|v| eq_str(v, t))
                    || !a.get("componentType").is_some_and(|v| eq_int(v, 5126))
                    || a.get("normalized").is_some_and(truthy)
            });
            if r.values(k).len() != count || bad_shape {
                bail!("invalid GLB attribute shape/type");
            }
            if key == "COLOR_0" {
                let t = a.get("type");
                let vec4 = t.is_some_and(|v| eq_str(v, "VEC4"));
                let ct = component(a.get("componentType")).map(|c| c.0);
                if !(vec4 || t.is_some_and(|v| eq_str(v, "VEC3")))
                    || !matches!(ct, Some(5121 | 5123 | 5126))
                {
                    bail!("invalid GLB vertex colors");
                }
                if vec4 {
                    let full = match ct {
                        Some(5121) => 255.0,
                        Some(5123) => 65535.0,
                        _ => 1.0,
                    };
                    let colors = r.values(k);
                    if (0..colors.len()).any(|i| colors.get(i, 3) != full) {
                        bail!("static GLB requires opaque vertex alpha");
                    }
                }
            }
        }
        let ix = obj(row(accessors, prim.get("indices"))?)?;
        let ik = r.accessor(prim.get("indices"))?;
        let indices = r.values(ik);
        let ix_ok = ix.get("type").is_some_and(|v| eq_str(v, "SCALAR"))
            && matches!(
                component(ix.get("componentType")).map(|c| c.0),
                Some(5121 | 5123 | 5125)
            )
            && !ix.get("normalized").is_some_and(truthy)
            && indices.len().is_multiple_of(3)
            && (0..indices.len()).all(|i| indices.get(i, 0) < count as f64);
        if !ix_ok {
            bail!("invalid GLB triangle indices");
        }
        let mat = obj(row(materials, prim.get("material"))?)?;
        let opaque = mat.get("alphaMode").is_none_or(|m| eq_str(m, "OPAQUE"));
        if !opaque || !mat.get("name").is_some_and(truthy) {
            bail!("first static GLB scope requires named opaque material bindings");
        }
    }
    ensure!(
        lo[0].is_finite(),
        "GLB needs one static mesh with draw primitives"
    );
    Ok(Glb {
        doc,
        bounds: [lo, hi],
    })
}

/// The replacement keeps the stock nodes, scenes, materials, mesh name and
/// extras, ordered material bindings and bounds.
pub fn compatible_mesh(stock: &Glb, replacement: &Glb) -> Result<()> {
    let (a, b) = (obj(&stock.doc)?, obj(&replacement.doc)?);
    for key in ["nodes", "scenes", "scene", "materials"] {
        if !py_eq_opt(a.get(key), b.get(key)) {
            bail!("GLB must preserve baked {key} exactly (including material names and render extras)");
        }
    }
    let am = obj(&a["meshes"][0])?;
    let bm = obj(&b["meshes"][0])?;
    if !py_eq_opt(am.get("extras"), bm.get("extras")) || !py_eq_opt(am.get("name"), bm.get("name"))
    {
        bail!("GLB must preserve mesh name and gameplay/culling extras (sphere, vis_top)");
    }
    let (ap, bp) = (
        am["primitives"].as_array().unwrap(),
        bm["primitives"].as_array().unwrap(),
    );
    if ap.len() != bp.len()
        || ap
            .iter()
            .zip(bp)
            .any(|(x, y)| !py_eq_opt(x.get("material"), y.get("material")))
    {
        bail!("GLB must preserve ordered primitive material bindings");
    }
    let extras = match am.get("extras") {
        None => None,
        Some(Value::Object(e)) => Some(e),
        Some(_) => bail!("GLB mesh extras must be an object"),
    };
    if let Some(e) = extras {
        if e.get("contact_surface").is_some_and(truthy)
            || e.keys().any(|k| k.starts_with("render_grid"))
        {
            bail!("GLB contact surfaces and render terrain are excluded");
        }
    }
    let far = (0..2)
        .any(|i| (0..3).any(|c| (stock.bounds[i][c] - replacement.bounds[i][c]).abs() > 1e-6));
    if far {
        bail!("static GLB must preserve original bounds within 0.000001 metres");
    }
    Ok(())
}

// ---------- colour grades ----------

/// A pack's grade: UTF-8 .cube text, a 3D LUT of side 2 to 64, read
/// strictly (extensions::look::parse_cube).
pub fn cube(raw: &[u8]) -> Result<extensions::look::Cube> {
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let text = std::str::from_utf8(raw).map_err(|_| anyhow!("a .cube file must be UTF-8 text"))?;
    extensions::look::parse_cube(text)
}
