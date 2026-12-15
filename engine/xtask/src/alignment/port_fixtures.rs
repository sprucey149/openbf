//! Shared fixtures for the ports of the deleted Python alignment tests.

use crate::alignment::terrain_deps::KTX2_MAGIC;
use crate::version::py_json::{py_float_repr, PyJson};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Fresh empty temp dir, canonicalized (macOS /var is a symlink).
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("xtask_port_{tag}_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Parse JSON text into an insertion-ordered PyJson (stands in for a Python dict literal).
pub fn pj(text: &str) -> PyJson {
    PyJson::parse_ordered(text).unwrap()
}

pub fn s(v: &PyJson, key: &str) -> String {
    v.get(key)
        .and_then(PyJson::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Mutable nested lookup by keys.
pub fn at_mut<'a>(v: &'a mut PyJson, keys: &[&str]) -> &'a mut PyJson {
    let mut cur = v;
    for k in keys {
        cur = match cur {
            PyJson::ObjOrd(m) => &mut m.iter_mut().find(|(n, _)| n == k).unwrap().1,
            PyJson::Obj(m) => m.get_mut(*k).unwrap(),
            _ => panic!("not an object at {k}"),
        };
    }
    cur
}

pub fn arr_mut<'a>(v: &'a mut PyJson, keys: &[&str]) -> &'a mut Vec<PyJson> {
    match at_mut(v, keys) {
        PyJson::Arr(a) => a,
        _ => panic!("not a list"),
    }
}

pub fn remove_key(v: &mut PyJson, key: &str) {
    match v {
        PyJson::ObjOrd(m) => m.retain(|(k, _)| k != key),
        PyJson::Obj(m) => {
            m.remove(key);
        }
        _ => panic!("not an object"),
    }
}

/// Python-literal style RON writer for manifests read through read_ron.
pub fn to_ron(v: &PyJson) -> String {
    match v {
        PyJson::Null => "None".into(),
        PyJson::Bool(b) => b.to_string(),
        PyJson::Int(n) => n.to_string(),
        PyJson::BigInt(t) => t.clone(),
        PyJson::Float(f) => py_float_repr(*f),
        PyJson::Str(t) => format!("{t:?}"),
        PyJson::Arr(a) => format!("[{}]", a.iter().map(to_ron).collect::<Vec<_>>().join(", ")),
        PyJson::Obj(_) | PyJson::ObjOrd(_) => {
            let entries = crate::alignment::fingerprint::obj_entries(v).unwrap();
            let body: Vec<String> = entries
                .iter()
                .map(|(k, x)| format!("{k}: {}", to_ron(x)))
                .collect();
            format!("({})", body.join(", "))
        }
    }
}

/// Port of test_render_terrain_dependencies.ktx: two-level 2x2 RGBA8 KTX2.
pub fn ktx(alpha: [u8; 4], small: u8, rgb: u8) -> Vec<u8> {
    let mut l0 = Vec::new();
    for a in alpha {
        l0.extend_from_slice(&[rgb, rgb, rgb, a]);
    }
    let levels = [l0, vec![rgb, rgb, rgb, small]];
    let count = 2u32;
    let dfd = 80 + count * 24;
    let payload = dfd + 4;
    let mut out = KTX2_MAGIC.to_vec();
    for v in [43u32, 1, 2, 2, 0, 0, 1, count, 0, dfd, 4, payload, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    let mut data = Vec::new();
    for level in &levels {
        let off = u64::from(payload) + data.len() as u64;
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&(level.len() as u64).to_le_bytes());
        out.extend_from_slice(&(level.len() as u64).to_le_bytes());
        data.extend_from_slice(level);
    }
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&data);
    out
}

pub fn ktx_default() -> Vec<u8> {
    ktx([255; 4], 255, 64)
}

/// Port of test_render_terrain_dependencies.glb.
pub fn glb(material: &str, shift: f32, y: f32, alpha: Option<u8>, grid: bool) -> Vec<u8> {
    let mut positions = vec![[0.0f32, y, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    if grid {
        positions.push([1.0, 0.0, 1.0]);
    }
    let uv: Vec<[f32; 2]> = positions.iter().map(|p| [p[0] + shift, p[2]]).collect();
    let indices: Vec<u32> = if grid {
        vec![0, 2, 3, 0, 3, 1]
    } else {
        vec![0, 1, 2]
    };
    let mut values: Vec<(Vec<u8>, u32, &str, usize, bool)> = vec![
        (
            positions
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
            5126,
            "VEC3",
            positions.len(),
            false,
        ),
        (
            uv.iter().flatten().flat_map(|v| v.to_le_bytes()).collect(),
            5126,
            "VEC2",
            uv.len(),
            false,
        ),
        (
            indices.iter().flat_map(|v| v.to_le_bytes()).collect(),
            5125,
            "SCALAR",
            indices.len(),
            false,
        ),
    ];
    if let Some(a) = alpha {
        values.push((
            [255, 255, 255, a].repeat(positions.len()),
            5121,
            "VEC4",
            positions.len(),
            true,
        ));
    }
    write_glb_values(material, &values, alpha.is_some())
}

/// Pack accessor payloads into a GLB with one primitive (indices are accessor 2).
pub fn write_glb_values(
    material: &str,
    values: &[(Vec<u8>, u32, &str, usize, bool)],
    color: bool,
) -> Vec<u8> {
    let mut binary: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    for (payload, component, kind, count, normalized) in values {
        while !binary.len().is_multiple_of(4) {
            binary.push(0);
        }
        views.push(
            serde_json::json!({"buffer":0,"byteOffset":binary.len(),"byteLength":payload.len()}),
        );
        binary.extend_from_slice(payload);
        let mut a = serde_json::json!({"bufferView":views.len()-1,"componentType":component,"count":count,"type":kind});
        if *normalized {
            a["normalized"] = serde_json::Value::Bool(true);
        }
        accessors.push(a);
    }
    let mut attrs = serde_json::json!({"POSITION":0,"TEXCOORD_0":1});
    if color {
        attrs["COLOR_0"] = serde_json::json!(3);
    }
    let doc = serde_json::json!({"asset":{"version":"2.0"},"buffers":[{"byteLength":binary.len()}],
        "bufferViews":views,"accessors":accessors,
        "materials":[{"name":material,"alphaMode":"OPAQUE"}],
        "meshes":[{"primitives":[{"attributes":attrs,"indices":2,"material":0,"mode":4}]}],
        "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0});
    let mut encoded = serde_json::to_vec(&doc).unwrap();
    while !encoded.len().is_multiple_of(4) {
        encoded.push(b' ');
    }
    while !binary.len().is_multiple_of(4) {
        binary.push(0);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&((12 + 8 + encoded.len() + 8 + binary.len()) as u32).to_le_bytes());
    out.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&encoded);
    out.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&binary);
    out
}
