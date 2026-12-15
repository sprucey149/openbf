//! Actual terrain draw dependencies accompanying the geometric alignment proof
//! (port of scripts/render_terrain_dependencies.py).

use crate::alignment::fingerprint::{glb_geometry, read_ron, safe_child, GlbDoc};
use crate::alignment::terrain_check::{measure, Grid, MARGIN_M};
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const KTX2_MAGIC: &[u8; 12] = b"\xabKTX 20\xbb\r\n\x1a\n";
pub const KINDS: &[&str] = &[
    "policy",
    "base_texture",
    "far_texture",
    "far_alpha",
    "far_geometry",
];

pub fn sheet_cutoff() -> f64 {
    f64::from(0.1235_f32)
}

fn is_finite_num(val: &PyJson) -> bool {
    match val {
        PyJson::Int(_) => true,
        PyJson::Float(f) => f.is_finite(),
        _ => false,
    }
}

fn digest_unsorted(value: &PyJson) -> Result<String> {
    let text = value.dumps_compact()?;
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    Ok(format!("{:x}", h.finalize()))
}

fn make_record(
    kind: &str,
    status: &str,
    reason: &str,
    reference: PyJson,
    source: PyJson,
    tier: Option<&str>,
) -> PyJson {
    PyJson::obj_ord([
        ("kind", PyJson::Str(kind.to_string())),
        ("status", PyJson::Str(status.to_string())),
        ("complete", PyJson::Bool(status != "unmeasured")),
        ("reason", PyJson::Str(reason.to_string())),
        (
            "tier",
            tier.map_or(PyJson::Null, |t| PyJson::Str(t.to_string())),
        ),
        ("reference", reference),
        ("source", source),
    ])
}

pub fn policy(manifest: &PyJson, far_cull: bool, lowres: bool) -> Result<PyJson> {
    let game = manifest
        .get("source_game")
        .and_then(|v| v.as_str())
        .unwrap_or("bf1");
    if game != "bf1" && game != "bf2" {
        bail!("unknown source_game in terrain draw policy");
    }
    let sky = manifest.get("sky").filter(|v| !matches!(v, PyJson::Null));
    let lighting = manifest
        .get("lighting")
        .filter(|v| !matches!(v, PyJson::Null));
    let enable = sky.and_then(|s| s.get("terrain_enable"));
    if let Some(en) = enable {
        if !matches!(en, PyJson::Null) && !is_finite_num(en) {
            bail!("nonfinite terrain enable policy");
        }
    }
    let enable_is_zero = enable.and_then(|v| v.as_f64()).is_some_and(|v| v == 0.0);
    let enabled = !(game == "bf1" && enable_is_zero);

    let mut near: Option<f64> = None;
    if far_cull {
        if let Some(ranges_val) = lighting.and_then(|l| l.get("near_scene_range")) {
            if !matches!(ranges_val, PyJson::Null) {
                let Some(arr) = ranges_val.as_arr() else {
                    bail!("invalid near scene range");
                };
                if arr.len() != 3 || !arr.iter().all(is_finite_num) {
                    bail!("invalid near scene range");
                }
                let r2 = arr[2].as_f64().unwrap();
                if r2 > 0.0 {
                    near = Some(r2);
                }
            }
        }
    }

    let terrain_glb_truthy = manifest.get("terrain_glb").is_some_and(json_truthy);
    let lowres_glb_truthy = manifest.get("lowres_glb").is_some_and(json_truthy);

    let mut far_range: Option<[f64; 2]> = None;
    if enabled && lowres && lowres_glb_truthy {
        if let Some(n) = near {
            let has_low_res_tex = sky
                .and_then(|s| s.get("low_res_terrain"))
                .is_some_and(|v| !matches!(v, PyJson::Null));
            let far_scene_is_zero = lighting
                .and_then(|l| l.get("far_scene_range"))
                .and_then(|v| v.as_f64())
                .is_some_and(|v| v == 0.0);
            if has_low_res_tex && !far_scene_is_zero {
                let far_val = sky.and_then(|s| s.get("low_res_max_distance"));
                let far = match far_val {
                    None | Some(PyJson::Null) => 2000.0,
                    Some(v) => {
                        if !is_finite_num(v) {
                            bail!("nonfinite low resolution max distance");
                        }
                        v.as_f64().unwrap()
                    }
                };
                if far > n {
                    far_range = Some([n, far]);
                }
            }
        }
    }

    Ok(PyJson::obj_ord([
        ("enabled", PyJson::Bool(enabled)),
        ("base", PyJson::Bool(enabled && terrain_glb_truthy)),
        (
            "near_cull",
            if enabled && terrain_glb_truthy {
                near.map_or(PyJson::Null, PyJson::Float)
            } else {
                PyJson::Null
            },
        ),
        (
            "far_range",
            match far_range {
                Some([a, b]) => PyJson::Arr(vec![PyJson::Float(a), PyJson::Float(b)]),
                None => PyJson::Null,
            },
        ),
        ("far_cull_flag", PyJson::Bool(far_cull)),
        ("lowres_flag", PyJson::Bool(lowres)),
    ]))
}

