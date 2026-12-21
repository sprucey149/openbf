// Stage A — merged terrain + water for "Kashyyyk MEGA" (kas_me).
//
// Builds ONE heightfield grid covering both source bakes in the pinned world
// frame, plus a merged water surface. Everything is recomputed from the
// builder's own bf1_kas2 / bf2_kas2 bakes (no shipped game data).
//
// Frame: world blender (x, y horizontal, z = height). glTF storage is Y-up:
//   blender = (gltf_x, -gltf_z, gltf_y)   [M]
// Pinned transforms (spec.json frame.pinned_transform):
//   BF1: world_bl = Rz(-45)*p_bl + (551.0008, 99.1205, 0)
//   BF2: world_bl = p_bl + (883, 0, -6)
//
// Merge rule (validated against the accepted Blender scene, where the two
// terrain meshes intersect and the visible surface is the upper envelope):
//   * BF2 footprint  -> BF2 height exactly (its grid is phase-aligned to the
//                       merged grid: world x == 371 (mod 8), y == 0 (mod 8)).
//   * elsewhere      -> BF1 height, bilinear-resampled from its ROTATED 256x256
//                       grid, but only west of TRIM_X (the scene's cut line):
//                       BF1's flat east filler plain (~-0.2, above water) is
//                       replaced by seabed so it cannot float over BF2's ocean.
//   * overlap        -> max(BF1_eff, BF2)  == the scene's visible surface.
//   * outside both   -> seabed filler.
// Water: every merged cell whose height < WATER_Z gets a flat quad at WATER_Z
// (the rendered surface follows the merged terrain exactly); the manifest wet
// mask is recomputed on the same rule so sim and render agree.

use std::fs;
use std::path::Path;

use manifest::{Manifest, ManifestWater, ManifestWetMask};

// ---- merged grid geometry ----
pub const GRID_N: usize = 384;
pub const GRID_UNIT: f32 = 8.0;
pub const GRID_X0: f32 = -781.0; // == 371 (mod 8): BF2 phase
pub const GRID_Y0: f32 = -1024.0; // == 0 (mod 8): BF2 phase (blender y)
pub const SEABED: f32 = -6.35;
pub const WATER_Z: f32 = -5.0;
pub const TRIM_X: f32 = 1124.0; // scene CUT_X: drop BF1 east of this

// BF1 pinned transform (blender), stored-space conjugate.
const BF1_ROT_DEG: f32 = -45.0;
const BF1_T: [f32; 3] = [551.0008, 99.1205, 0.0];
const BF2_OFF: [f32; 3] = [883.0, 0.0, -6.0];

type V3 = [f32; 3];
type M3 = [[f32; 3]; 3];

fn mat3_mul(a: &M3, b: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    r
}
fn mat3_t(a: &M3) -> M3 {
    [[a[0][0], a[1][0], a[2][0]], [a[0][1], a[1][1], a[2][1]], [a[0][2], a[1][2], a[2][2]]]
}
fn mat3_vec(a: &M3, v: V3) -> V3 {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}
// M: stored(glTF) -> blender.  blender = (sx, -sz, sy)
fn mat_m() -> M3 {
    [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]]
}

/// Parsed baked terrain GLB: the n*n heightfield grid + UVs + material name.
pub struct TerrainGlb {
    pub n: usize,
    pub unit: f32,
    /// grid vertex (j*n+i) stored position (x, height, z), glTF frame
    pub pos: Vec<V3>,
    pub uv: Vec<[f32; 2]>,
    pub material: String,
}

fn read_glb_chunks(path: &Path) -> Result<(serde_json_glb::Value, Vec<u8>), String> {
    let b = fs::read(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    if b.len() < 12 || &b[0..4] != b"glTF" {
        return Err(format!("{}: not a GLB", path.display()));
    }
    let mut at = 12usize;
    let mut js: Option<serde_json_glb::Value> = None;
    let mut bin: Vec<u8> = Vec::new();
    while at + 8 <= b.len() {
        let ln = u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize;
        let typ = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]);
        at += 8;
        if at + ln > b.len() {
            return Err(format!("{}: truncated chunk", path.display()));
        }
        match typ {
            0x4E4F534A => js = Some(serde_json_glb::parse(&b[at..at + ln])?),
            0x004E4942 => bin = b[at..at + ln].to_vec(),
            _ => {}
        }
        at += ln;
    }
    Ok((js.ok_or("no JSON chunk")?, bin))
}

