//! Shared fixtures for the ports of the deleted Python alignment tests.

use crate::alignment::terrain_deps::KTX2_MAGIC;
use crate::json::num::float_text;
use crate::json::value::Value;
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

pub fn val(text: &str) -> Value {
    Value::parse(text).unwrap()
}

pub fn s_val(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub fn at_mut_val<'a>(v: &'a mut Value, keys: &[&str]) -> &'a mut Value {
    let mut cur = v;
    for k in keys {
        cur = match cur {
            Value::Obj(m) => &mut m.iter_mut().find(|(n, _)| n == k).unwrap().1,
            _ => panic!("not an object at {k}"),
        };
    }
    cur
}

pub fn arr_mut_val<'a>(v: &'a mut Value, keys: &[&str]) -> &'a mut Vec<Value> {
    match at_mut_val(v, keys) {
        Value::Arr(a) => a,
        _ => panic!("not a list"),
    }
}

pub fn remove_key_val(v: &mut Value, key: &str) {
    match v {
        Value::Obj(m) => m.retain(|(k, _)| k != key),
        _ => panic!("not an object"),
    }
}

pub fn to_ron_val(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
        Value::BigInt(t) => t.clone(),
        Value::Float(f) => float_text(*f),
        Value::Str(t) => format!("{t:?}"),
        Value::Arr(a) => format!(
            "[{}]",
            a.iter().map(to_ron_val).collect::<Vec<_>>().join(", ")
        ),
        Value::Obj(entries) => {
            let body: Vec<String> = entries
                .iter()
                .map(|(k, x)| format!("{k}: {}", to_ron_val(x)))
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

pub type V3 = [f64; 3];

/// Write a single-material GLB with POSITION and u32 indices.
pub fn cglb(path: &std::path::Path, vertices: &[V3], indices: &[u32], alpha_mode: Option<&str>) {
    let mut packed: Vec<u8> = Vec::new();
    for v in vertices {
        for c in v {
            packed.extend((*c as f32).to_le_bytes());
        }
    }
    for i in indices {
        packed.extend(i.to_le_bytes());
    }
    let material = match alpha_mode {
        Some(mode) => serde_json::json!({"name":"sheet","alphaMode":mode}),
        None => serde_json::json!({"name":"fixture_gray_lookup","alphaMode":"OPAQUE"}),
    };
    let doc = serde_json::json!({"asset":{"version":"2.0"},"buffers":[{"byteLength":packed.len()}],
        "bufferViews":[{"buffer":0,"byteLength":vertices.len()*12},
                       {"buffer":0,"byteOffset":vertices.len()*12,"byteLength":indices.len()*4}],
        "accessors":[{"bufferView":0,"componentType":5126,"type":"VEC3","count":vertices.len()},
                     {"bufferView":1,"componentType":5125,"type":"SCALAR","count":indices.len()}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1,"material":0}]}],
        "materials":[material]});
    let mut header = serde_json::to_vec(&doc).unwrap();
    while !header.len().is_multiple_of(4) {
        header.push(b' ');
    }
    while !packed.len().is_multiple_of(4) {
        packed.push(0);
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + header.len() + 8 + packed.len()) as u32).to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&header);
    out.extend((packed.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(packed);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, out).unwrap();
}

/// Edit the JSON header of an existing GLB in place.
pub fn edit_glb(path: &std::path::Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let raw = std::fs::read(path).unwrap();
    let size = u32::from_le_bytes(raw[12..16].try_into().unwrap()) as usize;
    let mut doc: serde_json::Value = serde_json::from_slice(&raw[20..20 + size]).unwrap();
    edit(&mut doc);
    let mut header = serde_json::to_vec(&doc).unwrap();
    while !header.len().is_multiple_of(4) {
        header.push(b' ');
    }
    let tail = &raw[20 + size..];
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((20 + header.len() + tail.len()) as u32).to_le_bytes());
    out.extend((header.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(&header);
    out.extend(tail);
    std::fs::write(path, out).unwrap();
}

/// Raw GLB with one primitive: f32 positions, u32 indices, one material.
pub fn write_raw_glb(
    path: &std::path::Path,
    positions: &[[f32; 3]],
    indices: &[u32],
    mat_name: &str,
    mode: &str,
) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let mut bin = Vec::new();
    for p in positions {
        for &v in p {
            bin.extend_from_slice(&v.to_le_bytes());
        }
    }
    let pos_len = bin.len();
    for &i in indices {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    let idx_len = bin.len() - pos_len;
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let json_text = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3"}},{{"bufferView":1,"componentType":5125,"count":{},"type":"SCALAR"}}],"materials":[{{"name":"{}","alphaMode":"{}"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}]}}"#,
        bin.len(),
        pos_len,
        pos_len,
        idx_len,
        positions.len(),
        indices.len(),
        mat_name,
        mode
    );
    let mut json_bytes = json_text.into_bytes();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    std::fs::write(path, out).unwrap();
}