fn json_truthy(v: &PyJson) -> bool {
    match v {
        PyJson::Null => false,
        PyJson::Bool(b) => *b,
        PyJson::Int(i) => *i != 0,
        PyJson::BigInt(s) => s != "0",
        PyJson::Float(f) => *f != 0.0,
        PyJson::Str(s) => !s.is_empty(),
        PyJson::Arr(a) => !a.is_empty(),
        PyJson::Obj(m) => !m.is_empty(),
        PyJson::ObjOrd(m) => !m.is_empty(),
    }
}

#[derive(Clone, Debug)]
pub struct KtxDescriptor {
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub spans: Vec<(u64, u64)>,
}

pub fn ktx_descriptor(path: &Path) -> Result<KtxDescriptor> {
    let size = fs::metadata(path)?.len();
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let mut handle = File::open(path)?;
    let mut header = [0u8; 80];
    if handle.read(&mut header)? != 80 || &header[..12] != KTX2_MAGIC {
        bail!("invalid KTX2 texture: {name}");
    }
    let u32_at =
        |off: usize| -> u32 { u32::from_le_bytes(header[off..off + 4].try_into().unwrap()) };
    let u64_at =
        |off: usize| -> u64 { u64::from_le_bytes(header[off..off + 8].try_into().unwrap()) };
    let fmt = u32_at(12);
    let unit = u32_at(16);
    let width = u32_at(20);
    let height = u32_at(24);
    let depth = u32_at(28);
    let layers = u32_at(32);
    let faces = u32_at(36);
    let count = u32_at(40);
    let compression = u32_at(44);
    let max_dim = width.max(height);
    let bit_len = 32 - max_dim.leading_zeros();
    if (fmt != 37 && fmt != 43)
        || unit != 1
        || width == 0
        || height == 0
        || (depth != 0 && depth != 1)
        || (layers != 0 && layers != 1)
        || faces != 1
        || compression != 0
        || count < 1
        || count > bit_len
    {
        bail!("unsupported RGBA8 KTX2 representation: {name}");
    }
    let dfd_offset = u64::from(u32_at(48));
    let dfd_length = u64::from(u32_at(52));
    let kvd_offset = u64::from(u32_at(56));
    let kvd_length = u64::from(u32_at(60));
    let sgd_offset = u64_at(64);
    let sgd_length = u64_at(72);
    if dfd_length < 4
        || dfd_offset.saturating_add(dfd_length) >= size
        || kvd_offset.saturating_add(kvd_length) >= size
        || sgd_offset.saturating_add(sgd_length) >= size
    {
        bail!("invalid KTX2 metadata bounds: {name}");
    }
    let idx_bytes = (count as usize) * 24;
    let mut index = vec![0u8; idx_bytes];
    if handle.read(&mut index)? != idx_bytes {
        bail!("truncated KTX2 level index: {name}");
    }
    let header_end = 80u64 + (count as u64) * 24;
    let mut spans: Vec<(u64, u64)> = Vec::with_capacity(count as usize);
    for i in 0..(count as usize) {
        let base = i * 24;
        let offset = u64::from_le_bytes(index[base..base + 8].try_into().unwrap());
        let length = u64::from_le_bytes(index[base + 8..base + 16].try_into().unwrap());
        let unpacked = u64::from_le_bytes(index[base + 16..base + 24].try_into().unwrap());
        let mw = u64::from((width >> i).max(1));
        let mh = u64::from((height >> i).max(1));
        let expected = mw * mh * 4;
        if length != expected
            || unpacked != expected
            || offset < header_end
            || offset.saturating_add(length) > size
        {
            bail!("KTX2 mip is not a complete RGBA8 level: {name}");
        }
        let end = offset + length;
        if spans.iter().any(|&(s, e)| offset < e && s < end) {
            bail!("overlapping KTX2 mip payloads: {name}");
        }
        spans.push((offset, end));
    }
    Ok(KtxDescriptor {
        width,
        height,
        levels: count,
        spans,
    })
}

#[derive(Clone, Debug)]
pub struct AlphaInfo {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub min_alpha: u8,
    pub max_alpha: u8,
    pub alpha_sha256: String,
}

impl AlphaInfo {
    pub fn to_json(&self) -> PyJson {
        PyJson::obj_ord([
            ("width", PyJson::Int(i64::from(self.width))),
            ("height", PyJson::Int(i64::from(self.height))),
            ("mips", PyJson::Int(i64::from(self.mips))),
            ("min_alpha", PyJson::Int(i64::from(self.min_alpha))),
            ("max_alpha", PyJson::Int(i64::from(self.max_alpha))),
            ("alpha_sha256", PyJson::Str(self.alpha_sha256.clone())),
        ])
    }
}