/// Minimal JSON value enum (avoids pulling serde_json into the tool's deps for
/// this one parse; the bake GLBs are small and well-formed).
pub mod serde_json_glb {
    #[derive(Debug, Clone)]
    pub enum Value {
        Null,
        Bool(bool),
        Num(f64),
        Str(String),
        Arr(Vec<Value>),
        Obj(Vec<(String, Value)>),
    }
    impl Value {
        pub fn get(&self, key: &str) -> Option<&Value> {
            match self {
                Value::Obj(p) => p.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        pub fn as_u64(&self) -> Option<u64> {
            match self {
                Value::Num(n) => Some(*n as u64),
                _ => None,
            }
        }
        pub fn as_f64(&self) -> Option<f64> {
            match self {
                Value::Num(n) => Some(*n),
                _ => None,
            }
        }
        pub fn as_str(&self) -> Option<&str> {
            match self {
                Value::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn arr(&self) -> Option<&Vec<Value>> {
            match self {
                Value::Arr(a) => Some(a),
                _ => None,
            }
        }
    }

    pub fn parse(s: &[u8]) -> Result<Value, String> {
        let s = std::str::from_utf8(s).map_err(|e| e.to_string())?;
        let mut p = Parser { b: s.as_bytes(), i: 0 };
        p.ws();
        let v = p.value()?;
        Ok(v)
    }

    struct Parser<'a> { b: &'a [u8], i: usize }
    impl<'a> Parser<'a> {
        fn ws(&mut self) {
            while self.i < self.b.len() && (self.b[self.i] as char).is_whitespace() {
                self.i += 1;
            }
        }
        fn value(&mut self) -> Result<Value, String> {
            self.ws();
            if self.i >= self.b.len() {
                return Err("unexpected end".into());
            }
            match self.b[self.i] {
                b'{' => self.obj(),
                b'[' => self.arr(),
                b'"' => Ok(Value::Str(self.string()?)),
                b't' => { self.lit("true")?; Ok(Value::Bool(true)) }
                b'f' => { self.lit("false")?; Ok(Value::Bool(false)) }
                b'n' => { self.lit("null")?; Ok(Value::Null) }
                _ => self.num(),
            }
        }
        fn lit(&mut self, w: &str) -> Result<(), String> {
            if self.b[self.i..].starts_with(w.as_bytes()) {
                self.i += w.len();
                Ok(())
            } else {
                Err(format!("expected {}", w))
            }
        }
        fn obj(&mut self) -> Result<Value, String> {
            self.i += 1;
            let mut out = Vec::new();
            loop {
                self.ws();
                if self.b[self.i] == b'}' { self.i += 1; break; }
                let k = self.string()?;
                self.ws();
                if self.b[self.i] != b':' { return Err("expected :".into()); }
                self.i += 1;
                let v = self.value()?;
                out.push((k, v));
                self.ws();
                if self.b[self.i] == b',' { self.i += 1; }
            }
            Ok(Value::Obj(out))
        }
        fn arr(&mut self) -> Result<Value, String> {
            self.i += 1;
            let mut out = Vec::new();
            loop {
                self.ws();
                if self.b[self.i] == b']' { self.i += 1; break; }
                out.push(self.value()?);
                self.ws();
                if self.b[self.i] == b',' { self.i += 1; }
            }
            Ok(Value::Arr(out))
        }
        fn string(&mut self) -> Result<String, String> {
            if self.b[self.i] != b'"' { return Err("expected string".into()); }
            self.i += 1;
            let mut s = String::new();
            loop {
                let c = self.b[self.i];
                self.i += 1;
                match c {
                    b'"' => break,
                    b'\\' => {
                        let e = self.b[self.i];
                        self.i += 1;
                        match e {
                            b'n' => s.push('\n'),
                            b't' => s.push('\t'),
                            b'r' => s.push('\r'),
                            b'"' => s.push('"'),
                            b'\\' => s.push('\\'),
                            b'u' => {
                                let h = std::str::from_utf8(&self.b[self.i..self.i + 4]).unwrap();
                                s.push(char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap());
                                self.i += 4;
                            }
                            _ => return Err("bad escape".into()),
                        }
                    }
                    _ => s.push(c as char),
                }
            }
            Ok(s)
        }
        fn num(&mut self) -> Result<Value, String> {
            let start = self.i;
            while self.i < self.b.len()
                && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            {
                self.i += 1;
            }
            let s = std::str::from_utf8(&self.b[start..self.i]).unwrap();
            s.parse::<f64>().map(Value::Num).map_err(|e| e.to_string())
        }
    }
}

/// Parse a baked terrain GLB into a heightfield grid.
pub fn parse_terrain_glb(path: &Path) -> Result<TerrainGlb, String> {
    let (js, bin) = read_glb_chunks(path)?;
    let meshes = js.get("meshes").and_then(|v| v.arr()).ok_or("no meshes")?;
    let prim = meshes[0].get("primitives").and_then(|v| v.arr())
        .and_then(|a| a.first()).ok_or("no primitives")?;
    let attrs = prim.get("attributes").ok_or("no attributes")?;

    fn acc_index(_js: &serde_json_glb::Value, attrs: &serde_json_glb::Value, name: &str) -> Option<usize> {
        let ai = attrs.get(name)?.as_u64()? as usize;
        Some(ai)
    }
    let pos_i = acc_index(&js, attrs, "POSITION").ok_or("no POSITION")?;
    let uv_i = acc_index(&js, attrs, "TEXCOORD_0");

    let accessors = js.get("accessors").and_then(|v| v.arr()).ok_or("no accessors")?;
    let buffer_views = js.get("bufferViews").and_then(|v| v.arr()).ok_or("no bufferViews")?;

    fn f32_slice<'a>(_js: &serde_json_glb::Value, bin: &'a [u8], accessors: &[serde_json_glb::Value],
                      buffer_views: &[serde_json_glb::Value], idx: usize, comp: usize)
        -> Result<Vec<f32>, String> {
        let acc = &accessors[idx];
        let count = acc.get("count").and_then(|v| v.as_u64()).ok_or("acc count")? as usize;
        let bv_i = acc.get("bufferView").and_then(|v| v.as_u64()).ok_or("acc bufferView")? as usize;
        let bv = &buffer_views[bv_i];
        let off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let data = &bin[off..off + count * comp * 4];
        let mut out = Vec::with_capacity(count * comp);
        for k in 0..count * comp {
            out.push(f32::from_le_bytes([data[k * 4], data[k * 4 + 1], data[k * 4 + 2], data[k * 4 + 3]]));
        }
        Ok(out)
    }

    let pos_f = f32_slice(&js, &bin, accessors, buffer_views, pos_i, 3)?;
    let n = ((pos_f.len() / 3) as f32).sqrt() as usize;
    if n * n * 3 != pos_f.len() {
        return Err(format!("{}: position count {} not a square grid", path.display(), pos_f.len() / 3));
    }
    let mut pos = Vec::with_capacity(n * n);
    for i in 0..n * n {
        pos.push([pos_f[i * 3], pos_f[i * 3 + 1], pos_f[i * 3 + 2]]);
    }
    let uv = match uv_i {
        Some(u) => {
            let uv_f = f32_slice(&js, &bin, accessors, buffer_views, u, 2)?;
            uv_f.chunks(2).map(|c| [c[0], c[1]]).collect()
        }
        None => vec![[0.0; 2]; n * n],
    };
    // unit from the first row
    let unit = pos[1][0] - pos[0][0];
    // material name
    let material = {
        let mats = js.get("materials").and_then(|v| v.arr()).and_then(|a| a.first());
        mats.and_then(|m| m.get("name")).and_then(|v| v.as_str()).unwrap_or("terrain").to_string()
    };
    Ok(TerrainGlb { n, unit, pos, uv, material })
}

// ---- painted terrain layers (terrain_layers_kas2.glb) ----
//
// The base terrain GLB draws LTEX[0] opaque over the whole heightfield; the
// painted ground variation (grass / rock / cobble patches) lives in a separate
// mesh, one primitive per layer, alpha-blended over the base in ascending
// order (bake::terrain_glb::terrain_layers_to_glb contract). Stage A v1 shipped
// only the base surface, so the merged ground read as flat single-texture green.
// Each source bake already carries its own terrain_layers_kas2.glb; merging is
// therefore a transform + material-namespace job: reproject every source vertex
// through that side's pinned transform (the same one build_merged uses, so layer
// triangles land exactly on the merged terrain triangles beneath them) and rename
// each layer material to the namespaced texture that exists in the merged map.

struct LayerPrim {
    pos: Vec<[f32; 3]>,
    nor: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    col: Vec<[u8; 4]>,
    idx: Vec<u32>,
    material: String,
}

/// Read accessor `idx` as a tight (stride-free) byte range + element count.
fn layer_acc<'a>(
    accessors: &[serde_json_glb::Value],
    buffer_views: &[serde_json_glb::Value],
    bin: &'a [u8],
    idx: usize,
) -> Result<(&'a [u8], usize), String> {
    let acc = &accessors[idx];
    let count = acc.get("count").and_then(|v| v.as_u64()).ok_or("acc count")? as usize;
    let bv_i = acc.get("bufferView").and_then(|v| v.as_u64()).ok_or("acc bufferView")? as usize;
    let bv = &buffer_views[bv_i];
    let off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let byte_len = bv.get("byteLength").and_then(|v| v.as_u64()).ok_or("byteLength")? as usize;
    Ok((&bin[off..off + byte_len], count))
}

fn layer_f32(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Parse every primitive of a terrain_layers GLB. Each primitive is one painted
/// layer with POSITION + NORMAL + TEXCOORD_0 + COLOR_0 (u8 normalized VEC4) and
/// u32 indices — the layout bake::terrain_glb emits.
fn parse_layer_prims(path: &Path) -> Result<Vec<LayerPrim>, String> {
    let (js, bin) = read_glb_chunks(path)?;
    let meshes = js.get("meshes").and_then(|v| v.arr()).ok_or("no meshes")?;
    let accessors = js.get("accessors").and_then(|v| v.arr()).ok_or("no accessors")?;
    let buffer_views = js.get("bufferViews").and_then(|v| v.arr()).ok_or("no bufferViews")?;
    let materials = js.get("materials").and_then(|v| v.arr()).cloned().unwrap_or_default();

    let mut out = Vec::new();
    for mesh in meshes {
        let prims = mesh.get("primitives").and_then(|v| v.arr()).ok_or("no primitives")?;
        for p in prims {
            let attrs = p.get("attributes").ok_or("no attributes")?;
            let pos_i = attrs.get("POSITION").and_then(|v| v.as_u64()).ok_or("no POSITION")? as usize;
            let (pb, n) = layer_acc(accessors, buffer_views, &bin, pos_i)?;
            if pb.len() < n * 12 {
                return Err(format!("{}: POSITION short", path.display()));
            }
            let mut pos = Vec::with_capacity(n);
            for i in 0..n {
                pos.push([layer_f32(pb, i * 12), layer_f32(pb, i * 12 + 4), layer_f32(pb, i * 12 + 8)]);
            }
            let mut nor = vec![[0.0f32; 3]; n];
            if let Some(ni) = attrs.get("NORMAL").and_then(|v| v.as_u64()) {
                let (nb, nc) = layer_acc(accessors, buffer_views, &bin, ni as usize)?;
                for i in 0..nc.min(n) {
                    nor[i] = [layer_f32(nb, i * 12), layer_f32(nb, i * 12 + 4), layer_f32(nb, i * 12 + 8)];
                }
            }
            let mut uv = vec![[0.0f32; 2]; n];
            if let Some(ui) = attrs.get("TEXCOORD_0").and_then(|v| v.as_u64()) {
                let (ub, uc) = layer_acc(accessors, buffer_views, &bin, ui as usize)?;
                for i in 0..uc.min(n) {
                    uv[i] = [layer_f32(ub, i * 8), layer_f32(ub, i * 8 + 4)];
                }
            }
            let mut col = vec![[255u8; 4]; n];
            if let Some(ci) = attrs.get("COLOR_0").and_then(|v| v.as_u64()) {
                let (cb, cc) = layer_acc(accessors, buffer_views, &bin, ci as usize)?;
                for i in 0..cc.min(n) {
                    col[i] = [cb[i * 4], cb[i * 4 + 1], cb[i * 4 + 2], cb[i * 4 + 3]];
                }
            }
            let mut idx = Vec::new();
            if let Some(ii) = p.get("indices").and_then(|v| v.as_u64()) {
                let (ib, ic) = layer_acc(accessors, buffer_views, &bin, ii as usize)?;
                for i in 0..ic {
                    idx.push(u32::from_le_bytes([ib[i * 4], ib[i * 4 + 1], ib[i * 4 + 2], ib[i * 4 + 3]]));
                }
            }
            let mat_i = p.get("material").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let material = materials
                .get(mat_i)
                .and_then(|m| m.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("layer")
                .to_string();
            out.push(LayerPrim { pos, nor, uv, col, idx, material });
        }
    }
    Ok(out)
}

/// Write a multi-primitive layer GLB (one primitive + one material per layer).
/// Returns the triangle count. POSITION accessors carry min/max like the base
/// terrain writer so strict glTF loaders are satisfied.
fn write_layers_glb(path: &Path, prims: &[LayerPrim]) -> Result<usize, String> {
    let mut gb = GlbBuilder::new();
    let mut accs: Vec<String> = Vec::new();
    let mut prim_parts: Vec<String> = Vec::new();
    let mut mat_parts: Vec<String> = Vec::new();
    let mut total_tris = 0usize;

    for (li, p) in prims.iter().enumerate() {
        let n = p.pos.len();
        let pos_flat: Vec<f32> = p.pos.iter().flat_map(|v| v.iter().copied()).collect();
        let nor_flat: Vec<f32> = p.nor.iter().flat_map(|v| v.iter().copied()).collect();
        let uv_flat: Vec<f32> = p.uv.iter().flat_map(|v| v.iter().copied()).collect();
        let col_flat: Vec<u8> = p.col.iter().flat_map(|v| v.iter().copied()).collect();

        let mut pmin = [f32::MAX; 3];
        let mut pmax = [f32::MIN; 3];
        for v in &p.pos {
            for c in 0..3 {
                pmin[c] = pmin[c].min(v[c]);
                pmax[c] = pmax[c].max(v[c]);
            }
        }

        let a_pos = gb.add_f32(34962, &pos_flat);
        let a_nor = gb.add_f32(34962, &nor_flat);
        let a_uv = gb.add_f32(34962, &uv_flat);
        let a_col = gb.add_u8(34962, &col_flat);
        let a_idx = gb.add_u32(34963, &p.idx);
        let base = accs.len();
        accs.push(format!(
            "{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC3\",\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
            a_pos, n, pmin[0], pmin[1], pmin[2], pmax[0], pmax[1], pmax[2]));
        accs.push(format!("{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC3\"}}", a_nor, n));
        accs.push(format!("{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC2\"}}", a_uv, n));
        accs.push(format!("{{\"bufferView\":{},\"componentType\":5121,\"count\":{},\"type\":\"VEC4\",\"normalized\":true}}", a_col, n));
        accs.push(format!("{{\"bufferView\":{},\"componentType\":5125,\"count\":{},\"type\":\"SCALAR\"}}", a_idx, p.idx.len()));

        prim_parts.push(format!(
            "{{\"attributes\":{{\"POSITION\":{},\"NORMAL\":{},\"TEXCOORD_0\":{},\"COLOR_0\":{}}},\"indices\":{},\"material\":{},\"mode\":4}}",
            base, base + 1, base + 2, base + 3, a_idx, li));
        mat_parts.push(format!("{{\"name\":\"{}\"}}", p.material));
        total_tris += p.idx.len() / 3;
    }

    let views_json: Vec<String> = gb
        .views
        .iter()
        .map(|(o, l, t)| format!("{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{},\"target\":{}}}", o, l, t))
        .collect();
    let doc = format!(
        concat!(
            "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"kas_me_tools stage A\"}},",
            "\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],\"nodes\":[{{\"mesh\":0,\"name\":\"kas2_layers\"}}],",
            "\"meshes\":[{{\"name\":\"kas2_layers\",\"primitives\":[{}]}}],",
            "\"materials\":[{}],",
            "\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]}}"),
        prim_parts.join(","),
        mat_parts.join(","),
        accs.join(","),
        views_json.join(","),
        gb.bin.len());
    gb.write_glb_file(path, &doc)?;
    Ok(total_tris)
}

/// Merge both sources' painted layers into one mesh in merged world space.
/// BF1 vertices go through bf1_xform (A·v + d); BF2 through the pure stored
/// translation +(883, -6, 0). Materials are renamed to the merged-map texture
/// namespace. `grid` is the authoritative merged heightfield the layers are
/// conformed onto (see the reprojection note below). Returns (layer count,
/// triangle count); Err only on I/O/parse fault.
fn merge_terrain_layers(
    b1: &Path,
    b2: &Path,
    out: &Path,
    grid: &MergedGrid,
) -> Result<(usize, usize), String> {
    let p1 = b1.join("terrain_layers_kas2.glb");
    let p2 = b2.join("terrain_layers_kas2.glb");
    if !p1.exists() || !p2.exists() {
        return Err(format!("missing source layer glb (bf1 {} bf2 {})", p1.display(), p2.display()));
    }
    let mut l1 = parse_layer_prims(&p1)?;
    let mut l2 = parse_layer_prims(&p2)?;

    // BF1: stored-space rotation + translation (same transform build_merged uses).
    let (a, d, _mt) = bf1_xform();
    for p in l1.iter_mut() {
        for v in p.pos.iter_mut() {
            let t = mat3_vec(&a, *v);
            *v = [t[0] + d[0], t[1] + d[1], t[2] + d[2]];
        }
        for nv in p.nor.iter_mut() {
            let t = mat3_vec(&a, *nv);
            let len = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
            if len > 1e-6 {
                *nv = [t[0] / len, t[1] / len, t[2] / len];
            }
        }
        // kas2_cobbles_02 is shared byte-identical across both maps -> stays unsuffixed;
        // main_2 / main_3 collided -> BF1 side takes the _b1 namespace.
        p.material = match p.material.as_str() {
            "kas2_main_2" => "kas2_main_2_b1".to_string(),
            "kas2_main_3" => "kas2_main_3_b1".to_string(),
            other => other.to_string(),
        };
    }
    // BF2: pure translation, no rotation.
    for p in l2.iter_mut() {
        for v in p.pos.iter_mut() {
            *v = [v[0] + BF2_OFF[0], v[1] + BF2_OFF[2], v[2]];
        }
        p.material = match p.material.as_str() {
            "kas2_main_2" => "kas2_main_2_b2".to_string(),
            "kas2_main_3" => "kas2_main_3_b2".to_string(),
            other => other.to_string(),
        };
    }

    l1.extend(l2); // BF1 layers first, BF2 composited over them at the seam band

    // Conform every painted-layer vertex onto the authoritative terrain grid so
    // the decals sit ON the ground. The baked layer heights follow each source
    // map's own terrain; once the merged heightfield is scene-derived those
    // heights no longer line up, and layer triangles that end up below the
    // surface are occluded by the heightfield — the bare base texture (the dark
    // kas2_main_1 grass) then shows through as "green patches". Bilinear grid
    // sample + a small lift keeps the decal above the surface: BF1 layers
    // already render correctly sitting +0.26..+0.39 over this same terrain, so
    // 0.35 is inside the proven sit range and neither z-fights nor floats.
    // Layer positions are glTF (x, y=height, z=-blender_y); MergedGrid::sample
    // wants blender (x, y), hence the negated z.
    const LAYER_LIFT: f32 = 0.35;
    for p in l1.iter_mut() {
        for v in p.pos.iter_mut() {
            v[1] = grid.sample(v[0], -v[2]) + LAYER_LIFT;
        }
    }

    // Layer filtering. The merged ground renders as the base heightfield
    // material PLUS painted layer decals from BOTH source maps composited on
    // top. Left unfiltered the layers cause three visible defects:
    //   * BF1 inland renders as BF2 seabed — BF2's wide seabed/silt layers
    //     (kas2_main_3_b2 / kas2_main_2_b2) spread across BF1's land and bury
    //     the kas2_main_1_b1 grass base (the two-material terrain fix was
    //     invisible underneath them).
    //   * BF1's beach is a 3-texture patchwork — BF2 seabed/silt leak over
    //     BF1's own sand layers instead of the clean original BF1 shoreline.
    //   * BF2's hillside just below the seam wears the rippled seabed texture,
    //     which belongs underwater, not on dry land.
    // Per-triangle rules (centroid -> grid cell):
    //   side==BF1, any h    : drop BF2 layers only -> BF1's own ground shows
    //                        (inland dirt/cobbles/silt AND beach sand — the
    //                        old "drop ALL inland" rule exposed the bare grass
    //                        base but also erased BF1's dirt around the huts
    //                        and the cobblestone village ground; maintainer
    //                        report 2026-12-20)
    //   side==BF2, h>water  : drop BF2 seabed only  -> white stone-dirt / base
    //   underwater / fill   : keep everything
    let mut cut_tris = 0usize;
    for p in l1.iter_mut() {
        let mat = p.material.as_str();
        let is_bf2_layer = mat.ends_with("_b2");     // kas2_main_2_b2 / _3_b2
        let is_bf2_seabed = mat == "kas2_main_3_b2"; // the rippled seabed decal
        let pos = &p.pos;
        let mut keep: Vec<u32> = Vec::with_capacity(p.idx.len());
        let mut t = 0usize;
        while t + 2 < p.idx.len() {
            let a = p.idx[t] as usize;
            let b = p.idx[t + 1] as usize;
            let c = p.idx[t + 2] as usize;
            let wx = (pos[a][0] + pos[b][0] + pos[c][0]) / 3.0;
            let wz = (pos[a][2] + pos[b][2] + pos[c][2]) / 3.0;
            // layer glTF is (x, y=height, z=-blender_y); grid wants blender (x, y)
            let wy = -wz;
            let fi = (wx - GRID_X0) / GRID_UNIT;
            let fj = (wy - GRID_Y0) / GRID_UNIT;
            let cut = fi >= 0.0
                && fj >= 0.0
                && {
                    let i = fi.floor() as usize;
                    let j = fj.floor() as usize;
                    if i >= GRID_N || j >= GRID_N {
                        false
                    } else {
                        let cell = j * GRID_N + i;
                        let h = grid.h[cell];
                        match grid.side[cell] {
                            SIDE_BF1 => is_bf2_layer, // BF1 land: own ground stays, BF2 leak goes
                            SIDE_BF2 => h > WATER_Z && is_bf2_seabed, // land: strip seabed
                            _ => false, // seabed fill / underwater: untouched
                        }
                    }
                };
            if cut {
                cut_tris += 1;
            } else {
                keep.push(p.idx[t]);
                keep.push(p.idx[t + 1]);
                keep.push(p.idx[t + 2]);
            }
            t += 3;
        }
        p.idx = keep;
    }
    eprintln!(
        "kas_me: layer filter dropped {} triangles (BF1 inland + BF1-beach BF2-leak + BF2 seabed-on-land)",
        cut_tris
    );

    let tris = write_layers_glb(out, &l1)?;
    Ok((l1.len(), tris))
}

// ---- BF1 / BF2 world samplers ----

/// BF1 stored-space rotation A = M^T * Rz(-45) * M and translation d = M^T * t.
fn bf1_xform() -> (M3, V3, M3) {
    let m = mat_m();
    let mt = mat3_t(&m);
    let r = BF1_ROT_DEG.to_radians();
    let (c, s) = (r.cos(), r.sin());
    // Rz in blender about Z
    let rb: M3 = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
    let a = mat3_mul(&mt, &mat3_mul(&rb, &m));
    let d = mat3_vec(&mt, BF1_T);
    (a, d, mt)
}

struct Bf1Sampler<'a> { g: &'a TerrainGlb, a_t: M3, d: V3 }
impl<'a> Bf1Sampler<'a> {
    fn new(g: &'a TerrainGlb) -> Self {
        let (a, d, _mt) = bf1_xform();
        Bf1Sampler { g, a_t: mat3_t(&a), d }
    }
    /// world blender (wx, wy) -> bilinear height, or None outside the footprint
    fn height(&self, wx: f32, wy: f32) -> Option<f32> {
        // stored world of a point at blender height 0: M^T * (wx, wy, 0) = (wx, 0, -wy)
        let sw: V3 = [wx, 0.0, -wy];
        let rel = [sw[0] - self.d[0], sw[1] - self.d[1], sw[2] - self.d[2]];
        let sl = mat3_vec(&self.a_t, rel); // stored local
        let n = self.g.n as f32;
        // local grid spans [-(n/2)*unit, (n/2-1)*unit]; recover min from pos[0]
        let minx = self.g.pos[0][0];
        let minz = self.g.pos[0][2];
        let gi = (sl[0] - minx) / self.g.unit;
        let gj = (sl[2] - minz) / self.g.unit;
        if gi < 0.0 || gj < 0.0 || gi > n - 1.0 || gj > n - 1.0 {
            return None;
        }
        let i0 = (gi.floor() as usize).min(self.g.n - 2);
        let j0 = (gj.floor() as usize).min(self.g.n - 2);
        let fx = gi - i0 as f32;
        let fz = gj - j0 as f32;
        let g = |i: usize, j: usize| self.g.pos[j * self.g.n + i][1];
        Some((g(i0, j0) * (1.0 - fx) + g(i0 + 1, j0) * fx) * (1.0 - fz)
            + (g(i0, j0 + 1) * (1.0 - fx) + g(i0 + 1, j0 + 1) * fx) * fz)
    }
    /// bilinear UV at world blender (wx, wy)
    fn uv(&self, wx: f32, wy: f32) -> [f32; 2] {
        let sw: V3 = [wx, 0.0, -wy];
        let rel = [sw[0] - self.d[0], sw[1] - self.d[1], sw[2] - self.d[2]];
        let sl = mat3_vec(&self.a_t, rel);
        let n = self.g.n as f32;
        let minx = self.g.pos[0][0];
        let minz = self.g.pos[0][2];
        let gi = ((sl[0] - minx) / self.g.unit).clamp(0.0, n - 1.0);
        let gj = ((sl[2] - minz) / self.g.unit).clamp(0.0, n - 1.0);
        let i0 = (gi.floor() as usize).min(self.g.n - 2);
        let j0 = (gj.floor() as usize).min(self.g.n - 2);
        let fx = gi - i0 as f32;
        let fz = gj - j0 as f32;
        let u = |i: usize, j: usize| self.g.uv[j * self.g.n + i];
        let a = u(i0, j0); let b = u(i0 + 1, j0); let c = u(i0, j0 + 1); let d = u(i0 + 1, j0 + 1);
        [
            (a[0] * (1.0 - fx) + b[0] * fx) * (1.0 - fz) + (c[0] * (1.0 - fx) + d[0] * fx) * fz,
            (a[1] * (1.0 - fx) + b[1] * fx) * (1.0 - fz) + (c[1] * (1.0 - fx) + d[1] * fx) * fz,
        ]
    }
}

struct Bf2Sampler<'a> { g: &'a TerrainGlb }
impl<'a> Bf2Sampler<'a> {
    fn new(g: &'a TerrainGlb) -> Self { Bf2Sampler { g } }
    /// world blender (wx, wy) -> (height, grid i, grid j) or None outside footprint
    fn sample(&self, wx: f32, wy: f32) -> Option<(f32, usize, usize)> {
        let n = self.g.n as f32;
        // world_bl = (px + 883, -pz, py - 6)  =>  px = wx-883, pz = -wy, py = world_z + 6
        let px = wx - BF2_OFF[0];
        let pz = -wy;
        let minx = self.g.pos[0][0];
        let minz = self.g.pos[0][2];
        let gi = (px - minx) / self.g.unit;
        let gj = (pz - minz) / self.g.unit;
        if gi < -0.5 || gj < -0.5 || gi > n - 0.5 || gj > n - 0.5 {
            return None;
        }
        let i = (gi.round() as usize).min(self.g.n - 1);
        let j = (gj.round() as usize).min(self.g.n - 1);
        if (gi - i as f32).abs() > 0.02 || (gj - j as f32).abs() > 0.02 {
            return None; // not on the BF2 lattice (shouldn't happen on the merged grid)
        }
        Some((self.g.pos[j * self.g.n + i][1] + BF2_OFF[2], i, j))
    }
    fn uv_at(&self, i: usize, j: usize) -> [f32; 2] {
        self.g.uv[j * self.g.n + i]
    }
}

// ---- merged grid ----

/// side flags for UV/lightmap selection
const SIDE_BF1: u8 = 0;
const SIDE_BF2: u8 = 1;
const SIDE_FILL: u8 = 2;

pub struct MergedGrid {
    pub h: Vec<f32>,   // [j*n+i] height (blender z == glTF y)
    pub side: Vec<u8>, // which source won, per vertex
}

impl MergedGrid {
    #[inline]
    fn at(&self, i: usize, j: usize) -> f32 {
        self.h[j * GRID_N + i]
    }
    /// bilinear height at world blender coords
    pub fn sample(&self, wx: f32, wy: f32) -> f32 {
        let fi = ((wx - GRID_X0) / GRID_UNIT).clamp(0.0, GRID_N as f32 - 1.0);
        let fj = ((wy - GRID_Y0) / GRID_UNIT).clamp(0.0, GRID_N as f32 - 1.0);
        let i0 = (fi.floor() as usize).min(GRID_N - 2);
        let j0 = (fj.floor() as usize).min(GRID_N - 2);
        let fx = fi - i0 as f32;
        let fz = fj - j0 as f32;
        (self.at(i0, j0) * (1.0 - fx) + self.at(i0 + 1, j0) * fx) * (1.0 - fz)
            + (self.at(i0, j0 + 1) * (1.0 - fx) + self.at(i0 + 1, j0 + 1) * fx) * fz
    }
}

pub fn build_merged(b1: &TerrainGlb, b2: &TerrainGlb) -> MergedGrid {
    let s1 = Bf1Sampler::new(b1);
    let s2 = Bf2Sampler::new(b2);
    let mut h = vec![0.0f32; GRID_N * GRID_N];
    let mut side = vec![SIDE_FILL; GRID_N * GRID_N];
    for j in 0..GRID_N {
        let wy = GRID_Y0 + GRID_UNIT * j as f32;
        for i in 0..GRID_N {
            let wx = GRID_X0 + GRID_UNIT * i as f32;
            // BF2 exact (phase-aligned)
            let h2 = s2.sample(wx, wy).map(|(h, _, _)| h);
            // BF1 resampled, trimmed east of TRIM_X
            let h1 = if wx <= TRIM_X { s1.height(wx, wy) } else { None };
            let merged = match (h1, h2) {
                (Some(a), Some(b)) => {
                    if b >= a { side[j * GRID_N + i] = SIDE_BF2; b } else { side[j * GRID_N + i] = SIDE_BF1; a }
                }
                (Some(a), None) => { side[j * GRID_N + i] = SIDE_BF1; a }
                (None, Some(b)) => { side[j * GRID_N + i] = SIDE_BF2; b }
                (None, None) => { side[j * GRID_N + i] = SIDE_FILL; SEABED }
            };
            h[j * GRID_N + i] = merged;
        }
    }
    MergedGrid { h, side }
}

/// Scene-derived terrain grid (scene_terrain.json), exported by ray-casting the
/// accepted Blender scene's two terrain meshes (kas2 + kas2.001, world space,
/// evaluated meshes) onto the merged grid: cells = [[i, j, h, side], ...] with
/// side 0=BF1 1=BF2 (the visible-surface winner per cell), everything else
/// seabed. When present this is the AUTHORITATIVE ground: the bake merge's
/// max(BF1, BF2) envelope cannot reproduce hand edits to either source terrain
/// (e.g. the scene's BF1 mesh is cut away east of the seam, while the full
/// baked BF1 still carries a ~16 shelf there that buried the platforms).
pub fn load_scene_terrain(path: &Path) -> Result<MergedGrid, String> {
    let txt = fs::read_to_string(path).map_err(|e| format!("read {}: {}", path.display(), e))?;
    let v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
    let g = v.get("grid").ok_or("scene_terrain: no grid block")?;
    let num = |k: &str| g.get(k).and_then(|x| x.as_f64()).ok_or_else(|| format!("grid.{k} missing"));
    let (x0, y0, unit, n) = (num("x0")?, num("y0")?, num("unit")?, num("n")?);
    if (x0 - GRID_X0 as f64).abs() > 0.01
        || (y0 - GRID_Y0 as f64).abs() > 0.01
        || (unit - GRID_UNIT as f64).abs() > 0.01
        || (n - GRID_N as f64).abs() > 0.01
    {
        return Err(format!(
            "grid mismatch ({} {} {} {}), expected {} {} {} {}",
            x0, y0, unit, n, GRID_X0, GRID_Y0, GRID_UNIT, GRID_N
        ));
    }
    let cells = v
        .get("cells")
        .and_then(|c| c.as_array())
        .ok_or("scene_terrain: no cells array")?;
    let mut h = vec![SEABED; GRID_N * GRID_N];
    let mut side = vec![SIDE_FILL; GRID_N * GRID_N];
    for c in cells {
        let a = c.as_array().ok_or("cell not an array")?;
        if a.len() < 4 {
            return Err("cell needs [i, j, h, side]".to_string());
        }
        let ci = a[0].as_u64().ok_or("cell.i")? as usize;
        let cj = a[1].as_u64().ok_or("cell.j")? as usize;
        if ci >= GRID_N || cj >= GRID_N {
            return Err(format!("cell out of range i={ci} j={cj}"));
        }
        let ch = a[2].as_f64().ok_or("cell.h")? as f32;
        let cs = a[3].as_u64().ok_or("cell.side")? as u8;
        h[cj * GRID_N + ci] = ch;
        side[cj * GRID_N + ci] = match cs {
            0 => SIDE_BF1,
            1 => SIDE_BF2,
            _ => SIDE_FILL,
        };
    }
    Ok(MergedGrid { h, side })
}

// ---- GLB writing ----

struct GlbBuilder {
    json: String,
    bin: Vec<u8>,
    views: Vec<(usize, usize, u32)>, // (byteOffset, byteLength, target)
    accs: String,
}

impl GlbBuilder {
    fn new() -> Self {
        GlbBuilder { json: String::new(), bin: Vec::new(), views: Vec::new(), accs: String::new() }
    }
    fn add_f32(&mut self, target: u32, data: &[f32]) -> usize {
        let off = self.bin.len();
        for v in data {
            self.bin.extend_from_slice(&v.to_le_bytes());
        }
        self.views.push((off, data.len() * 4, target));
        self.views.len() - 1
    }
    fn add_u32(&mut self, target: u32, data: &[u32]) -> usize {
        let off = self.bin.len();
        for v in data {
            self.bin.extend_from_slice(&v.to_le_bytes());
        }
        self.views.push((off, data.len() * 4, target));
        self.views.len() - 1
    }
    fn add_u8(&mut self, target: u32, data: &[u8]) -> usize {
        let off = self.bin.len();
        self.bin.extend_from_slice(data);
        self.views.push((off, data.len(), target));
        self.views.len() - 1
    }
    fn finish(&self, path: &Path, node_name: &str, mat_name: &str,
              attrs: &[(u32, &str)], // (accessor index, glTF attribute name)
              indices: usize) -> Result<(), String> {
        let views_json: Vec<String> = self.views.iter().enumerate().map(|(_, (o, l, t))| {
            format!("{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{},\"target\":{}}}", o, l, t)
        }).collect();
        let attrs_json: Vec<String> = attrs.iter().map(|(a, n)| format!("\"{}\":{}", n, a)).collect();
        let doc = format!(
            concat!(
                "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"kas_me_tools stage A\"}},",
                "\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],\"nodes\":[{{\"mesh\":0,\"name\":\"{}\"}}],",
                "\"meshes\":[{{\"name\":\"{}\",\"primitives\":[{{\"attributes\":{{{}}},\"indices\":{},\"material\":0,\"mode\":4}}]}}],",
                "\"materials\":[{{\"name\":\"{}\"}}],",
                "\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]}}"),
            node_name, node_name, attrs_json.join(","), indices, mat_name,
            self.accs, views_json.join(","), self.bin.len());
        // pad JSON to 4
        let mut json_bytes = doc.into_bytes();
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }
        let mut bin = self.bin.clone();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out: Vec<u8> = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        fs::write(path, &out).map_err(|e| format!("write {}: {}", path.display(), e))?;
        Ok(())
    }