/// Single-level RGBA8 KTX2 with every pixel [rgb, rgb, rgb, alpha].
pub fn write_rgba_ktx2(path: &std::path::Path, width: u32, height: u32, rgb: u8, alpha: u8) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    let pixels_len = (width as usize) * (height as usize) * 4;
    let dfd_offset = 80u32 + 24;
    let dfd_len = 8u32;
    let data_offset = u64::from(dfd_offset + dfd_len);
    let mut out = Vec::new();
    out.extend_from_slice(KTX2_MAGIC);
    for v in [
        37u32, 1, width, height, 0, 0, 1, 1, 0, dfd_offset, dfd_len, 0, 0,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&data_offset.to_le_bytes());
    out.extend_from_slice(&(pixels_len as u64).to_le_bytes());
    out.extend_from_slice(&(pixels_len as u64).to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    for _ in 0..(width * height) {
        out.extend_from_slice(&[rgb, rgb, rgb, alpha]);
    }
    std::fs::write(path, out).unwrap();
}

/// Closed box mesh, half-size `half`, raised by `shift_y`.
pub fn write_box_glb(path: &std::path::Path, half: f32, shift_y: f32, mat_name: &str, mode: &str) {
    let h = half;
    let y0 = -h + shift_y;
    let y1 = h + shift_y;
    let positions: [[f32; 3]; 8] = [
        [-h, y0, -h],
        [h, y0, -h],
        [h, y1, -h],
        [-h, y1, -h],
        [-h, y0, h],
        [h, y0, h],
        [h, y1, h],
        [-h, y1, h],
    ];
    let indices: [u32; 36] = [
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    write_raw_glb(path, &positions, &indices, mat_name, mode);
}

/// One bf1 map "m1" with a single wall instance whose box collision matches
/// its model (a negative x dimension makes the box primitive invalid).
pub fn build_mini_bake(root: &std::path::Path, half: f32, shift_y: f32, negative_box_dim: bool) {
    use std::fs;
    let m = root.join("m1");
    for d in [
        m.join("models"),
        m.join("textures"),
        root.join("common_bf1/models"),
        root.join("common_bf1/textures"),
        root.join("classes"),
        root.join("side_bf1/vehicles/rep/models"),
        root.join("side_bf1/soldiers"),
    ] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(
        root.join("common_bf1/common.ron"),
        "(classes: [], geometries: [], models: [], textures: [])",
    )
    .unwrap();
    fs::write(
        root.join("classes/bf1_props.ron"),
        r#"[(name: "wall_cls", base: "building", props: [])]"#,
    )
    .unwrap();
    fs::write(
        root.join("side_bf1/vehicles/rep/vehicles.ron"),
        "(textures: [])",
    )
    .unwrap();
    fs::write(root.join("side_bf1/soldiers/rep.ron"), "()").unwrap();
    write_rgba_ktx2(&m.join("textures/stone.ktx2"), 2, 2, 200, 255);
    write_box_glb(&m.join("models/wall.glb"), half, shift_y, "stone", "OPAQUE");
    let dx = if negative_box_dim { -half } else { half };
    fs::write(
        m.join("manifest.ron"),
        format!(
            r#"(
            source_game: "bf1",
            models: ["wall"],
            textures: ["stone"],
            classes: [(name: "wall_cls", base: "building", geometry: Some("wall"), collision: [])],
            geometries: [(name: "wall", model: "wall", lods: [])],
            collision: [(
                geometry: "wall",
                prims: [(
                    name: "b0",
                    kind: "box",
                    mask: 0,
                    dims: [{dx}, {half}, {half}],
                    rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    translation: [0.0, 0.0, 0.0]
                )]
            )],
            instances: [(
                name: "wall_0",
                class: "wall_cls",
                rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                translation: [0.0, 0.0, 0.0],
                props: []
            )],
            layers: []
        )"#
        ),
    )
    .unwrap();
}