pub fn alpha_info(path: &Path) -> Result<AlphaInfo> {
    let desc = ktx_descriptor(path)?;
    let mut sig = Sha256::new();
    sig.update(desc.width.to_le_bytes());
    sig.update(desc.height.to_le_bytes());
    sig.update(desc.levels.to_le_bytes());
    let mut low = 255u8;
    let mut high = 0u8;
    let mut handle = File::open(path)?;
    for (i, &(start, end)) in desc.spans.iter().enumerate() {
        handle.seek(SeekFrom::Start(start))?;
        let len = (end - start) as usize;
        let mut rgba = vec![0u8; len];
        handle
            .read_exact(&mut rgba)
            .map_err(|_| anyhow::anyhow!("texture changed during alpha proof"))?;
        let mut alpha = Vec::with_capacity(len / 4);
        for chunk in rgba.as_chunks::<4>().0 {
            let a = chunk[3];
            alpha.push(a);
            if a < low {
                low = a;
            }
            if a > high {
                high = a;
            }
        }
        if alpha.is_empty() {
            bail!("empty RGBA8 alpha plane");
        }
        sig.update((i as u32).to_le_bytes());
        sig.update((desc.width >> i).max(1).to_le_bytes());
        sig.update((desc.height >> i).max(1).to_le_bytes());
        sig.update(&alpha);
    }
    Ok(AlphaInfo {
        width: desc.width,
        height: desc.height,
        mips: desc.levels,
        min_alpha: low,
        max_alpha: high,
        alpha_sha256: format!("{:x}", sig.finalize()),
    })
}

fn is_safe_texture_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." {
        return false;
    }
    Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name) && !name.contains('/')
}

pub fn texture_path(folder: &Path, name: &str, tier: &str) -> Result<PathBuf> {
    if !is_safe_texture_name(name) {
        bail!("unsafe loaded texture name");
    }
    let base = folder.join("textures").join(format!("{name}.ktx2"));
    let ovr = folder.join("textures").join(format!("{name}.tier2.ktx2"));
    let selected = if tier == "pc" && ovr.is_file() {
        ovr
    } else {
        base
    };
    ktx_descriptor(&selected)?;
    let detail = folder.join("textures").join(format!("{name}.dtl.ktx2"));
    if detail.is_file() {
        ktx_descriptor(&detail)?;
    }
    Ok(selected)
}

#[derive(Clone, Debug)]
pub struct LoadedTexture {
    pub path: PathBuf,
    pub owner: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct LoadNote {
    pub owner: String,
    pub model: String,
    pub primitive: usize,
    pub nonfinite_uv_rows: usize,
    pub file: String,
}

#[derive(Clone, Debug, Default)]
pub struct LoadedTextures {
    pub map: HashMap<String, LoadedTexture>,
    pub load_notes: Vec<LoadNote>,
}

pub fn inventory(
    root: &Path,
    key: &str,
    manifest: &PyJson,
    tier: &str,
) -> Result<(LoadedTextures, Option<String>)> {
    let folder = root.join(key);
    let mut loaded = LoadedTextures::default();
    if let Some(names_val) = manifest.get("textures") {
        let Some(names) = names_val.as_arr() else {
            bail!("invalid map loaded texture registry");
        };
        for nv in names {
            let Some(name) = nv.as_str() else {
                bail!("invalid map loaded texture registry");
            };
            let path = texture_path(&folder, name, tier)?;
            loaded.map.insert(
                name.to_ascii_lowercase(),
                LoadedTexture {
                    path,
                    owner: "map".to_string(),
                    name: name.to_string(),
                },
            );
        }
    }
    let game = manifest
        .get("source_game")
        .and_then(|v| v.as_str())
        .unwrap_or("bf1");
    let common = root.join(format!("common_{game}"));
    let mut common_error: Option<String> = None;
    if common.join("common.ron").is_file() {
        let res: Result<()> = (|| {
            let data = read_ron(&common.join("common.ron"))?;
            if !matches!(data, PyJson::Obj(_) | PyJson::ObjOrd(_)) {
                bail!("invalid common loaded asset registry");
            }
            let models_arr = match data.get("models") {
                None => &[][..],
                Some(v) => v
                    .as_arr()
                    .ok_or_else(|| anyhow::anyhow!("invalid common loaded asset registry"))?,
            };
            let textures_arr = match data.get("textures") {
                None => &[][..],
                Some(v) => v
                    .as_arr()
                    .ok_or_else(|| anyhow::anyhow!("invalid common loaded asset registry"))?,
            };
            if models_arr.iter().any(|v| v.as_str().is_none())
                || textures_arr.iter().any(|v| v.as_str().is_none())
            {
                bail!("invalid common loaded asset registry");
            }
            for mv in models_arr {
                let name = mv.as_str().unwrap();
                let mpath = safe_child(&common, &format!("models/{name}.glb"))?;
                let parts = mesh_parts(&mpath, true, true)?;
                for (ordinal, part) in parts.iter().enumerate() {
                    if part.nonfinite_uv_rows > 0 {
                        loaded.load_notes.push(LoadNote {
                            owner: "common".to_string(),
                            model: name.to_string(),
                            primitive: ordinal,
                            nonfinite_uv_rows: part.nonfinite_uv_rows,
                            file: format!("models/{name}.glb"),
                        });
                    }
                }
            }
            if let Some(colls) = data.get("collision").and_then(|v| v.as_arr()) {
                for coll in colls {
                    if let Some(glb_rel) = coll.get("glb").and_then(|v| v.as_str()) {
                        if !glb_rel.is_empty() {
                            let cpath = safe_child(&common, glb_rel)?;
                            let _ = mesh_parts(&cpath, true, true)?;
                        }
                    }
                }
            }
            let mut additions = Vec::new();
            for tv in textures_arr {
                let name = tv.as_str().unwrap();
                let path = texture_path(&common, name, tier)?;
                additions.push((
                    name.to_ascii_lowercase(),
                    LoadedTexture {
                        path,
                        owner: "common".to_string(),
                        name: name.to_string(),
                    },
                ));
            }
            for (k, row) in additions {
                loaded.map.entry(k).or_insert(row);
            }
            Ok(())
        })();
        if let Err(err) = res {
            common_error = Some(err.to_string());
        }
    }
    Ok((loaded, common_error))
}

pub fn lookup<'a>(loaded: &'a LoadedTextures, name: &str) -> Option<&'a LoadedTexture> {
    let lower = name.to_ascii_lowercase();
    if let Some(found) = loaded.map.get(&lower) {
        return Some(found);
    }
    if let Some(stripped) = lower.strip_suffix("_lowrez") {
        return loaded.map.get(stripped);
    }
    None
}