    /// Write a GLB from an already-built JSON document + the accumulated bin.
    /// Shared by `finish` (single-prim terrain/water) and `write_layers_glb`
    /// (multi-prim painted layers).
    fn write_glb_file(&self, path: &Path, json_doc: &str) -> Result<(), String> {
        let mut json_bytes = json_doc.as_bytes().to_vec();
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }
        let mut bin = self.bin.clone();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out: Vec<u8> = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E4942u32.to_le_bytes());
        out.extend_from_slice(&bin);
        fs::write(path, &out).map_err(|e| format!("write {}: {}", path.display(), e))?;
        Ok(())
    }
}

/// Write the merged terrain GLB (POSITION + NORMAL + TEXCOORD_0 + COLOR_0 white).
/// Two primitives share the one vertex buffer: `mat_bf1` draws the BF1-side quads
/// (grass), `mat_other` the BF2/seabed quads (rock), so each half of the merged
/// heightfield uses its own source map's base texture — exactly as bf1_kas2 and
/// bf2_kas2 each used their own `kas2_main_1`.
pub fn write_terrain_glb(path: &Path, grid: &MergedGrid, b1: &TerrainGlb, b2: &TerrainGlb,
                         mat_bf1: &str, mat_other: &str)
    -> Result<usize, String> {
    let s1 = Bf1Sampler::new(b1);
    let s2 = Bf2Sampler::new(b2);
    let n = GRID_N;
    let nv = n * n;

    let mut pos = vec![0.0f32; nv * 3];
    let mut nor = vec![0.0f32; nv * 3];
    let mut uv = vec![0.0f32; nv * 2];
    // COLOR_0: neutral GS lightmap (RGB=128 -> shader decodes 128*255/128 = 1.0),
    // alpha 255 (opaque). No per-vertex COLR in v1 — flat neutral lighting.
    let mut col = vec![0u8; nv * 4];
    for c in col.chunks_exact_mut(4) {
        c[0] = 128;
        c[1] = 128;
        c[2] = 128;
        c[3] = 255;
    }
    let mut pmin = [f32::MAX; 3];
    let mut pmax = [f32::MIN; 3];

    for j in 0..n {
        let wy = GRID_Y0 + GRID_UNIT * j as f32;
        for i in 0..n {
            let wx = GRID_X0 + GRID_UNIT * i as f32;
            // Engine heightfield convention (Scene::heightfield / terrain_grid_size):
            // vertex row 0 must sit at MIN glTF z, with z increasing per row. The
            // blender->glTF flip `z = -wy` makes increasing j DECREASE z, so blender
            // row j is emitted at output row (n-1-j). Geometry is unchanged — only
            // the vertex emission order — but the sim ground query now anchors on the
            // min-z corner instead of clamping the whole map to row 0 (seabed).
            let k = (n - 1 - j) * n + i;
            let hgt = grid.at(i, j);
            // glTF position: (blender_x, height, -blender_y)
            pos[k * 3] = wx;
            pos[k * 3 + 1] = hgt;
            pos[k * 3 + 2] = -wy;
            for c in 0..3 {
                pmin[c] = pmin[c].min(pos[k * 3 + c]);
                pmax[c] = pmax[c].max(pos[k * 3 + c]);
            }
            // normal: central differences in blender (x, y), height = z
            let im = i.saturating_sub(1);
            let ip = (i + 1).min(n - 1);
            let jm = j.saturating_sub(1);
            let jp = (j + 1).min(n - 1);
            let dhdx = (grid.at(ip, j) - grid.at(im, j)) / ((ip - im) as f32 * GRID_UNIT);
            let dhdy = (grid.at(i, jp) - grid.at(i, jm)) / ((jp - jm) as f32 * GRID_UNIT);
            // blender normal (-dhdx, -dhdy, 1) -> glTF (nx, nz, -ny)
            let mut nx = -dhdx;
            let mut ny = 1.0f32;
            let mut nz = dhdy;
            let len = (nx * nx + ny * ny + nz * nz).sqrt();
            nx /= len; ny /= len; nz /= len;
            nor[k * 3] = nx;
            nor[k * 3 + 1] = ny;
            nor[k * 3 + 2] = nz;
            // UV from the winning side. grid.side/grid.h are stored in SCENE
            // order (j*n+i); k is the row-flipped OUTPUT index (k=(n-1-j)*n+i),
            // so reading side[k] picks the mirrored row 383-j — which is seabed
            // (SIDE_FILL) for nearly the whole map — leaving uv at (0,0), the
            // texture corner texel: flat dark-green patches wherever a painted
            // layer doesn't cover the base. Index in scene order instead.
            match grid.side[j * n + i] {
                SIDE_BF2 => {
                    if let Some((_, gi, gj)) = s2.sample(wx, wy) {
                        let u = s2.uv_at(gi, gj);
                        uv[k * 2] = u[0]; uv[k * 2 + 1] = u[1];
                    }
                }
                SIDE_BF1 => {
                    let u = s1.uv(wx, wy);
                    uv[k * 2] = u[0]; uv[k * 2 + 1] = u[1];
                }
                _ => { uv[k * 2] = 0.0; uv[k * 2 + 1] = 0.0; }
            }
        }
    }

    // indices: PS2 quad split, split into TWO primitives by side. The BF1 half
    // of the heightfield renders BF1's kas2_main_1 (grass); the BF2 half and the
    // seabed fill render BF2's (rock) — mirroring how each source map used its
    // own kas2_main_1 as the base. A quad goes to the grass primitive when more
    // of its four corners are SIDE_BF1 than SIDE_BF2 (all-fill seabed quads,
    // which have neither, go to rock). Both primitives share the one vertex
    // buffer, so Scene::heightfield (collision) and the layer chunking are
    // unaffected. Corner cells use the row-flipped vertex layout from the
    // position loop above (blender row jj lives at output row n-1-jj), so
    // triangle connectivity and winding are identical — only the grouping moves.
    let mut idx_bf1: Vec<u32> = Vec::new();
    let mut idx_other: Vec<u32> = Vec::new();
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let a = ((n - 1 - j) * n + i) as u32;
            let b = ((n - 1 - j) * n + i + 1) as u32;
            let c = ((n - 2 - j) * n + i) as u32;
            let d = ((n - 2 - j) * n + i + 1) as u32;
            let mut n_bf1 = 0u8;
            let mut n_bf2 = 0u8;
            for &(ci, cj) in &[(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)] {
                match grid.side[cj * n + ci] {
                    SIDE_BF1 => n_bf1 += 1,
                    SIDE_BF2 => n_bf2 += 1,
                    _ => {}
                }
            }
            let target = if n_bf1 > n_bf2 { &mut idx_bf1 } else { &mut idx_other };
            if j % 2 == 0 {
                target.extend_from_slice(&[a, c, d, a, d, b]);
            } else {
                target.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
    }

    // glTF assembly: one shared vertex buffer (POSITION/NORMAL/TEXCOORD_0 +
    // neutral lightmap COLOR_0) and two index buffers + two materials.
    let mut gb = GlbBuilder::new();
    let a_pos = gb.add_f32(34962, &pos);
    let a_nor = gb.add_f32(34962, &nor);
    let a_uv = gb.add_f32(34962, &uv);
    let a_col = gb.add_u8(34962, &col);
    gb.accs = format!(
        concat!(
            "{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC3\",\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
            ",{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC3\"}}",
            ",{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC2\"}}",
            ",{{\"bufferView\":{},\"componentType\":5121,\"count\":{},\"type\":\"VEC4\",\"normalized\":true}}"),
        a_pos, nv, pmin[0], pmin[1], pmin[2], pmax[0], pmax[1], pmax[2],
        a_nor, nv, a_uv, nv, a_col, nv);

    let attrs_json = format!(
        "\"POSITION\":{},\"NORMAL\":{},\"TEXCOORD_0\":{},\"COLOR_0\":{}",
        a_pos, a_nor, a_uv, a_col);
    let mut prim_json: Vec<String> = Vec::new();
    let mut mat_json: Vec<String> = Vec::new();
    let mut idx_acc_json: Vec<String> = Vec::new();
    for (idc, mname) in [(idx_bf1.as_slice(), mat_bf1), (idx_other.as_slice(), mat_other)] {
        if idc.is_empty() {
            continue;
        }
        let view = gb.add_u32(34963, idc); // bufferView index; accessors follow in order
        let acc = 4 + idx_acc_json.len();
        idx_acc_json.push(format!(
            "{{\"bufferView\":{},\"componentType\":5125,\"count\":{},\"type\":\"SCALAR\"}}",
            view, idc.len()));
        let mi = mat_json.len();
        mat_json.push(format!("{{\"name\":\"{}\"}}", mname));
        prim_json.push(format!(
            "{{\"attributes\":{{{}}},\"indices\":{},\"material\":{},\"mode\":4}}",
            attrs_json, acc, mi));
    }
    let all_accs = if idx_acc_json.is_empty() {
        gb.accs.clone()
    } else {
        format!("{},{}", gb.accs, idx_acc_json.join(","))
    };
    let views_json: Vec<String> = gb.views.iter()
        .map(|(o, l, t)| format!("{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{},\"target\":{}}}", o, l, t))
        .collect();
    let doc = format!(
        concat!(
            "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"kas_me_tools stage A\"}},",
            "\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],\"nodes\":[{{\"mesh\":0,\"name\":\"kas2\"}}],",
            "\"meshes\":[{{\"name\":\"kas2\",\"primitives\":[{}]}}],",
            "\"materials\":[{}],",
            "\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]}}"),
        prim_json.join(","), mat_json.join(","), all_accs,
        views_json.join(","), gb.bin.len());
    gb.write_glb_file(path, &doc)?;
    Ok((idx_bf1.len() + idx_other.len()) / 3)
}