pub fn texture_record(row: Option<&LoadedTexture>) -> Result<PyJson> {
    let Some(row) = row else {
        return Ok(PyJson::obj_ord([("loaded", PyJson::Bool(false))]));
    };
    let desc = ktx_descriptor(&row.path)?;
    let file = row
        .path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    Ok(PyJson::obj_ord([
        ("loaded", PyJson::Bool(true)),
        ("owner", PyJson::Str(row.owner.clone())),
        ("name", PyJson::Str(row.name.clone())),
        ("file", PyJson::Str(file)),
        ("width", PyJson::Int(i64::from(desc.width))),
        ("height", PyJson::Int(i64::from(desc.height))),
        ("mips", PyJson::Int(i64::from(desc.levels))),
    ]))
}

#[derive(Clone, Debug)]
pub struct MeshPart {
    pub name: String,
    pub mode: String,
    pub triangles: usize,
    pub min_vertex_alpha: u8,
    pub max_vertex_alpha: u8,
    pub shape_sha256: String,
    pub nonfinite_uv_rows: usize,
}

pub fn mesh_parts(path: &Path, allow_empty: bool, load_only: bool) -> Result<Vec<MeshPart>> {
    let glb = GlbDoc::read(path)?;
    let ver = glb
        .doc
        .get("asset")
        .and_then(|a| a.get("version"))
        .and_then(|v| v.as_str());
    if ver != Some("2.0") {
        bail!("invalid GLB asset version");
    }
    let has_uri = glb
        .doc
        .get("buffers")
        .and_then(|v| v.as_arr())
        .is_some_and(|arr| arr.iter().any(|b| b.get("uri").is_some()));
    let has_images = glb.doc.get("images").is_some_and(json_truthy);
    if has_uri || has_images {
        bail!("external/image GLB dependencies lack an actual loader certificate");
    }
    let materials = glb
        .doc
        .get("materials")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[]);
    let accessors = glb
        .doc
        .get("accessors")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[]);
    let mut parts = Vec::new();
    for mesh in glb
        .doc
        .get("meshes")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
    {
        let extras = mesh.get("extras").filter(|v| !matches!(v, PyJson::Null));
        if load_only {
            if let Some(ex) = extras {
                if ex.get("render_grid_offset").is_some() || ex.get("render_grid_size").is_some() {
                    bail!("common model render-grid metadata needs its loader-specific proof");
                }
            }
        }
        if let Some(cs) = extras.and_then(|ex| ex.get("contact_surface")) {
            if !matches!(cs, PyJson::Bool(_)) {
                bail!("contact_surface mesh metadata is not a bool");
            }
        }
        for prim in mesh
            .get("primitives")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            if prim.get("mode").and_then(|v| v.as_i64()).unwrap_or(4) != 4 {
                bail!("unsupported terrain primitive mode");
            }
            let attrs = prim
                .get("attributes")
                .ok_or_else(|| anyhow::anyhow!("missing primitive attributes"))?;
            let pos_idx = attrs
                .get("POSITION")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| anyhow::anyhow!("missing POSITION attribute"))?
                as usize;
            let pos_desc = accessors
                .get(pos_idx)
                .ok_or_else(|| anyhow::anyhow!("POSITION accessor out of range"))?;
            if pos_desc.get("componentType").and_then(|v| v.as_i64()) != Some(5126)
                || pos_desc.get("type").and_then(|v| v.as_str()) != Some("VEC3")
            {
                bail!("terrain positions are not FLOAT32 VEC3");
            }
            let positions_json = glb.accessor_json(pos_idx)?;
            let idx_acc = prim
                .get("indices")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| anyhow::anyhow!("missing terrain primitive indices"))?
                as usize;
            let indices_rows = glb.accessor_json(idx_acc)?;
            let mut indices: Vec<i64> = Vec::with_capacity(indices_rows.len());
            for row in &indices_rows {
                let arr = row
                    .as_arr()
                    .ok_or_else(|| anyhow::anyhow!("invalid index row"))?;
                indices.push(arr[0].as_i64().unwrap_or(-1));
            }
            let npos = positions_json.len() as i64;
            let bad_pos = positions_json.iter().any(|p| {
                let Some(arr) = p.as_arr() else {
                    return true;
                };
                arr.len() != 3 || !arr.iter().all(is_finite_num)
            });
            if positions_json.is_empty()
                || indices.is_empty()
                || !indices.len().is_multiple_of(3)
                || indices.iter().any(|&i| i < 0 || i >= npos)
                || bad_pos
            {
                bail!("invalid indexed terrain primitive");
            }

            let uvs_json = if let Some(uv_idx) = attrs.get("TEXCOORD_0").and_then(|v| v.as_i64()) {
                glb.accessor_json(uv_idx as usize)?
            } else {
                vec![
                    PyJson::Arr(vec![PyJson::Float(0.0), PyJson::Float(0.0)]);
                    positions_json.len()
                ]
            };
            if uvs_json.len() != positions_json.len()
                || uvs_json
                    .iter()
                    .any(|uv| uv.as_arr().is_none_or(|a| a.len() != 2))
            {
                bail!("invalid terrain texture coordinate shape");
            }
            let nonfinite_uv = uvs_json
                .iter()
                .filter(|uv| !uv.as_arr().unwrap().iter().all(is_finite_num))
                .count();
            if nonfinite_uv > 0 && !load_only {
                bail!("invalid terrain texture coordinates");
            }

            let mut alpha: Vec<u8> = vec![255u8; positions_json.len()];
            if let Some(c_idx) = attrs.get("COLOR_0").and_then(|v| v.as_i64()) {
                let c_idx = c_idx as usize;
                let desc = accessors
                    .get(c_idx)
                    .ok_or_else(|| anyhow::anyhow!("COLOR_0 accessor out of range"))?;
                let colours = glb.accessor_json(c_idx)?;
                let dtype = desc.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if colours.len() != positions_json.len() || (dtype != "VEC3" && dtype != "VEC4") {
                    bail!("invalid terrain vertex colors");
                }
                if dtype == "VEC4" {
                    let comp = desc
                        .get("componentType")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(0);
                    match comp {
                        5121 => {
                            for (i, row) in colours.iter().enumerate() {
                                alpha[i] = row.as_arr().unwrap()[3].as_i64().unwrap_or(0) as u8;
                            }
                        }
                        5123 => {
                            for (i, row) in colours.iter().enumerate() {
                                alpha[i] =
                                    (row.as_arr().unwrap()[3].as_i64().unwrap_or(0) / 256) as u8;
                            }
                        }
                        5126 => {
                            for (i, row) in colours.iter().enumerate() {
                                let v_val = &row.as_arr().unwrap()[3];
                                if !is_finite_num(v_val) {
                                    bail!("nonfinite vertex alpha");
                                }
                                let v = v_val.as_f64().unwrap();
                                let scaled = ((v.max(0.0) * 255.0) as f32) as i64;
                                alpha[i] = scaled.clamp(0, 255) as u8;
                            }
                        }
                        _ => bail!("unsupported terrain vertex alpha type"),
                    }
                }
            }

            let mat = if let Some(m_idx) = prim.get("material").and_then(|v| v.as_i64()) {
                materials
                    .get(m_idx as usize)
                    .ok_or_else(|| anyhow::anyhow!("material index out of range"))?
            } else {
                &PyJson::Null
            };
            let mat_name = match mat.get("name") {
                None => "",
                Some(v) => v
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("invalid terrain material name"))?,
            };
            let uv_format = if let Some(uv_idx) = attrs.get("TEXCOORD_0").and_then(|v| v.as_i64()) {
                let desc = &accessors[uv_idx as usize];
                let comp = desc
                    .get("componentType")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                let norm = desc
                    .get("normalized")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                PyJson::Arr(vec![PyJson::Int(comp), PyJson::Bool(norm)])
            } else {
                PyJson::Null
            };

            if load_only {
                parts.push(MeshPart {
                    name: mat_name.to_string(),
                    mode: String::new(),
                    triangles: indices.len() / 3,
                    min_vertex_alpha: 255,
                    max_vertex_alpha: 255,
                    shape_sha256: String::new(),
                    nonfinite_uv_rows: nonfinite_uv,
                });
                continue;
            }

            let alpha_json =
                PyJson::Arr(alpha.iter().map(|&a| PyJson::Int(i64::from(a))).collect());
            let idx_json = PyJson::Arr(indices.iter().map(|&i| PyJson::Int(i)).collect());
            let uv_arr = PyJson::Arr(uvs_json);
            let shape = PyJson::obj_ord([
                ("positions", PyJson::Arr(positions_json)),
                ("indices", idx_json),
                ("uv", uv_arr),
                ("uv_format", uv_format),
                ("alpha", alpha_json),
            ]);
            let shape_sha = digest_unsorted(&shape)?;
            let mut min_va = 255u8;
            let mut max_va = 0u8;
            for &idx in &indices {
                let a = alpha[idx as usize];
                if a < min_va {
                    min_va = a;
                }
                if a > max_va {
                    max_va = a;
                }
            }
            let mode = mat
                .get("alphaMode")
                .and_then(|v| v.as_str())
                .unwrap_or("OPAQUE")
                .to_string();
            parts.push(MeshPart {
                name: mat_name.to_string(),
                mode,
                triangles: indices.len() / 3,
                min_vertex_alpha: min_va,
                max_vertex_alpha: max_va,
                shape_sha256: shape_sha,
                nonfinite_uv_rows: nonfinite_uv,
            });
        }
    }
    if parts.is_empty() && !allow_empty {
        bail!("terrain mesh has no indexed draw primitives");
    }
    Ok(parts)
}

fn alpha_proof(
    reference_path: &Path,
    source_path: &Path,
    reference_mesh: &[MeshPart],
    source_mesh: &[MeshPart],
) -> Result<(&'static str, &'static str, PyJson, PyJson)> {
    let ra = alpha_info(reference_path)?;
    let sa = alpha_info(source_path)?;
    let cutoff = sheet_cutoff();
    let ref_min = reference_mesh
        .iter()
        .map(|p| p.min_vertex_alpha)
        .min()
        .unwrap_or(255);
    let src_max = source_mesh
        .iter()
        .map(|p| p.max_vertex_alpha)
        .max()
        .unwrap_or(0);
    let src_min = source_mesh
        .iter()
        .map(|p| p.min_vertex_alpha)
        .min()
        .unwrap_or(255);
    if f64::from(sa.min_alpha) * f64::from(src_min) / (255.0 * 255.0) >= cutoff {
        return Ok((
            "pass",
            "every loaded mip and indexed vertex is above the far-sheet cutoff",
            ra.to_json(),
            sa.to_json(),
        ));
    }
    if f64::from(ra.min_alpha) * f64::from(ref_min) / (255.0 * 255.0) >= cutoff
        && f64::from(sa.max_alpha) * f64::from(src_max) / (255.0 * 255.0) < cutoff
    {
        return Ok((
            "offender",
            "the reference far sheet is covered but every source far fragment is discarded",
            ra.to_json(),
            sa.to_json(),
        ));
    }
    let same_alpha = ra.alpha_sha256 == sa.alpha_sha256;
    let same_shape = reference_mesh.len() == source_mesh.len()
        && reference_mesh
            .iter()
            .zip(source_mesh.iter())
            .all(|(a, b)| a.shape_sha256 == b.shape_sha256);
    if same_alpha && same_shape {
        return Ok((
            "pass",
            "native geometry, UVs, vertex alpha and all texture alpha mips match exactly",
            ra.to_json(),
            sa.to_json(),
        ));
    }
    Ok((
        "unmeasured",
        "nonuniform far alpha lacks native geometry/UV/alpha identity; implicit mip LOD can change coverage",
        ra.to_json(),
        sa.to_json(),
    ))
}