/// Write the merged water GLB — a faithful replica of the engine's
/// `water_glb::water_to_glb` + `diffuse_lattice` (crates/bake/src/water_glb.rs).
///
/// BF2 KAS2 water params: patch_divisions=(4,4), unknown_5=4 -> divisions=(16,16);
/// min/max_diffuse=(30,70); metres_per_repeat=(32,32); ocean=false, patches=0
/// -> vertex_diffuse=true (diffuse lattice). Grid 32 @ 144 m, half-extent 2304
/// (covers the merged map and matches the wet mask). Every wet cell becomes a
/// 17x17 sub-lattice; each sub-quad gets a pseudo-random diffuse tint from the
/// engine-identical LCG template ((low|high)%11)/5 lerped min..max.
pub fn write_water_glb(path: &Path, grid: &MergedGrid, mat_name: &str, mpr: f32,
                       min_rgb: [f32; 3], max_rgb: [f32; 3])
    -> Result<(usize, usize), String> {
    const G: u32 = 32;
    const CELL: f32 = 144.0; // 2 * HALF / G
    const HALF: f32 = 2304.0;
    const DIV: usize = 16; // patch_divisions(4) * unknown_5(4)
    let (MIN, MAX) = (min_rgb, max_rgb);

    // Wet cells on the water grid: a cell is wet when ANY terrain point under it
    // (sampled on a lattice at terrain resolution) is below WATER_Z. A centre-only
    // test missed the underwater terrain ringing the coast, leaving bare-seabed
    // gaps where the water stopped short of the shoreline. Over-extension onto land
    // is harmless: land above WATER_Z occludes the flat water quads (the water
    // already relies on this where a wet cell's edges run over dry ground).
    const WET_STEPS: usize = 18; // 144 m cell / 18 = 8 m == terrain grid resolution
    let mut wet = vec![false; (G * G) as usize];
    let mut wet_count = 0usize;
    for j in 0..G {
        for i in 0..G {
            let x0 = -HALF + i as f32 * CELL;
            let z0 = -HALF + j as f32 * CELL;
            let mut min_h = f32::MAX;
            for sj in 0..=WET_STEPS {
                let sz = z0 + CELL * sj as f32 / WET_STEPS as f32;
                for si in 0..=WET_STEPS {
                    let sx = x0 + CELL * si as f32 / WET_STEPS as f32;
                    let v = grid.sample(sx, -sz); //^ blender (x, y = -z)
                    if v < min_h {
                        min_h = v;
                    }
                }
            }
            if min_h < WATER_Z {
                wet[(j * G + i) as usize] = true;
                wet_count += 1;
            }
        }
    }
    if wet_count == 0 {
        return Err("water: no wet cells on the merged grid".into());
    }

    // engine-identical diffuse template (LCG: *1664525 + 1013904223, seed 0x97331547)
    let mut rng = 0x9733_1547u32;
    let mut next = || {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        rng
    };
    let template: Vec<f32> = (0..DIV * DIV)
        .map(|_| {
            let low = next() >> 16;
            let high = next() & 0xffff_0000;
            next();
            next();
            ((low | high) % 11) as f32 / 5.0
        })
        .collect();

    let [nx, nz] = [DIV, DIV];
    let mut pos: Vec<f32> = Vec::new();
    let mut nor: Vec<f32> = Vec::new();
    let mut uvs: Vec<f32> = Vec::new();
    let mut col: Vec<f32> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    for j in 0..G {
        for i in 0..G {
            if !wet[(j * G + i) as usize] {
                continue;
            }
            let base = (pos.len() / 3) as u32;
            for iz in 0..=nz {
                for ix in 0..=nx {
                    let wx = (i as f32 + ix as f32 / nx as f32) * CELL - HALF;
                    let wz = (j as f32 + iz as f32 / nz as f32) * CELL - HALF;
                    pos.extend_from_slice(&[wx, WATER_Z, wz]);
                    nor.extend_from_slice(&[0.0, 1.0, 0.0]);
                    uvs.extend_from_slice(&[wx / mpr, wz / mpr]);
                    let t = template[(ix % nx) * nz + iz % nz];
                    col.extend_from_slice(&[
                        ((MIN[0] + (MAX[0] - MIN[0]) * t) / 255.0).clamp(0.0, 1.0),
                        ((MIN[1] + (MAX[1] - MIN[1]) * t) / 255.0).clamp(0.0, 1.0),
                        ((MIN[2] + (MAX[2] - MIN[2]) * t) / 255.0).clamp(0.0, 1.0),
                        1.0,
                    ]);
                }
            }
            for iz in 0..nz {
                for ix in 0..nx {
                    let a = base + (iz as u32 * (nx as u32 + 1) + ix as u32);
                    let (b, c, d) = (a + 1, a + (nx as u32 + 1), a + (nx as u32 + 2));
                    idx.extend_from_slice(&[a, c, b, b, c, d]);
                }
            }
        }
    }

    let nv = pos.len() / 3;
    let mut pmin = [f32::MAX; 3];
    let mut pmax = [f32::MIN; 3];
    for k in 0..nv {
        for c in 0..3 {
            pmin[c] = pmin[c].min(pos[k * 3 + c]);
            pmax[c] = pmax[c].max(pos[k * 3 + c]);
        }
    }

    let mut gb = GlbBuilder::new();
    let a_pos = gb.add_f32(34962, &pos);
    let a_nor = gb.add_f32(34962, &nor);
    let a_uv = gb.add_f32(34962, &uvs);
    let a_col = gb.add_f32(34962, &col); // COLOR_0 f32 VEC4
    let a_idx = gb.add_u32(34963, &idx);
    gb.accs = format!(
        concat!(
            "{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC3\",\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
            ",{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC3\"}}",
            ",{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC2\"}}",
            ",{{\"bufferView\":{},\"componentType\":5126,\"count\":{},\"type\":\"VEC4\"}}",
            ",{{\"bufferView\":{},\"componentType\":5125,\"count\":{},\"type\":\"SCALAR\"}}"),
        a_pos, nv, pmin[0], pmin[1], pmin[2], pmax[0], pmax[1], pmax[2],
        a_nor, nv, a_uv, nv, a_col, nv, a_idx, idx.len());
    gb.finish(path, "water", mat_name,
             &[(a_pos as u32, "POSITION"), (a_nor as u32, "NORMAL"),
               (a_uv as u32, "TEXCOORD_0"), (a_col as u32, "COLOR_0")],
             a_idx)?;
    Ok((wet_count, idx.len() / 3))
}
// ---- wet mask + orchestration ----