fn direct_far_geometry(
    reference_folder: &Path,
    source_folder: &Path,
    rm: &PyJson,
    sm: &PyJson,
) -> Result<PyJson> {
    let ref_glb = rm
        .get("terrain_glb")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing reference terrain_glb"))?;
    let src_low = sm
        .get("lowres_glb")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing source lowres_glb"))?;
    let (vertices, _) = glb_geometry(&safe_child(reference_folder, ref_glb)?)?;
    let qsize = rm.get("terrain_query_size");
    let mut grid = Grid::from_json_query_size(&vertices, qsize)?;
    let cutters = rm
        .get("terrain_cutters")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[]);
    let (measured, _) = measure(
        &safe_child(source_folder, src_low)?,
        &mut grid,
        cutters,
        true,
        MARGIN_M,
    )?;
    let height_worst = measured
        .get("height_worst_m")
        .and_then(|v| v.as_f64())
        .unwrap_or(f64::INFINITY);
    let vert_tris = measured
        .get("vertical_triangles")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let cov_complete = measured
        .get("coverage_complete")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let status = if height_worst > MARGIN_M {
        "offender"
    } else if vert_tris != 0 || !cov_complete {
        "unmeasured"
    } else {
        "pass"
    };
    let mut src_summary = Vec::new();
    for field in [
        "triangles",
        "height_worst_m",
        "coverage_complete",
        "coverage_upper_bound_m",
        "worst_at",
        "coverage_witness",
    ] {
        src_summary.push((
            field.to_string(),
            measured.get(field).cloned().unwrap_or(PyJson::Null),
        ));
    }
    Ok(make_record(
        "far_geometry",
        status,
        "extra donor far art is measured directly against canonical heights and cutters",
        PyJson::obj_ord([("absolute_margin_m", PyJson::Float(MARGIN_M))]),
        PyJson::ObjOrd(src_summary),
        None,
    ))
}

pub fn terrain_dependencies(
    reference_root: &Path,
    source_root: &Path,
    key: &str,
    rm: &PyJson,
    sm: &PyJson,
) -> PyJson {
    let mut records: Vec<PyJson> = Vec::new();
    let mut requirements = PyJson::Null;
    let res: Result<()> = (|| {
        if key.is_empty()
            || key == "."
            || key == ".."
            || key.contains('\\')
            || Path::new(key).file_name().and_then(|s| s.to_str()) != Some(key)
        {
            bail!("unsafe terrain dependency map key");
        }
        let reference_folder = reference_root.join(key);
        let source_folder = source_root.join(key);
        let mut policies: Vec<(PyJson, PyJson)> = Vec::new();
        let mut extra_far = false;
        for (far_cull, lowres) in [(false, false), (false, true), (true, false), (true, true)] {
            let rp = policy(rm, far_cull, lowres)?;
            let sp = policy(sm, far_cull, lowres)?;
            let rp_far_none = matches!(rp.get("far_range"), None | Some(PyJson::Null));
            let sp_far_some = !matches!(sp.get("far_range"), None | Some(PyJson::Null));
            let additional = rp_far_none && sp_far_some;
            let comparable = if additional {
                extra_far = true;
                let mut cloned = sp.clone();
                if let PyJson::ObjOrd(ref mut entries) = cloned {
                    for (k, v) in entries.iter_mut() {
                        if k == "far_range" {
                            *v = PyJson::Null;
                        }
                    }
                }
                cloned
            } else {
                sp.clone()
            };
            let st = if rp == comparable { "pass" } else { "offender" };
            let reason = if additional {
                "actual terrain enable and range policy; extra source far art requires direct geometry and alpha proof"
            } else {
                "actual terrain enable and range policy"
            };
            records.push(make_record(
                "policy",
                st,
                reason,
                rp.clone(),
                sp.clone(),
                None,
            ));
            policies.push((rp, sp));
        }
        let reference_enabled = policies[0]
            .0
            .get("base")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let source_enabled = policies[0]
            .1
            .get("base")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let reference_far = !matches!(
            policies.last().unwrap().0.get("far_range"),
            None | Some(PyJson::Null)
        );
        let source_far = !matches!(
            policies.last().unwrap().1.get("far_range"),
            None | Some(PyJson::Null)
        );

        let reference_base = if reference_enabled {
            let rel = rm
                .get("terrain_glb")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing reference terrain_glb"))?;
            mesh_parts(&safe_child(&reference_folder, rel)?, false, false)?
        } else {
            Vec::new()
        };
        let source_base = if source_enabled {
            let rel = sm
                .get("terrain_glb")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing source terrain_glb"))?;
            mesh_parts(&safe_child(&source_folder, rel)?, false, false)?
        } else {
            Vec::new()
        };
        let reference_far_mesh = if reference_far {
            let rel = rm
                .get("lowres_glb")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing reference lowres_glb"))?;
            mesh_parts(&safe_child(&reference_folder, rel)?, false, false)?
        } else {
            Vec::new()
        };
        let source_far_mesh = if source_far {
            let rel = sm
                .get("lowres_glb")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing source lowres_glb"))?;
            mesh_parts(&safe_child(&source_folder, rel)?, false, false)?
        } else {
            Vec::new()
        };

        requirements = PyJson::obj_ord([
            ("base_primitives", PyJson::Int(source_base.len() as i64)),
            (
                "base_records_per_tier",
                PyJson::Int(if reference_enabled || source_enabled {
                    source_base.len().max(1) as i64
                } else {
                    0
                }),
            ),
            (
                "far_records_per_tier",
                PyJson::Int(i64::from(reference_far || source_far)),
            ),
            ("direct_far_required", PyJson::Bool(extra_far)),
        ]);

        if extra_far {
            records.push(direct_far_geometry(
                &reference_folder,
                &source_folder,
                rm,
                sm,
            )?);
        }

        for tier in ["ps2", "pc"] {
            let (ri, ref_common_err) = inventory(reference_root, key, rm, tier)?;
            let (si, src_common_err) = inventory(source_root, key, sm, tier)?;
            if reference_enabled || source_enabled {
                if source_base.iter().any(|p| p.mode != "OPAQUE") {
                    records.push(make_record(
                        "policy",
                        "unmeasured",
                        "source terrain base uses a non-opaque render pass",
                        PyJson::Null,
                        PyJson::Null,
                        Some(tier),
                    ));
                }
                let ref_loaded = reference_base
                    .iter()
                    .any(|p| lookup(&ri, &p.name).is_some());
                if source_base.is_empty() {
                    let st = if reference_enabled && ref_loaded {
                        "offender"
                    } else {
                        "pass"
                    };
                    records.push(make_record(
                        "base_texture",
                        st,
                        "source has no base primitive; draw policy records the coverage difference",
                        PyJson::obj_ord([("loaded", PyJson::Bool(ref_loaded))]),
                        PyJson::obj_ord([
                            ("loaded", PyJson::Bool(false)),
                            ("no_mesh", PyJson::Bool(true)),
                        ]),
                        Some(tier),
                    ));
                }
                for part in &source_base {
                    let src_tex = lookup(&si, &part.name);
                    let st = if ref_loaded && src_tex.is_none() {
                        "offender"
                    } else {
                        "pass"
                    };
                    let mut src_rec = match texture_record(src_tex)? {
                        PyJson::ObjOrd(v) => v,
                        _ => Vec::new(),
                    };
                    src_rec.push(("material".to_string(), PyJson::Str(part.name.clone())));
                    src_rec.push(("triangles".to_string(), PyJson::Int(part.triangles as i64)));
                    src_rec.push((
                        "common_error".to_string(),
                        src_common_err
                            .as_ref()
                            .map_or(PyJson::Null, |s| PyJson::Str(s.clone())),
                    ));
                    records.push(make_record(
                        "base_texture",
                        st,
                        if src_tex.is_some() {
                            "loaded base texture"
                        } else {
                            "base chunks are skipped: texture is not in the loaded-name registry"
                        },
                        PyJson::obj_ord([
                            ("loaded", PyJson::Bool(ref_loaded)),
                            (
                                "common_error",
                                ref_common_err
                                    .as_ref()
                                    .map_or(PyJson::Null, |s| PyJson::Str(s.clone())),
                            ),
                        ]),
                        PyJson::ObjOrd(src_rec),
                        Some(tier),
                    ));
                }
            }
            if reference_far || source_far {
                let ref_name = rm
                    .get("sky")
                    .and_then(|s| s.get("low_res_terrain"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let src_name = sm
                    .get("sky")
                    .and_then(|s| s.get("low_res_terrain"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let rt = if rm
                    .get("sky")
                    .and_then(|s| s.get("low_res_terrain"))
                    .is_some_and(|v| v.as_str().is_some())
                {
                    lookup(&ri, ref_name)
                } else {
                    None
                };
                let st_tex = if sm
                    .get("sky")
                    .and_then(|s| s.get("low_res_terrain"))
                    .is_some_and(|v| v.as_str().is_some())
                {
                    lookup(&si, src_name)
                } else {
                    None
                };
                let ft_state = if source_far
                    && st_tex.is_none()
                    && (extra_far || (reference_far && rt.is_some()))
                {
                    "offender"
                } else {
                    "pass"
                };
                records.push(make_record(
                    "far_texture",
                    ft_state,
                    "far-sheet binding uses the sky texture name, independently of the GLB material",
                    texture_record(rt)?,
                    texture_record(st_tex)?,
                    Some(tier),
                ));
                match (
                    reference_far.then_some(rt).flatten(),
                    source_far.then_some(st_tex).flatten(),
                ) {
                    (Some(rt_entry), Some(st_entry)) => {
                        let (status, reason, ra, sa) = alpha_proof(
                            &rt_entry.path,
                            &st_entry.path,
                            &reference_far_mesh,
                            &source_far_mesh,
                        )?;
                        records.push(make_record("far_alpha", status, reason, ra, sa, Some(tier)));
                    }
                    (None, Some(st_entry)) => {
                        let alpha = alpha_info(&st_entry.path)?;
                        let minimum = source_far_mesh
                            .iter()
                            .map(|p| p.min_vertex_alpha)
                            .min()
                            .unwrap_or(255);
                        let maximum = source_far_mesh
                            .iter()
                            .map(|p| p.max_vertex_alpha)
                            .max()
                            .unwrap_or(0);
                        let cutoff = sheet_cutoff();
                        let state = if f64::from(alpha.min_alpha) * f64::from(minimum)
                            / (255.0 * 255.0)
                            >= cutoff
                        {
                            "pass"
                        } else if f64::from(alpha.max_alpha) * f64::from(maximum) / (255.0 * 255.0)
                            < cutoff
                        {
                            "offender"
                        } else {
                            "unmeasured"
                        };
                        records.push(make_record(
                            "far_alpha",
                            state,
                            "far art without a native binding counterpart must cover every loaded mip",
                            PyJson::Null,
                            alpha.to_json(),
                            Some(tier),
                        ));
                    }
                    _ => {
                        records.push(make_record(
                            "far_alpha",
                            "pass",
                            "no source far fragments are drawn; the binding and policy records state why",
                            PyJson::obj_ord([
                                ("far_active", PyJson::Bool(reference_far)),
                                ("bound", PyJson::Bool(rt.is_some())),
                            ]),
                            PyJson::obj_ord([
                                ("far_active", PyJson::Bool(source_far)),
                                ("bound", PyJson::Bool(st_tex.is_some())),
                            ]),
                            Some(tier),
                        ));
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(exc) = res {
        records.push(make_record(
            "policy",
            "unmeasured",
            &exc.to_string(),
            PyJson::Null,
            PyJson::Null,
            None,
        ));
    }
    let status = if records
        .iter()
        .any(|r| r.get("status").and_then(|v| v.as_str()) == Some("offender"))
    {
        "offender"
    } else if records
        .iter()
        .any(|r| r.get("status").and_then(|v| v.as_str()) == Some("unmeasured"))
    {
        "unmeasured"
    } else {
        "pass"
    };
    let complete = records
        .iter()
        .all(|r| r.get("complete").and_then(|v| v.as_bool()) == Some(true));
    PyJson::obj_ord([
        ("schema", PyJson::Int(1)),
        ("status", PyJson::Str(status.to_string())),
        ("complete", PyJson::Bool(complete)),
        (
            "tiers",
            PyJson::Arr(vec![
                PyJson::Str("ps2".to_string()),
                PyJson::Str("pc".to_string()),
            ]),
        ),
        ("requirements", requirements),
        ("records", PyJson::Arr(records)),
    ])
}

pub use crate::alignment::terrain_deps_validate::dependency_problems;