pub struct TerrainStats {
    pub terrain_tris: usize,
    pub wet_cells: usize,
    pub water_tris: usize,
    pub bf1_cells: usize,
    pub bf2_cells: usize,
    pub fill_cells: usize,
    pub hmin: f32,
    pub hmax: f32,
}

/// Recompute the wet mask on the merged grid: a mask cell is wet when its
/// centre height is below WATER_Z. Origin-centred world (x, z) == glTF frame.
fn compute_wet_mask(grid: &MergedGrid) -> ManifestWetMask {
    const G: u32 = 32;
    const HALF: f32 = 2304.0;
    const CELL: f32 = 2.0 * HALF / G as f32; // 144
    let mut cells = vec![0u8; (G * G) as usize];
    for mj in 0..G {
        for mi in 0..G {
            let gx = -HALF + (mi as f32 + 0.5) * CELL; // glTF x
            let gz = -HALF + (mj as f32 + 0.5) * CELL; // glTF z
            let h = grid.sample(gx, -gz); // blender (x, y=-z)
            if h < WATER_Z {
                cells[(mj * G + mi) as usize] = 1;
            }
        }
    }
    ManifestWetMask::from_nibbles(G, CELL, [HALF, HALF], &cells)
}

/// Stage A entry point: parse both bakes, build the merged heightfield + water,
/// write terrain_kas2.glb / water.glb into `out`, and patch the manifest.
pub fn merge_terrain(
    b1: &Path,
    b2: &Path,
    out: &Path,
    m: &mut Manifest,
    water_src: Option<&ManifestWater>,
    scene_terrain: Option<&Path>,
) -> Result<(TerrainStats, MergedGrid), String> {
    let t1 = parse_terrain_glb(&b1.join("terrain_kas2.glb"))?;
    let t2 = parse_terrain_glb(&b2.join("terrain_kas2.glb"))?;
    if (t1.unit - 8.0).abs() > 0.01 || (t2.unit - 8.0).abs() > 0.01 {
        return Err(format!("terrain grid unit must be 8m (bf1 {} bf2 {})", t1.unit, t2.unit));
    }
    if t1.n != 256 || t2.n != 128 {
        return Err(format!("unexpected grid sizes bf1 {} bf2 {}", t1.n, t2.n));
    }

    // Scene-derived grid (accepted Blender scene) is the authoritative ground
    // when present; the bake merge max(BF1,BF2) is the fallback for builders
    // who have not dumped a scene terrain export.
    let grid = if let Some(p) = scene_terrain {
        match load_scene_terrain(p) {
            Ok(g) => {
                println!("terrain: scene-derived grid from {} (authoritative)", p.display());
                g
            }
            Err(e) => {
                eprintln!("terrain: scene grid unusable ({e}) — falling back to bake merge");
                build_merged(&t1, &t2)
            }
        }
    } else {
        build_merged(&t1, &t2)
    };

    // base materials, per side: the BF1 half of the heightfield renders BF1's
    // kas2_main_1 (grass), the BF2/seabed half BF2's (rock) — two primitives
    // sharing one vertex buffer, mirroring how each source map used its own
    // kas2_main_1. (Stage B renamed the collision textures to _b1/_b2.)
    let base_mat_bf1 = "kas2_main_1_b1".to_string();
    let base_mat_bf2 = "kas2_main_1_b2".to_string();
    let terrain_tris = write_terrain_glb(&out.join("terrain_kas2.glb"), &grid, &t1, &t2,
                                         &base_mat_bf1, &base_mat_bf2)?;

    // water = the BF1 block (spec.json locks the user-approved look to BF1's water):
    // texture kas2_water_b1, greenish diffuse lattice, repeat 16. Pull the lattice
    // params (min/max diffuse RGB + metres_per_repeat) out of its config.
    let mut water = water_src.cloned().ok_or("source manifest has no water block")?;
    let (min_rgb, max_rgb, mpr) = match water.config.as_ref() {
        Some(cfg) => {
            let mn = cfg.min_diffuse.map(|c| [c[0], c[1], c[2]]).unwrap_or([32.0, 40.0, 32.0]);
            let mx = cfg.max_diffuse.map(|c| [c[0], c[1], c[2]]).unwrap_or([128.0, 130.0, 128.0]);
            let r = cfg.metres_per_repeat.map(|r| r[0]).unwrap_or(16.0);
            (mn, mx, r)
        }
        None => ([32.0, 40.0, 32.0], [128.0, 130.0, 128.0], 16.0),
    };
    let (wet_cells, water_tris) =
        write_water_glb(&out.join("water.glb"), &grid, "kas2_water_b1", mpr, min_rgb, max_rgb)?;
    let mask = compute_wet_mask(&grid);

    let (mut bf1c, mut bf2c, mut fillc) = (0usize, 0usize, 0usize);
    let (mut hmin, mut hmax) = (f32::MAX, f32::MIN);
    for (k, &s) in grid.side.iter().enumerate() {
        match s {
            SIDE_BF1 => bf1c += 1,
            SIDE_BF2 => bf2c += 1,
            _ => fillc += 1,
        }
        hmin = hmin.min(grid.h[k]);
        hmax = hmax.max(grid.h[k]);
    }

    // manifest: terrain pointers + water block
    m.terrain_name = Some("kas2".to_string());
    m.terrain_glb = Some("terrain_kas2.glb".to_string());
    // Painted ground layers: merge both maps' layer meshes into merged world
    // space (stage A v1 left this None -> ground rendered as flat base texture).
    match merge_terrain_layers(b1, b2, &out.join("terrain_layers_kas2.glb"), &grid) {
        Ok(_) => m.terrain_layers_glb = Some("terrain_layers_kas2.glb".to_string()),
        Err(e) => {
            eprintln!("kas_me stage A: terrain layers skipped ({e})");
            m.terrain_layers_glb = None;
        }
    }
    m.lowres_glb = None;         // far LOD sheet gated off by default anyway
    m.terrain_detail = None;
    m.terrain_query_size = None; // sim heightfield = whole grid
    m.terrain_cutters = vec![];  // KAS2 ships no cutters

    water.glb = "water.glb".to_string();
    water.texture = Some("kas2_water_b1".to_string());
    water.height = WATER_Z;
    water.wet_cells = wet_cells;
    water.patches = 0;
    water.triangles = water_tris;
    water.vertex_diffuse = true; // diffuse-lattice COLOR_0 baked into water.glb
    water.wet = Some(mask);
    if let Some(cfg) = water.config.as_mut() {
        cfg.main_texture = Some("kas2_water_b1".to_string());
        // metres_per_repeat stays as sourced (BF1: 16)
    }
    m.water = Some(water);

    Ok((
        TerrainStats {
            terrain_tris,
            wet_cells,
            water_tris,
            bf1_cells: bf1c,
            bf2_cells: bf2c,
            fill_cells: fillc,
            hmin,
            hmax,
        },
        grid,
    ))
}
